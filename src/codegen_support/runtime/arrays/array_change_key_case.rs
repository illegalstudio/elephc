//! Purpose:
//! Emits the `__rt_array_change_key_case` runtime helper for the PHP
//! `array_change_key_case` builtin.
//!
//! Called from:
//! - The ArrayChangeKeyCase backend path.
//!
//! Key details:
//! - Takes a borrowed, validated array triple and the `$case` word in the first two C
//!   arguments and returns an owned boxed keyed array.
//! - Every non-zero `$case` folds to upper case, as in PHP 8.5; under PHP 8.6 the lowering
//!   has already rejected values other than 0 and 1. Only the ASCII letters of a
//!   string key are folded; an integer key and every other byte are kept.
//! - Each value gets a fresh Mixed owner that the result takes over. Two keys that fold to
//!   the same key keep the first position and the last value, as in PHP: the hash set
//!   replaces the value in place.
//! - A folded key is built in a heap workspace that is freed once the hash has taken its
//!   own copy. No user code runs, so the helper needs no exception boundary.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch, value_boxing};
use crate::types::PhpType;

const FRAME: usize = 128;
const SOURCE: usize = 8;
const CASE: usize = 16;
const PAYLOAD: usize = 24;
const CURSOR: usize = 32;
const ANSWER: usize = 40;
const INPUT: usize = 48;
const KEY_LO: usize = 56;
const KEY_HI: usize = 64;
const ENTRY: usize = 88;
const FOLDED: usize = 96;

/// Emits `__rt_array_change_key_case` for the active target.
pub fn emit_array_change_key_case(emitter: &mut Emitter) {
    let result = abi::int_result_reg(emitter);
    let p = "__rt_array_change_key_case";
    emitter.blank();
    emitter.comment("--- runtime: array_change_key_case ---");
    emitter.label_global(p);
    abi::emit_frame_prologue(emitter, FRAME);
    for (index, offset) in [SOURCE, CASE].into_iter().enumerate() {
        abi::store_at_offset(emitter, abi::int_arg_reg_name(emitter.target, index), offset);
    }
    for offset in [CURSOR, INPUT, FOLDED] {
        clear_slot(emitter, offset);
    }
    abi::load_at_offset(emitter, result, SOURCE);
    abi::emit_call_label(emitter, "__rt_mixed_unbox");
    abi::store_at_offset(emitter, value_low_reg(emitter), PAYLOAD);
    abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(emitter.target, 0), 4);
    abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(emitter.target, 1), 7);
    abi::emit_call_label(emitter, "__rt_hash_new");
    value_boxing::emit_box_current_owned_value_as_mixed(emitter, &PhpType::AssocArray {
        key: Box::new(PhpType::Mixed), value: Box::new(PhpType::Mixed),
    });
    abi::store_at_offset(emitter, result, ANSWER);

    // -- take the next entry: its key words and a fresh owner of its value --
    emitter.label(&format!("{p}_next"));
    for (index, offset) in [PAYLOAD, CURSOR].into_iter().enumerate() {
        abi::load_at_offset(emitter, abi::int_arg_reg_name(emitter.target, index), offset);
    }
    abi::emit_call_label(emitter, "__rt_array_iter_next");
    let (keys, values) = if emitter.target.arch == Arch::AArch64 {
        emitter.instruction("cmn x0, #1");                                      // did the iterator report the end?
        emitter.instruction(&format!("b.eq {p}_done"));                         // yes: every entry was copied
        (["x1", "x2"], ["x3", "x4", "x5"])
    } else {
        emitter.instruction("cmp rax, -1");                                     // did the iterator report the end?
        emitter.instruction(&format!("je {p}_done"));                           // yes: every entry was copied
        (["rcx", "rdx"], ["r8", "r9", "r10"])
    };
    abi::store_at_offset(emitter, result, CURSOR);
    for (reg, offset) in keys.into_iter().zip([KEY_LO, KEY_HI]) {
        abi::store_at_offset(emitter, reg, offset);
    }
    for (reg, offset) in values.into_iter().zip([ENTRY, ENTRY - 8, ENTRY - 16]) {
        abi::store_at_offset(emitter, reg, offset);
    }
    abi::emit_frame_slot_address(emitter, result, ENTRY);
    abi::emit_call_label(emitter, "__rt_mixed_unbox");
    if emitter.target.arch == Arch::X86_64 {
        emitter.instruction("mov rsi, rdx");                                    // the retaining constructor takes the high word in rsi
    }
    abi::emit_call_label(emitter, "__rt_mixed_from_value");
    abi::store_at_offset(emitter, result, INPUT);

    // -- a string key is folded into a workspace; an integer key is stored as it is --
    match emitter.target.arch {
        Arch::AArch64 => emit_fold_key_aarch64(emitter, p),
        Arch::X86_64 => emit_fold_key_linux_x86_64(emitter, p),
    }

    emitter.label(&format!("{p}_store"));
    for (index, offset) in [ANSWER, KEY_LO, KEY_HI, INPUT].into_iter().enumerate() {
        abi::load_at_offset(emitter, abi::int_arg_reg_name(emitter.target, index), offset);
    }
    clear_slot(emitter, INPUT);
    abi::emit_call_label(emitter, "__rt_mixed_array_set");
    abi::load_at_offset(emitter, result, FOLDED);
    abi::emit_branch_if_int_result_zero(emitter, &format!("{p}_next"));
    clear_slot(emitter, FOLDED);
    abi::emit_call_label(emitter, "__rt_heap_free");
    abi::emit_jump(emitter, &format!("{p}_next"));

    emitter.label(&format!("{p}_done"));
    abi::load_at_offset(emitter, result, ANSWER);
    abi::emit_frame_restore(emitter, FRAME);
    abi::emit_return(emitter);
}

