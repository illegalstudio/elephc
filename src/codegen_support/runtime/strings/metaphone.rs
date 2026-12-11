//! Purpose:
//! Emits the `__rt_metaphone` runtime helper for the PHP `metaphone` builtin.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::strings`.
//!
//! Key details:
//! - AArch64 ABI: `x1`/`x2` = string, `x3` = `$max_phonemes` (0 for no limit, never
//!   negative: the caller raises that `ValueError`); result in `x1`/`x2`.
//!   x86_64 ABI: `rax`/`rdx` = string, `rdi` = the limit; result in `rax`/`rdx`.
//! - It is php-src's `metaphone()` in its traditional mode. The word is a C string there, so
//!   it ends at the first NUL byte. It is uppercased into a heap workspace padded with four
//!   NUL bytes on each side, so the rules can look up to four letters back and three ahead
//!   without a bounds test: a byte outside the word reads as NUL, as it does in php-src.
//! - The first letter has its own rules (`AE` -> `E`, `GN`/`KN`/`PN` -> `N`, `WR` -> `R`,
//!   `WH` or `W` + vowel -> `W`, `X` -> `S`, a vowel is kept). After it non-letters and
//!   doubled letters other than `C` are skipped and vowels are dropped.
//! - The limit is tested before each letter, so `X`, which appends `KS`, can exceed it by
//!   one phoneme, as in php-src. A letter appends at most two bytes: the result is reserved
//!   as twice the word plus two.
//! - The rules are written once against `Rules`, which spells each step for the active
//!   architecture, so both targets follow the same decision tree.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// Returns the membership mask of a set of uppercase letters, bit 0 being `A`.
const fn letters(set: &[u8]) -> u32 {
    let mut mask = 0;
    let mut index = 0;
    while index < set.len() {
        mask |= 1 << (set[index] - b'A');
        index += 1;
    }
    mask
}

/// Vowels.
const VOWELS: u32 = letters(b"AEIOU");
/// Vowels that are kept when they open the word and are not `A`.
const LEADING_VOWELS: u32 = letters(b"EIOU");
/// Letters that soften a preceding `C` or `G`.
const FRONT_VOWELS: u32 = letters(b"EIY");
/// Letters that are silent before an opening `N`.
const SILENT_BEFORE_N: u32 = letters(b"GKP");
/// Letters three places before `GH` that silence it.
const SILENCES_GH: u32 = letters(b"BDH");
/// Letters after which `H` is part of a digraph.
const DIGRAPH_LEADS: u32 = letters(b"CGPST");
/// Consonants that map to themselves.
const UNCHANGED: u32 = letters(b"FJLMNR");

/// The bytes around the current letter that a rule can hold at once.
#[derive(Clone, Copy)]
enum Slot {
    /// The letter being encoded.
    Current,
    /// The byte before it.
    Previous,
    /// The byte after it.
    Next,
    /// The byte two places after it.
    AfterNext,
    /// A byte further away, loaded on demand.
    Far,
}

/// Spells the steps of the metaphone rules for one architecture.
///
/// AArch64 roles: `x19` = word, `x20` = its length, `x21` = limit, `x23` = result, `x24` =
/// result cursor, `x25` = letter index; `w9`..`w13` = the slots, `w14`/`w15`/`x16` = scratch.
/// x86_64 roles: `r12` = word, `r13` = its length, `r14` = limit, `rbx` = result, `rdi` =
/// result cursor, `rsi` = letter index; `r8`, `r9`, `r10`, `rcx`, `r11` = the slots,
/// `rax`/`rdx` = scratch.
struct Rules {
    /// Whether the active target is x86_64.
    x86: bool,
    /// Number of local labels handed out so far.
    locals: usize,
}

impl Rules {
    /// Returns the full label for a rule-level name.
    fn name(&self, name: &str) -> String {
        if self.x86 {
            format!("__rt_metaphone_{name}_linux_x86_64")
        } else {
            format!("__rt_metaphone_{name}")
        }
    }