/// Emits the AArch64 key folding: a negative high word marks an integer key, which skips
/// to the store; a string key is copied into a heap workspace with its ASCII letters folded.
fn emit_fold_key_aarch64(emitter: &mut Emitter, p: &str) {
    abi::load_at_offset(emitter, "x0", KEY_HI);
    emitter.instruction(&format!("tbnz x0, #63, {p}_store"));                   // an integer key is kept as it is
    emitter.instruction("add x0, x0, #1");                                      // key length, never an empty allocation
    emitter.instruction("bl __rt_heap_alloc");                                  // allocate the folded key
    abi::store_at_offset(emitter, "x0", FOLDED);
    emitter.instruction("mov x11, x0");                                         // folded key pointer
    abi::load_at_offset(emitter, "x9", KEY_LO);
    abi::load_at_offset(emitter, "x10", KEY_HI);
    abi::load_at_offset(emitter, "x12", CASE);
    abi::store_at_offset(emitter, "x11", KEY_LO);
    emitter.instruction("mov x13, #0");                                         // byte index
    emitter.label(&format!("{p}_fold"));
    emitter.instruction("cmp x13, x10");                                        // was every byte folded?
    emitter.instruction(&format!("b.hs {p}_store"));                            // yes: store under the folded key
    emitter.instruction("ldrb w14, [x9, x13]");                                 // load a key byte
    emitter.instruction(&format!("cbnz x12, {p}_fold_upper"));                  // every non-zero case folds to upper case
    emitter.instruction("sub w15, w14, #65");                                   // distance from the letter A
    emitter.instruction("cmp w15, #25");                                        // is it an uppercase letter?
    emitter.instruction(&format!("b.hi {p}_fold_keep"));                        // no: keep the byte
    emitter.instruction("add w14, w14, #32");                                   // fold it to lower case
    emitter.instruction(&format!("b {p}_fold_keep"));                           // store the folded byte
    emitter.label(&format!("{p}_fold_upper"));
    emitter.instruction("sub w15, w14, #97");                                   // distance from the letter a
    emitter.instruction("cmp w15, #25");                                        // is it a lowercase letter?
    emitter.instruction(&format!("b.hi {p}_fold_keep"));                        // no: keep the byte
    emitter.instruction("sub w14, w14, #32");                                   // fold it to upper case
    emitter.label(&format!("{p}_fold_keep"));
    emitter.instruction("strb w14, [x11, x13]");                                // store the byte
    emitter.instruction("add x13, x13, #1");                                    // next byte
    emitter.instruction(&format!("b {p}_fold"));                                // keep folding
}