    /// Returns the 32-bit register holding a slot.
    fn reg(&self, slot: Slot) -> &'static str {
        match (self.x86, slot) {
            (false, Slot::Current) => "w9",
            (false, Slot::Previous) => "w10",
            (false, Slot::Next) => "w11",
            (false, Slot::AfterNext) => "w12",
            (false, Slot::Far) => "w13",
            (true, Slot::Current) => "r8d",
            (true, Slot::Previous) => "r9d",
            (true, Slot::Next) => "r10d",
            (true, Slot::AfterNext) => "ecx",
            (true, Slot::Far) => "r11d",
        }
    }

    /// Returns the x86_64 64-bit register holding a slot, for address arithmetic.
    fn wide(&self, slot: Slot) -> &'static str {
        match slot {
            Slot::Current => "r8",
            Slot::Previous => "r9",
            Slot::Next => "r10",
            Slot::AfterNext => "rcx",
            Slot::Far => "r11",
        }
    }

    /// Binds a rule-level label.
    fn bind(&self, e: &mut Emitter, name: &str) {
        e.label(&self.name(name));
    }

    /// Jumps to a rule-level label.
    fn jump(&self, e: &mut Emitter, target: &str) {
        let target = self.name(target);
        if self.x86 {
            e.instruction(&format!("jmp {target}"));                            // continue there
        } else {
            e.instruction(&format!("b {target}"));                              // continue there
        }
    }

    /// Loads the word byte `offset` places from the current letter into a slot.
    fn load(&self, e: &mut Emitter, slot: Slot, offset: i64) {
        let reg = self.reg(slot);
        if self.x86 {
            let place = match offset {
                0 => "r12 + rsi".to_string(),
                offset if offset > 0 => format!("r12 + rsi + {offset}"),
                offset => format!("r12 + rsi - {}", -offset),
            };
            e.instruction(&format!("movzx {reg}, BYTE PTR [{place}]"));         // load the word byte at that distance
            return;
        }
        match offset {
            0 => {
                e.instruction(&format!("ldrb {reg}, [x19, x25]"));              // load the current letter
            }
            offset if offset > 0 => {
                e.instruction(&format!("add x16, x25, #{offset}"));             // index of a byte ahead
                e.instruction(&format!("ldrb {reg}, [x19, x16]"));              // load it
            }
            offset => {
                e.instruction(&format!("sub x16, x25, #{}", -offset));          // index of a byte behind
                e.instruction(&format!("ldrb {reg}, [x19, x16]"));              // load it
            }
        }
    }

    /// Branches to `target` when the slot holds `byte`.
    fn if_eq(&self, e: &mut Emitter, slot: Slot, byte: u8, target: &str) {
        let (reg, target) = (self.reg(slot), self.name(target));
        if self.x86 {
            e.instruction(&format!("cmp {reg}, {byte}"));                       // is it this letter?
            e.instruction(&format!("je {target}"));                             // yes
        } else {
            e.instruction(&format!("cmp {reg}, #{byte}"));                      // is it this letter?
            e.instruction(&format!("b.eq {target}"));                           // yes
        }
    }

    /// Branches to `target` unless the slot holds `byte`.
    fn if_ne(&self, e: &mut Emitter, slot: Slot, byte: u8, target: &str) {
        let (reg, target) = (self.reg(slot), self.name(target));
        if self.x86 {
            e.instruction(&format!("cmp {reg}, {byte}"));                       // is it this letter?
            e.instruction(&format!("jne {target}"));                            // no
        } else {
            e.instruction(&format!("cmp {reg}, #{byte}"));                      // is it this letter?
            e.instruction(&format!("b.ne {target}"));                           // no
        }
    }

    /// Branches to `target` when two slots hold the same byte.
    fn if_same(&self, e: &mut Emitter, first: Slot, second: Slot, target: &str) {
        let (first, second, target) = (self.reg(first), self.reg(second), self.name(target));
        if self.x86 {
            e.instruction(&format!("cmp {first}, {second}"));                   // are the two bytes equal?
            e.instruction(&format!("je {target}"));                             // yes
        } else {
            e.instruction(&format!("cmp {first}, {second}"));                   // are the two bytes equal?
            e.instruction(&format!("b.eq {target}"));                           // yes
        }
    }

    /// Branches to `target` unless the slot holds a letter of the set.
    fn if_not_in(&self, e: &mut Emitter, slot: Slot, mask: u32, target: &str) {
        let target = self.name(target);
        if self.x86 {
            e.instruction(&format!("lea eax, [{} - 65]", self.wide(slot)));     // distance from the letter A
            e.instruction("cmp eax, 25");                                       // is it a letter at all?
            e.instruction(&format!("ja {target}"));                             // no: it is in no set
            e.instruction(&format!("mov edx, {mask}"));                         // the set's membership mask
            e.instruction("bt edx, eax");                                       // is the letter's bit set?
            e.instruction(&format!("jnc {target}"));                            // not a member
            return;
        }
        e.instruction(&format!("sub w14, {}, #65", self.reg(slot)));            // distance from the letter A
        e.instruction("cmp w14, #25");                                          // is it a letter at all?
        e.instruction(&format!("b.hi {target}"));                               // no: it is in no set
        e.instruction(&format!("mov w15, #{}", mask & 0xFFFF));                 // low half of the set's membership mask
        if mask >> 16 != 0 {
            e.instruction(&format!("movk w15, #{}, lsl #16", mask >> 16));      // high half of the mask
        }
        e.instruction("lsr w15, w15, w14");                                     // bring the letter's bit to position 0
        e.instruction(&format!("tbz w15, #0, {target}"));                       // not a member
    }

    /// Branches to `target` when the slot holds a letter of the set. A byte that is no
    /// letter skips the mask test through a local label bound right after it.
    fn if_in(&mut self, e: &mut Emitter, slot: Slot, mask: u32, target: &str) {
        self.locals += 1;
        let target = self.name(target);
        let outside = self.name(&format!("outside_{}", self.locals));
        if self.x86 {
            e.instruction(&format!("lea eax, [{} - 65]", self.wide(slot)));     // distance from the letter A
            e.instruction("cmp eax, 25");                                       // is it a letter at all?
            e.instruction(&format!("ja {outside}"));                            // no: it is in no set
            e.instruction(&format!("mov edx, {mask}"));                         // the set's membership mask
            e.instruction("bt edx, eax");                                       // is the letter's bit set?
            e.instruction(&format!("jc {target}"));                             // a member
        } else {
            e.instruction(&format!("sub w14, {}, #65", self.reg(slot)));        // distance from the letter A
            e.instruction("cmp w14, #25");                                      // is it a letter at all?
            e.instruction(&format!("b.hi {outside}"));                          // no: it is in no set
            e.instruction(&format!("mov w15, #{}", mask & 0xFFFF));             // low half of the set's membership mask
            if mask >> 16 != 0 {
                e.instruction(&format!("movk w15, #{}, lsl #16", mask >> 16));  // high half of the mask
            }
            e.instruction("lsr w15, w15, w14");                                 // bring the letter's bit to position 0
            e.instruction(&format!("tbnz w15, #0, {target}"));                  // a member
        }
        e.label(&outside);
    }

    /// Branches to `target` when the slot holds a letter.
    fn if_alpha(&self, e: &mut Emitter, slot: Slot, target: &str) {
        let target = self.name(target);
        if self.x86 {
            e.instruction(&format!("lea eax, [{} - 65]", self.wide(slot)));     // distance from the letter A
            e.instruction("cmp eax, 25");                                       // is it a letter?
            e.instruction(&format!("jbe {target}"));                            // yes
        } else {
            e.instruction(&format!("sub w14, {}, #65", self.reg(slot)));        // distance from the letter A
            e.instruction("cmp w14, #25");                                      // is it a letter?
            e.instruction(&format!("b.ls {target}"));                           // yes
        }
    }

    /// Branches to `target` unless the slot holds a letter.
    fn if_not_alpha(&self, e: &mut Emitter, slot: Slot, target: &str) {
        let target = self.name(target);
        if self.x86 {
            e.instruction(&format!("lea eax, [{} - 65]", self.wide(slot)));     // distance from the letter A
            e.instruction("cmp eax, 25");                                       // is it a letter?
            e.instruction(&format!("ja {target}"));                             // no
        } else {
            e.instruction(&format!("sub w14, {}, #65", self.reg(slot)));        // distance from the letter A
            e.instruction("cmp w14, #25");                                      // is it a letter?
            e.instruction(&format!("b.hi {target}"));                           // no
        }
    }

    /// Appends one phoneme byte to the result.
    fn put(&self, e: &mut Emitter, byte: u8) {
        if self.x86 {
            e.instruction(&format!("mov BYTE PTR [rdi], {byte}"));              // append the phoneme
            e.instruction("add rdi, 1");                                        // advance the result cursor
        } else {
            e.instruction(&format!("mov w14, #{byte}"));                        // the phoneme
            e.instruction("strb w14, [x24], #1");                               // append it
        }
    }

    /// Appends the current letter to the result.
    fn put_current(&self, e: &mut Emitter) {
        if self.x86 {
            e.instruction("mov BYTE PTR [rdi], r8b");                           // append the letter itself
            e.instruction("add rdi, 1");                                        // advance the result cursor
        } else {
            e.instruction("strb w9, [x24], #1");                                // append the letter itself
        }
    }

    /// Moves the letter index forward.
    fn step(&self, e: &mut Emitter, count: u8) {
        if self.x86 {
            e.instruction(&format!("add rsi, {count}"));                        // consume that many bytes
        } else {
            e.instruction(&format!("add x25, x25, #{count}"));                  // consume that many bytes
        }
    }

    /// Branches to `target` when the letter index is past the word.
    fn if_word_done(&self, e: &mut Emitter, target: &str) {
        let target = self.name(target);
        if self.x86 {
            e.instruction("cmp rsi, r13");                                      // is the word exhausted?
            e.instruction(&format!("jae {target}"));                            // yes
        } else {
            e.instruction("cmp x25, x20");                                      // is the word exhausted?
            e.instruction(&format!("b.hs {target}"));                           // yes
        }
    }

    /// Branches to `target` when a limit is set and the result has reached it.
    fn if_limit_reached(&self, e: &mut Emitter, target: &str) {
        let (target, open) = (self.name(target), self.name("unlimited"));
        if self.x86 {
            e.instruction("test r14, r14");                                     // is there a limit?
            e.instruction(&format!("jz {open}"));                               // no
            e.instruction("mov rax, rdi");                                      // result cursor
            e.instruction("sub rax, rbx");                                      // phonemes so far
            e.instruction("cmp rax, r14");                                      // was the limit reached?
            e.instruction(&format!("jae {target}"));                            // yes
        } else {
            e.instruction(&format!("cbz x21, {open}"));                         // is there a limit?
            e.instruction("sub x14, x24, x23");                                 // phonemes so far
            e.instruction("cmp x14, x21");                                      // was the limit reached?
            e.instruction(&format!("b.hs {target}"));                           // yes
        }
        e.label(&open);
    }
}

/// Emits the rules of the first letter and of the letters after it, ending at `finish`.
fn emit_rules(r: &mut Rules, e: &mut Emitter) {
    use Slot::{AfterNext, Current, Far, Next, Previous};

    // -- skip to the first letter --
    r.bind(e, "lead");
    r.if_word_done(e, "finish");
    r.load(e, Current, 0);
    r.if_alpha(e, Current, "first");
    r.step(e, 1);
    r.jump(e, "lead");

    // -- the first letter --
    r.bind(e, "first");
    r.load(e, Next, 1);
    r.if_ne(e, Current, b'A', "first_silent");
    r.if_ne(e, Next, b'E', "first_a");
    r.put(e, b'E');
    r.step(e, 2);
    r.jump(e, "letter");
    r.bind(e, "first_a");
    r.put(e, b'A');
    r.step(e, 1);
    r.jump(e, "letter");
    r.bind(e, "first_silent");
    r.if_not_in(e, Current, SILENT_BEFORE_N, "first_w");
    r.if_ne(e, Next, b'N', "letter");
    r.put(e, b'N');
    r.step(e, 2);
    r.jump(e, "letter");
    r.bind(e, "first_w");
    r.if_ne(e, Current, b'W', "first_x");
    r.if_ne(e, Next, b'R', "first_wh");
    r.put(e, b'R');
    r.step(e, 2);
    r.jump(e, "letter");
    r.bind(e, "first_wh");
    r.if_eq(e, Next, b'H', "first_w_kept");
    r.if_not_in(e, Next, VOWELS, "letter");
    r.bind(e, "first_w_kept");
    r.put(e, b'W');
    r.step(e, 2);
    r.jump(e, "letter");
    r.bind(e, "first_x");
    r.if_ne(e, Current, b'X', "first_vowel");
    r.put(e, b'S');
    r.step(e, 1);
    r.jump(e, "letter");
    r.bind(e, "first_vowel");
    r.if_not_in(e, Current, LEADING_VOWELS, "letter");
    r.put_current(e);
    r.step(e, 1);

    // -- every further letter --
    r.bind(e, "letter");
    r.if_word_done(e, "finish");
    r.if_limit_reached(e, "finish");
    r.load(e, Current, 0);
    r.if_not_alpha(e, Current, "advance");
    r.load(e, Previous, -1);
    r.if_eq(e, Current, b'C', "distinct");
    r.if_same(e, Current, Previous, "advance");
    r.bind(e, "distinct");
    r.load(e, Next, 1);
    r.load(e, AfterNext, 2);

    r.if_ne(e, Current, b'B', "c");
    r.if_eq(e, Previous, b'M', "advance");
    r.put(e, b'B');
    r.jump(e, "advance");

    r.bind(e, "c");
    r.if_ne(e, Current, b'C', "d");
    r.if_not_in(e, Next, FRONT_VOWELS, "c_back");
    r.if_ne(e, Next, b'I', "c_soft");
    r.if_ne(e, AfterNext, b'A', "c_soft");
    r.put(e, b'X');
    r.jump(e, "advance");
    r.bind(e, "c_soft");
    r.if_eq(e, Previous, b'S', "advance");
    r.put(e, b'S');
    r.jump(e, "advance");
    r.bind(e, "c_back");
    r.if_ne(e, Next, b'H', "c_hard");
    r.put(e, b'X');
    r.step(e, 1);
    r.jump(e, "advance");
    r.bind(e, "c_hard");
    r.put(e, b'K');
    r.jump(e, "advance");

    r.bind(e, "d");
    r.if_ne(e, Current, b'D', "g");
    r.if_ne(e, Next, b'G', "d_plain");
    r.if_not_in(e, AfterNext, FRONT_VOWELS, "d_plain");
    r.put(e, b'J');
    r.step(e, 1);
    r.jump(e, "advance");
    r.bind(e, "d_plain");
    r.put(e, b'T');
    r.jump(e, "advance");

    r.bind(e, "g");
    r.if_ne(e, Current, b'G', "h");
    r.if_ne(e, Next, b'H', "g_n");
    r.load(e, Far, -3);
    r.if_in(e, Far, SILENCES_GH, "advance");
    r.load(e, Far, -4);
    r.if_eq(e, Far, b'H', "advance");
    r.put(e, b'F');
    r.step(e, 1);
    r.jump(e, "advance");
    r.bind(e, "g_n");
    r.if_ne(e, Next, b'N', "g_soft");
    r.if_not_alpha(e, AfterNext, "advance");
    r.if_ne(e, AfterNext, b'E', "g_hard");
    r.load(e, Far, 3);
    r.if_eq(e, Far, b'D', "advance");
    r.jump(e, "g_hard");
    r.bind(e, "g_soft");
    r.if_not_in(e, Next, FRONT_VOWELS, "g_hard");
    r.if_eq(e, Previous, b'G', "g_hard");
    r.put(e, b'J');
    r.jump(e, "advance");
    r.bind(e, "g_hard");
    r.put(e, b'K');
    r.jump(e, "advance");

    r.bind(e, "h");
    r.if_ne(e, Current, b'H', "k");
    r.if_not_in(e, Next, VOWELS, "advance");
    r.if_in(e, Previous, DIGRAPH_LEADS, "advance");
    r.put(e, b'H');
    r.jump(e, "advance");

    r.bind(e, "k");
    r.if_ne(e, Current, b'K', "p");
    r.if_eq(e, Previous, b'C', "advance");
    r.put(e, b'K');
    r.jump(e, "advance");

    r.bind(e, "p");
    r.if_ne(e, Current, b'P', "q");
    r.if_eq(e, Next, b'H', "p_h");
    r.put(e, b'P');
    r.jump(e, "advance");
    r.bind(e, "p_h");
    r.put(e, b'F');
    r.jump(e, "advance");

    r.bind(e, "q");
    r.if_ne(e, Current, b'Q', "s");
    r.put(e, b'K');
    r.jump(e, "advance");

    r.bind(e, "s");
    r.if_ne(e, Current, b'S', "t");
    r.if_ne(e, Next, b'I', "s_h");
    r.if_eq(e, AfterNext, b'O', "s_x");
    r.if_ne(e, AfterNext, b'A', "s_h");
    r.bind(e, "s_x");
    r.put(e, b'X');
    r.jump(e, "advance");
    r.bind(e, "s_h");
    r.if_ne(e, Next, b'H', "s_plain");
    r.put(e, b'X');
    r.step(e, 1);
    r.jump(e, "advance");
    r.bind(e, "s_plain");
    r.put(e, b'S');
    r.jump(e, "advance");

    r.bind(e, "t");
    r.if_ne(e, Current, b'T', "v");
    r.if_ne(e, Next, b'I', "t_h");
    r.if_eq(e, AfterNext, b'O', "t_x");
    r.if_ne(e, AfterNext, b'A', "t_h");
    r.bind(e, "t_x");
    r.put(e, b'X');
    r.jump(e, "advance");
    r.bind(e, "t_h");
    r.if_ne(e, Next, b'H', "t_ch");
    r.put(e, b'0');
    r.step(e, 1);
    r.jump(e, "advance");
    r.bind(e, "t_ch");
    r.if_ne(e, Next, b'C', "t_plain");
    r.if_eq(e, AfterNext, b'H', "advance");
    r.bind(e, "t_plain");
    r.put(e, b'T');
    r.jump(e, "advance");

    r.bind(e, "v");
    r.if_ne(e, Current, b'V', "w");
    r.put(e, b'F');
    r.jump(e, "advance");

    r.bind(e, "w");
    r.if_eq(e, Current, b'W', "glide");
    r.if_ne(e, Current, b'Y', "x");
    r.bind(e, "glide");
    r.if_not_in(e, Next, VOWELS, "advance");
    r.put_current(e);
    r.jump(e, "advance");

    r.bind(e, "x");
    r.if_ne(e, Current, b'X', "z");
    r.put(e, b'K');
    r.put(e, b'S');
    r.jump(e, "advance");

    r.bind(e, "z");
    r.if_ne(e, Current, b'Z', "unchanged");
    r.put(e, b'S');
    r.jump(e, "advance");

    r.bind(e, "unchanged");
    r.if_not_in(e, Current, UNCHANGED, "advance");
    r.put_current(e);

    r.bind(e, "advance");
    r.step(e, 1);
    r.jump(e, "letter");
}