/// Emits the x86_64 key folding: a negative high word marks an integer key, which skips to
/// the store; a string key is copied into a heap workspace with its ASCII letters folded.
fn emit_fold_key_linux_x86_64(emitter: &mut Emitter, p: &str) {
    abi::load_at_offset(emitter, "rax", KEY_HI);
    emitter.instruction("test rax, rax");                                       // is the key an integer?
    emitter.instruction(&format!("js {p}_store"));                              // yes: it is kept as it is
    emitter.instruction("add rax, 1");                                          // key length, never an empty allocation
    emitter.instruction("call __rt_heap_alloc");                                // allocate the folded key
    abi::store_at_offset(emitter, "rax", FOLDED);
    emitter.instruction("mov r10, rax");                                        // folded key pointer
    abi::load_at_offset(emitter, "r8", KEY_LO);
    abi::load_at_offset(emitter, "r9", KEY_HI);
    abi::load_at_offset(emitter, "r11", CASE);
    abi::store_at_offset(emitter, "r10", KEY_LO);
    emitter.instruction("xor ecx, ecx");                                        // byte index
    emitter.label(&format!("{p}_fold"));
    emitter.instruction("cmp rcx, r9");                                         // was every byte folded?
    emitter.instruction(&format!("jae {p}_store"));                             // yes: store under the folded key
    emitter.instruction("movzx eax, BYTE PTR [r8 + rcx]");                      // load a key byte
    emitter.instruction("test r11, r11");                                       // which direction?
    emitter.instruction(&format!("jnz {p}_fold_upper"));                        // every non-zero case folds to upper case
    emitter.instruction("lea edx, [rax - 65]");                                 // distance from the letter A
    emitter.instruction("cmp edx, 25");                                         // is it an uppercase letter?
    emitter.instruction(&format!("ja {p}_fold_keep"));                          // no: keep the byte
    emitter.instruction("add eax, 32");                                         // fold it to lower case
    emitter.instruction(&format!("jmp {p}_fold_keep"));                         // store the folded byte
    emitter.label(&format!("{p}_fold_upper"));
    emitter.instruction("lea edx, [rax - 97]");                                 // distance from the letter a
    emitter.instruction("cmp edx, 25");                                         // is it a lowercase letter?
    emitter.instruction(&format!("ja {p}_fold_keep"));                          // no: keep the byte
    emitter.instruction("sub eax, 32");                                         // fold it to upper case
    emitter.label(&format!("{p}_fold_keep"));
    emitter.instruction("mov BYTE PTR [r10 + rcx], al");                        // store the byte
    emitter.instruction("add rcx, 1");                                          // next byte
    emitter.instruction(&format!("jmp {p}_fold"));                              // keep folding
}

/// Clears a frame slot without clobbering the current owner or any of the first four C arguments.
fn clear_slot(emitter: &mut Emitter, offset: usize) {
    let scratch = abi::secondary_scratch_reg(emitter);
    abi::emit_load_int_immediate(emitter, scratch, 0);
    abi::store_at_offset(emitter, scratch, offset);
}

/// Returns the register holding the unboxed low word after `__rt_mixed_unbox`.
fn value_low_reg(emitter: &Emitter) -> &'static str {
    if emitter.target.arch == Arch::AArch64 { "x1" } else { "rdi" }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Verifies every target iterates the source, folds string keys in a workspace it frees,
    /// and stores each entry into the boxed result.
    #[test]
    fn array_change_key_case_is_emitted_on_all_targets() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_array_change_key_case(&mut emitter);
            let asm = emitter.output();
            let iterator = asm.find("__rt_array_iter_next").expect("iterates the source");
            let store = asm.find("__rt_mixed_array_set").expect("stores into the result");
            let free = asm.find("__rt_heap_free").expect("frees the folded key");
            assert!(iterator < store && store < free, "{name}");
            assert_eq!(asm.matches("__rt_array_change_key_case_fold_upper:").count(), 1, "{name}");
            assert!(asm.contains("__rt_heap_alloc"), "{name}");
        }
    }
}