/// Emits `__rt_metaphone` for the active target.
pub fn emit_metaphone(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_metaphone_linux_x86_64(emitter);
        return;
    }
    emit_metaphone_aarch64(emitter);
}

/// Emits the AArch64 `__rt_metaphone` helper: the frame, the uppercased padded copy of the
/// word, the rules, and the publication of the result.
fn emit_metaphone_aarch64(e: &mut Emitter) {
    let p = "__rt_metaphone";
    e.blank();
    e.comment("--- runtime: metaphone ---");
    e.label_global(p);
    e.instruction("sub sp, sp, #80");                                           // allocate the helper frame
    e.instruction("stp x29, x30, [sp, #64]");                                   // save the frame pointer and return address
    e.instruction("add x29, sp, #64");                                          // establish the helper frame pointer
    e.instruction("stp x19, x20, [sp]");                                        // preserve the word registers
    e.instruction("stp x21, x22, [sp, #16]");                                   // preserve the limit and workspace registers
    e.instruction("stp x23, x24, [sp, #32]");                                   // preserve the result registers
    e.instruction("str x25, [sp, #48]");                                        // preserve the letter index register
    e.instruction("mov x19, x1");                                               // source pointer
    e.instruction("mov x20, x2");                                               // source length
    e.instruction("mov x21, x3");                                               // phoneme limit
    e.instruction("add x0, x20, #8");                                           // the word plus four NUL bytes on each side
    e.instruction("bl __rt_heap_alloc");                                        // allocate the workspace
    e.instruction("mov x22, x0");                                               // workspace pointer
    e.instruction("str wzr, [x22]");                                            // four NUL bytes before the word
    e.instruction("add x9, x22, #4");                                           // the word starts after them
    e.instruction("mov x10, #0");                                               // copy index
    e.label(&format!("{p}_upper"));
    e.instruction("cmp x10, x20");                                              // was the whole source copied?
    e.instruction(&format!("b.hs {p}_upper_done"));                             // yes
    e.instruction("ldrb w11, [x19, x10]");                                      // load a source byte
    e.instruction(&format!("cbz w11, {p}_upper_done"));                         // a NUL byte ends the word
    e.instruction("sub w12, w11, #97");                                         // distance from the letter a
    e.instruction("cmp w12, #25");                                              // is it a lowercase letter?
    e.instruction(&format!("b.hi {p}_upper_store"));                            // no: keep it
    e.instruction("sub w11, w11, #32");                                         // uppercase it
    e.label(&format!("{p}_upper_store"));
    e.instruction("strb w11, [x9, x10]");                                       // store the byte
    e.instruction("add x10, x10, #1");                                          // next byte
    e.instruction(&format!("b {p}_upper"));                                     // keep copying
    e.label(&format!("{p}_upper_done"));
    e.instruction("mov x20, x10");                                              // length of the word
    e.instruction("str wzr, [x9, x10]");                                        // four NUL bytes after the word
    e.instruction("mov x19, x9");                                               // the rules read the uppercased word
    e.instruction("lsl x0, x20, #1");                                           // a letter appends at most two bytes
    e.instruction("add x0, x0, #2");                                            // keep the reservation non-empty
    e.instruction("bl __rt_concat_reserve");                                    // reserve the result
    e.instruction("mov x23, x0");                                               // result pointer
    e.instruction("mov x24, x0");                                               // result cursor
    e.instruction("mov x25, #0");                                               // letter index

    let mut rules = Rules { x86: false, locals: 0 };
    emit_rules(&mut rules, e);

    e.label(&format!("{p}_finish"));
    e.instruction("mov x0, x22");                                               // the workspace
    e.instruction("bl __rt_heap_free");                                         // is released
    e.instruction("mov x1, x23");                                               // result pointer
    e.instruction("sub x2, x24, x23");                                          // result length
    e.instruction("bl __rt_concat_publish");                                    // publish the result
    e.instruction("ldp x19, x20, [sp]");                                        // restore the word registers
    e.instruction("ldp x21, x22, [sp, #16]");                                   // restore the limit and workspace registers
    e.instruction("ldp x23, x24, [sp, #32]");                                   // restore the result registers
    e.instruction("ldr x25, [sp, #48]");                                        // restore the letter index register
    e.instruction("ldp x29, x30, [sp, #64]");                                   // restore the frame pointer and return address
    e.instruction("add sp, sp, #80");                                           // release the frame
    e.instruction("ret");                                                       // return to the caller
}

/// Emits the x86_64 SysV `__rt_metaphone` helper: the frame, the uppercased padded copy of
/// the word, the rules, and the publication of the result.
fn emit_metaphone_linux_x86_64(e: &mut Emitter) {
    let p = "__rt_metaphone";
    let x = "_linux_x86_64";
    e.blank();
    e.comment("--- runtime: metaphone ---");
    e.label_global(p);
    e.instruction("push rbp");                                                  // preserve the caller frame pointer
    e.instruction("mov rbp, rsp");                                              // establish the helper frame
    e.instruction("push rbx");                                                  // preserve the result register
    e.instruction("push r12");                                                  // preserve the word register
    e.instruction("push r13");                                                  // preserve the word length register
    e.instruction("push r14");                                                  // preserve the limit register
    e.instruction("push r15");                                                  // preserve the workspace register
    e.instruction("sub rsp, 8");                                                // keep the stack aligned for the calls
    e.instruction("mov r12, rax");                                              // source pointer
    e.instruction("mov r13, rdx");                                              // source length
    e.instruction("mov r14, rdi");                                              // phoneme limit
    e.instruction("lea rax, [r13 + 8]");                                        // the word plus four NUL bytes on each side
    e.instruction("call __rt_heap_alloc");                                      // allocate the workspace
    e.instruction("mov r15, rax");                                              // workspace pointer
    e.instruction("mov DWORD PTR [r15], 0");                                    // four NUL bytes before the word
    e.instruction("lea r9, [r15 + 4]");                                         // the word starts after them
    e.instruction("xor r10d, r10d");                                            // copy index
    e.label(&format!("{p}_upper{x}"));
    e.instruction("cmp r10, r13");                                              // was the whole source copied?
    e.instruction(&format!("jae {p}_upper_done{x}"));                           // yes
    e.instruction("movzx eax, BYTE PTR [r12 + r10]");                           // load a source byte
    e.instruction("test eax, eax");                                             // a NUL byte ends the word
    e.instruction(&format!("jz {p}_upper_done{x}"));                            // stop there
    e.instruction("lea ecx, [rax - 97]");                                       // distance from the letter a
    e.instruction("cmp ecx, 25");                                               // is it a lowercase letter?
    e.instruction(&format!("ja {p}_upper_store{x}"));                           // no: keep it
    e.instruction("sub eax, 32");                                               // uppercase it
    e.label(&format!("{p}_upper_store{x}"));
    e.instruction("mov BYTE PTR [r9 + r10], al");                               // store the byte
    e.instruction("add r10, 1");                                                // next byte
    e.instruction(&format!("jmp {p}_upper{x}"));                                // keep copying
    e.label(&format!("{p}_upper_done{x}"));
    e.instruction("mov r13, r10");                                              // length of the word
    e.instruction("mov DWORD PTR [r9 + r10], 0");                               // four NUL bytes after the word
    e.instruction("mov r12, r9");                                               // the rules read the uppercased word
    e.instruction("lea rax, [r13 + r13 + 2]");                                  // a letter appends at most two bytes
    e.instruction("call __rt_concat_reserve");                                  // reserve the result
    e.instruction("mov rbx, rax");                                              // result pointer
    e.instruction("mov rdi, rax");                                              // result cursor
    e.instruction("xor esi, esi");                                              // letter index

    let mut rules = Rules { x86: true, locals: 0 };
    emit_rules(&mut rules, e);

    e.label(&format!("{p}_finish{x}"));
    e.instruction("mov r12, rdi");                                              // keep the result cursor across the release
    e.instruction("mov rax, r15");                                              // the workspace
    e.instruction("call __rt_heap_free");                                       // is released
    e.instruction("mov rax, rbx");                                              // result pointer
    e.instruction("mov rdx, r12");                                              // result end
    e.instruction("sub rdx, rbx");                                              // result length
    e.instruction("call __rt_concat_publish");                                  // publish the result
    e.instruction("add rsp, 8");                                                // release the alignment slot
    e.instruction("pop r15");                                                   // restore the workspace register
    e.instruction("pop r14");                                                   // restore the limit register
    e.instruction("pop r13");                                                   // restore the word length register
    e.instruction("pop r12");                                                   // restore the word register
    e.instruction("pop rbx");                                                   // restore the result register
    e.instruction("pop rbp");                                                   // restore the caller frame pointer
    e.instruction("ret");                                                       // return to the caller
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Verifies the letter-set masks place each letter at its alphabet position.
    #[test]
    fn letter_sets_are_alphabet_bitmasks() {
        assert_eq!(letters(b"A"), 1);
        assert_eq!(letters(b"Z"), 1 << 25);
        assert_eq!(VOWELS, 0x0010_4111);
        assert_eq!(UNCHANGED.count_ones(), 6);
    }

    /// Verifies both targets emit every rule label once and release the workspace.
    #[test]
    fn metaphone_is_emitted_on_all_targets() {
        for name in ["macos-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_metaphone(&mut emitter);
            let assembly = emitter.output();
            let suffix = if name == "linux-x86_64" { "_linux_x86_64" } else { "" };
            for rule in ["lead", "first", "letter", "g_n", "t_ch", "unchanged", "advance", "finish"] {
                let label = format!("__rt_metaphone_{rule}{suffix}:\n");
                assert_eq!(assembly.matches(&label).count(), 1, "{name}: {label}");
            }
            assert!(assembly.contains("__rt_heap_free"), "{name}");
        }
    }
}
