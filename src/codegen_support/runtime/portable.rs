//! Purpose:
//! A two-architecture macro assembler for runtime helpers whose control flow is the same on
//! AArch64 and x86_64: each operation emits the equivalent one to four instructions for the
//! active target, so a byte-oriented PHP builtin is written once instead of twice.
//!
//! Called from:
//! - Runtime emitters of the ext/standard builtins ported from PHP source (`unpack`, ...).
//!
//! Key details:
//! - There is no register allocation and no optimization: an operation names its registers,
//!   and long-lived state belongs in frame slots (`load` / `store`).
//! - `t` holds six caller-saved temporaries: AArch64 `x9`..`x14`, x86_64 `r8`, `r9`, `r10`,
//!   `r11`, `rsi`, `rdi`. Every call clobbers them. On x86_64 four of them are C argument
//!   registers, so arguments are loaded from slots after the temporaries are dead.
//! - `x16`/`x17` and `rax`/`rcx`/`rdx` are scratch of the operations themselves
//!   (`divmod10`, `f32_to_f64`); they are also the result and argument registers, so an
//!   operation documents when it touches them.
//! - Frame slots must stay within 248 bytes of the frame pointer: beyond that AArch64 needs
//!   `x9`, the first temporary, to address them.
//! - Local labels are `<prefix>_<name>`; `fresh` numbers the labels of emitted loops.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Branch conditions of `br` and `bri`. `Lo`/`Ls`/`Hi`/`Hs` compare unsigned.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cond {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Lo,
    Ls,
    Hi,
    Hs,
}

/// The macro assembler: an emitter, the target's register names and a label prefix.
pub(crate) struct Asm<'a> {
    /// The emitter the instructions go to.
    pub e: &'a mut Emitter,
    /// The six caller-saved temporaries.
    pub t: [&'static str; 6],
    /// The integer result register, which is also the heap allocator's argument.
    pub ret: &'static str,
    /// The registers `__rt_mixed_from_value` takes the tag, low word and high word in.
    pub boxed: [&'static str; 3],
    /// The string result pair, which `__rt_hash_normalize_key` and `__rt_str_persist` use.
    pub text: [&'static str; 2],
    /// The registers `__rt_diag_warning` takes the message pointer and length in.
    pub message: [&'static str; 2],
    /// What `__rt_hash_iter_next` returns: the next cursor, the key pointer and length, the
    /// value's low and high words and its tag.
    pub entry: [&'static str; 6],
    /// What `__rt_mixed_unbox` returns: the tag and the value's low and high words.
    pub unboxed: [&'static str; 3],
    /// The registers `__rt_object_to_hash` takes the cast mode and the scope class in; the
    /// object itself goes in `ret`.
    pub projection: [&'static str; 2],
    prefix: String,
    x86: bool,
    next: usize,
}

impl<'a> Asm<'a> {
    /// Wraps `emitter` for a helper whose local labels start with `prefix`.
    pub(crate) fn new(emitter: &'a mut Emitter, prefix: &str) -> Self {
        let x86 = emitter.target.arch == Arch::X86_64;
        let ret = abi::int_result_reg(emitter);
        Self {
            e: emitter,
            t: if x86 {
                ["r8", "r9", "r10", "r11", "rsi", "rdi"]
            } else {
                ["x9", "x10", "x11", "x12", "x13", "x14"]
            },
            ret,
            boxed: if x86 { ["rax", "rdi", "rsi"] } else { ["x0", "x1", "x2"] },
            text: if x86 { ["rax", "rdx"] } else { ["x1", "x2"] },
            message: if x86 { ["rdi", "rsi"] } else { ["x1", "x2"] },
            entry: if x86 {
                ["rax", "rdi", "rdx", "rcx", "r8", "r9"]
            } else {
                ["x0", "x1", "x2", "x3", "x4", "x5"]
            },
            unboxed: if x86 { ["rax", "rdi", "rdx"] } else { ["x0", "x1", "x2"] },
            projection: if x86 { ["rdx", "rcx"] } else { ["x1", "x2"] },
            prefix: prefix.to_string(),
            x86,
            next: 0,
        }
    }

    /// Returns the C argument register at `index`.
    pub(crate) fn arg(&self, index: usize) -> &'static str {
        abi::int_arg_reg_name(self.e.target, index)
    }

    /// Returns the helper-local label `<prefix>_<name>`.
    pub(crate) fn local(&self, name: &str) -> String {
        format!("{}_{}", self.prefix, name)
    }

    /// Returns a new numbered helper-local label.
    pub(crate) fn fresh(&mut self, name: &str) -> String {
        self.next += 1;
        format!("{}_{}_{}", self.prefix, name, self.next)
    }

    /// Binds the helper-local label `name`.
    pub(crate) fn label(&mut self, name: &str) {
        let label = self.local(name);
        self.e.label(&label);
    }

    /// Binds a label returned by `fresh`.
    pub(crate) fn bind(&mut self, label: &str) {
        self.e.label(label);
    }

    /// Emits a comment line.
    pub(crate) fn note(&mut self, text: &str) {
        self.e.comment(text);
    }

    /// Jumps to the helper-local label `name`.
    pub(crate) fn jmp(&mut self, name: &str) {
        let label = self.local(name);
        abi::emit_jump(self.e, &label);
    }

    /// Calls a runtime helper.
    pub(crate) fn call(&mut self, symbol: &str) {
        abi::emit_call_label(self.e, symbol);
    }

    /// Copies `src` into `dst`.
    pub(crate) fn mov(&mut self, dst: &str, src: &str) {
        abi::emit_reg_move(self.e, dst, src);
    }

    /// Loads an integer constant.
    pub(crate) fn li(&mut self, dst: &str, value: i64) {
        abi::emit_load_int_immediate(self.e, dst, value);
    }

    /// Loads a frame slot.
    pub(crate) fn load(&mut self, dst: &str, slot: usize) {
        assert!(slot <= 248, "frame slot {slot} is out of the single-instruction range");
        abi::load_at_offset(self.e, dst, slot);
    }

    /// Stores a register into a frame slot.
    pub(crate) fn store(&mut self, src: &str, slot: usize) {
        assert!(slot <= 248, "frame slot {slot} is out of the single-instruction range");
        abi::store_at_offset(self.e, src, slot);
    }

    /// Loads the address of the frame area that starts `offset` bytes below the frame pointer.
    pub(crate) fn area(&mut self, dst: &str, offset: usize) {
        abi::emit_frame_slot_address(self.e, dst, offset);
    }

    /// Loads the address of a runtime data symbol.
    pub(crate) fn symbol(&mut self, dst: &str, symbol: &str) {
        abi::emit_symbol_address(self.e, dst, symbol);
    }

    /// Loads the 64-bit word at `base + offset`.
    pub(crate) fn load_word(&mut self, dst: &str, base: &str, offset: usize) {
        if self.x86 {
            self.e.instruction(&format!("mov {dst}, QWORD PTR [{base} + {offset}]")); // load a word of the record
        } else {
            self.e.instruction(&format!("ldr {dst}, [{base}, #{offset}]"));     // load a word of the record
        }
    }

    /// Stores a 64-bit word at `base + offset`.
    pub(crate) fn store_word(&mut self, src: &str, base: &str, offset: usize) {
        if self.x86 {
            self.e.instruction(&format!("mov QWORD PTR [{base} + {offset}], {src}")); // store a word of the record
        } else {
            self.e.instruction(&format!("str {src}, [{base}, #{offset}]"));     // store a word of the record
        }
    }

    /// Adds `src` to `dst`.
    pub(crate) fn add(&mut self, dst: &str, src: &str) {
        if self.x86 {
            self.e.instruction(&format!("add {dst}, {src}"));                   // add the operand
        } else {
            self.e.instruction(&format!("add {dst}, {dst}, {src}"));            // add the operand
        }
    }

    /// Subtracts `src` from `dst`.
    pub(crate) fn sub(&mut self, dst: &str, src: &str) {
        if self.x86 {
            self.e.instruction(&format!("sub {dst}, {src}"));                   // subtract the operand
        } else {
            self.e.instruction(&format!("sub {dst}, {dst}, {src}"));            // subtract the operand
        }
    }

    /// Adds a constant in `0..=4095` to `dst`.
    pub(crate) fn addi(&mut self, dst: &str, value: u32) {
        assert!(value <= 4095);
        if self.x86 {
            self.e.instruction(&format!("add {dst}, {value}"));                 // add the constant
        } else {
            self.e.instruction(&format!("add {dst}, {dst}, #{value}"));         // add the constant
        }
    }

    /// Subtracts a constant in `0..=4095` from `dst`.
    pub(crate) fn subi(&mut self, dst: &str, value: u32) {
        assert!(value <= 4095);
        if self.x86 {
            self.e.instruction(&format!("sub {dst}, {value}"));                 // subtract the constant
        } else {
            self.e.instruction(&format!("sub {dst}, {dst}, #{value}"));         // subtract the constant
        }
    }

    /// Shifts `dst` left by `bits`.
    pub(crate) fn shl(&mut self, dst: &str, bits: u32) {
        if self.x86 {
            self.e.instruction(&format!("shl {dst}, {bits}"));                  // shift left
        } else {
            self.e.instruction(&format!("lsl {dst}, {dst}, #{bits}"));          // shift left
        }
    }

    /// Shifts `dst` right by `bits`, filling with zeros.
    pub(crate) fn shr(&mut self, dst: &str, bits: u32) {
        if self.x86 {
            self.e.instruction(&format!("shr {dst}, {bits}"));                  // shift right, unsigned
        } else {
            self.e.instruction(&format!("lsr {dst}, {dst}, #{bits}"));          // shift right, unsigned
        }
    }

    /// Keeps the low `bits` bits of `dst` (1 to 31).
    pub(crate) fn keep_low(&mut self, dst: &str, bits: u32) {
        assert!((1..=31).contains(&bits));
        let mask = (1u64 << bits) - 1;
        if self.x86 {
            self.e.instruction(&format!("and {dst}, {mask}"));                  // keep the low bits
        } else {
            self.e.instruction(&format!("and {dst}, {dst}, #{mask}"));          // keep the low bits
        }
    }

    /// Loads the byte at `base + index`, zero-extended.
    pub(crate) fn ldrb(&mut self, dst: &str, base: &str, index: &str) {
        if self.x86 {
            self.e.instruction(&format!("movzx {}, BYTE PTR [{base} + {index}]", low32(dst))); // load a byte
        } else {
            self.e.instruction(&format!("ldrb {}, [{base}, {index}]", low32(dst))); // load a byte
        }
    }

    /// Stores the low byte of `src` at `base + index`.
    pub(crate) fn strb(&mut self, src: &str, base: &str, index: &str) {
        if self.x86 {
            self.e.instruction(&format!("mov BYTE PTR [{base} + {index}], {}", low8(src))); // store a byte
        } else {
            self.e.instruction(&format!("strb {}, [{base}, {index}]", low32(src))); // store a byte
        }
    }

    /// Loads the little-endian value of `width` bytes (2, 4 or 8) at `base + index`,
    /// zero-extended. Neither target needs the address to be aligned.
    pub(crate) fn load_le(&mut self, dst: &str, base: &str, index: &str, width: u8) {
        match (self.x86, width) {
            (true, 2) => {
                self.e.instruction(&format!("movzx {}, WORD PTR [{base} + {index}]", low32(dst))); // load two bytes
            }
            (true, 4) => {
                self.e.instruction(&format!("mov {}, DWORD PTR [{base} + {index}]", low32(dst))); // load four bytes
            }
            (true, 8) => {
                self.e.instruction(&format!("mov {dst}, QWORD PTR [{base} + {index}]")); // load eight bytes
            }
            (false, 2) => {
                self.e.instruction(&format!("ldrh {}, [{base}, {index}]", low32(dst))); // load two bytes
            }
            (false, 4) => {
                self.e.instruction(&format!("ldr {}, [{base}, {index}]", low32(dst))); // load four bytes
            }
            (false, 8) => {
                self.e.instruction(&format!("ldr {dst}, [{base}, {index}]"));   // load eight bytes
            }
            _ => panic!("unsupported load width {width}"),
        }
    }

    /// Stores the low four bytes of `src`, little-endian, at `base + index`. Neither target
    /// needs the address to be aligned.
    pub(crate) fn store32(&mut self, src: &str, base: &str, index: &str) {
        if self.x86 {
            self.e.instruction(&format!("mov DWORD PTR [{base} + {index}], {}", low32(src))); // store four bytes
        } else {
            self.e.instruction(&format!("str {}, [{base}, {index}]", low32(src))); // store four bytes
        }
    }

    /// Reverses the bytes of the low `width` bytes (2, 4 or 8) of a zero-extended value.
    pub(crate) fn byte_swap(&mut self, dst: &str, width: u8) {
        match (self.x86, width) {
            (true, 2) => {
                self.e.instruction(&format!("rol {}, 8", low16(dst)));          // swap the two bytes
            }
            (true, 4) => {
                self.e.instruction(&format!("bswap {}", low32(dst)));           // reverse four bytes
            }
            (true, 8) => {
                self.e.instruction(&format!("bswap {dst}"));                    // reverse eight bytes
            }
            (false, 2) => {
                self.e.instruction(&format!("rev16 {0}, {0}", low32(dst)));     // swap the two bytes
            }
            (false, 4) => {
                self.e.instruction(&format!("rev {0}, {0}", low32(dst)));       // reverse four bytes
            }
            (false, 8) => {
                self.e.instruction(&format!("rev {dst}, {dst}"));               // reverse eight bytes
            }
            _ => panic!("unsupported swap width {width}"),
        }
    }

    /// Sign-extends the low `width` bytes (1, 2 or 4) of `dst` to 64 bits.
    pub(crate) fn sign_extend(&mut self, dst: &str, width: u8) {
        match (self.x86, width) {
            (true, 1) => {
                self.e.instruction(&format!("movsx {dst}, {}", low8(dst)));     // sign-extend a byte
            }
            (true, 2) => {
                self.e.instruction(&format!("movsx {dst}, {}", low16(dst)));    // sign-extend two bytes
            }
            (true, 4) => {
                self.e.instruction(&format!("movsxd {dst}, {}", low32(dst)));   // sign-extend four bytes
            }
            (false, 1) => {
                self.e.instruction(&format!("sxtb {dst}, {}", low32(dst)));     // sign-extend a byte
            }
            (false, 2) => {
                self.e.instruction(&format!("sxth {dst}, {}", low32(dst)));     // sign-extend two bytes
            }
            (false, 4) => {
                self.e.instruction(&format!("sxtw {dst}, {}", low32(dst)));     // sign-extend four bytes
            }
            _ => panic!("unsupported extension width {width}"),
        }
    }

    /// Replaces the IEEE-754 single bits in the low half of `dst` with the bits of the same
    /// value as a double. Clobbers the first floating-point register.
    pub(crate) fn f32_to_f64(&mut self, dst: &str) {
        if self.x86 {
            self.e.instruction(&format!("movd xmm0, {}", low32(dst)));          // the single's bits
            self.e.instruction("cvtss2sd xmm0, xmm0");                          // widen to a double
            self.e.instruction(&format!("movq {dst}, xmm0"));                   // the double's bits
        } else {
            self.e.instruction(&format!("fmov s0, {}", low32(dst)));            // the single's bits
            self.e.instruction("fcvt d0, s0");                                  // widen to a double
            self.e.instruction(&format!("fmov {dst}, d0"));                     // the double's bits
        }
    }

    /// Moves the raw bits in `src` into the first floating-point argument register.
    pub(crate) fn bits_to_float_arg(&mut self, src: &str) {
        if self.x86 {
            self.e.instruction(&format!("movq xmm0, {src}"));                   // the double a formatter reads
        } else {
            self.e.instruction(&format!("fmov d0, {src}"));                     // the double a formatter reads
        }
    }

    /// Divides the unsigned `value` by ten in place and leaves the remainder in `rem`.
    /// Clobbers `x16`/`x17` or `rax`/`rcx`/`rdx`; neither operand may be one of those.
    pub(crate) fn divmod10(&mut self, value: &str, rem: &str) {
        if self.x86 {
            self.e.instruction(&format!("mov rax, {value}"));                   // dividend
            self.e.instruction("xor edx, edx");                                 // with a zero high half
            self.e.instruction("mov ecx, 10");                                  // divisor
            self.e.instruction("div rcx");                                      // quotient in rax, remainder in rdx
            self.e.instruction(&format!("mov {value}, rax"));                   // keep the quotient
            self.e.instruction(&format!("mov {rem}, rdx"));                     // and the digit
        } else {
            self.e.instruction("mov x16, #10");                                 // divisor
            self.e.instruction(&format!("udiv x17, {value}, x16"));             // quotient
            self.e.instruction(&format!("msub {rem}, x17, x16, {value}"));      // the digit is the remainder
            self.e.instruction(&format!("mov {value}, x17"));                   // keep the quotient
        }
    }

    /// Branches to a label when `left <cond> right`.
    pub(crate) fn branch(&mut self, cond: Cond, left: &str, right: &str, label: &str) {
        self.e.instruction(&format!("cmp {left}, {right}"));                    // compare the operands
        self.jump_if(cond, label);
    }

    /// Branches to a label when `left <cond> value`, for a constant in `-4095..=4095`.
    pub(crate) fn branch_const(&mut self, cond: Cond, left: &str, value: i64, label: &str) {
        assert!((-4095..=4095).contains(&value));
        if self.x86 {
            self.e.instruction(&format!("cmp {left}, {value}"));                // compare with the constant
        } else if value < 0 {
            self.e.instruction(&format!("cmn {left}, #{}", -value));            // compare with the negative constant
        } else {
            self.e.instruction(&format!("cmp {left}, #{value}"));               // compare with the constant
        }
        self.jump_if(cond, label);
    }

    /// `branch` to the helper-local label `name`.
    pub(crate) fn br(&mut self, cond: Cond, left: &str, right: &str, name: &str) {
        let label = self.local(name);
        self.branch(cond, left, right, &label);
    }

    /// `branch_const` to the helper-local label `name`.
    pub(crate) fn bri(&mut self, cond: Cond, left: &str, value: i64, name: &str) {
        let label = self.local(name);
        self.branch_const(cond, left, value, &label);
    }

    /// Emits the conditional jump that follows a comparison.
    fn jump_if(&mut self, cond: Cond, label: &str) {
        let (arm, intel) = match cond {
            Cond::Eq => ("eq", "e"),
            Cond::Ne => ("ne", "ne"),
            Cond::Lt => ("lt", "l"),
            Cond::Le => ("le", "le"),
            Cond::Gt => ("gt", "g"),
            Cond::Ge => ("ge", "ge"),
            Cond::Lo => ("lo", "b"),
            Cond::Ls => ("ls", "be"),
            Cond::Hi => ("hi", "a"),
            Cond::Hs => ("hs", "ae"),
        };
        if self.x86 {
            self.e.instruction(&format!("j{intel} {label}"));                   // take the branch when the condition holds
        } else {
            self.e.instruction(&format!("b.{arm} {label}"));                    // take the branch when the condition holds
        }
    }

    /// Appends `count` bytes of the data symbol `symbol` at `dest + len` and advances `len`.
    /// `pointer`, `index` and `byte` are scratch.
    pub(crate) fn append_symbol(
        &mut self,
        dest: &str,
        len: &str,
        symbol: &str,
        count: usize,
        [pointer, index, byte]: [&str; 3],
    ) {
        let copy = self.fresh("copy");
        self.symbol(pointer, symbol);
        self.li(index, 0);
        self.bind(&copy);
        self.ldrb(byte, pointer, index);
        self.strb(byte, dest, len);
        self.addi(len, 1);
        self.addi(index, 1);
        self.branch_const(Cond::Lo, index, count as i64, &copy);
    }

    /// Appends `count` bytes read from `source` at `dest + len` and advances `len`; a zero
    /// count copies nothing. `index` and `byte` are scratch.
    pub(crate) fn append_bytes(
        &mut self,
        dest: &str,
        len: &str,
        source: &str,
        count: &str,
        [index, byte]: [&str; 2],
    ) {
        let copy = self.fresh("bytes");
        let done = self.fresh("copied");
        self.li(index, 0);
        self.bind(&copy);
        self.branch(Cond::Hs, index, count, &done);
        self.ldrb(byte, source, index);
        self.strb(byte, dest, len);
        self.addi(len, 1);
        self.addi(index, 1);
        abi::emit_jump(self.e, &copy);
        self.bind(&done);
    }

    /// Appends the decimal digits of the unsigned `value` at `dest + len` and advances `len`.
    /// `value` is consumed; `copy`, `digits` and `digit` are scratch. See `divmod10` for the
    /// fixed registers this clobbers.
    pub(crate) fn append_decimal(
        &mut self,
        dest: &str,
        len: &str,
        value: &str,
        [copy, digits, digit]: [&str; 3],
    ) {
        let count = self.fresh("digits");
        let write = self.fresh("write");
        self.mov(copy, value);
        self.li(digits, 0);
        self.bind(&count);
        self.divmod10(copy, digit);
        self.addi(digits, 1);
        self.branch_const(Cond::Ne, copy, 0, &count);
        self.add(len, digits);
        self.mov(copy, len);
        self.bind(&write);
        self.divmod10(value, digit);
        self.addi(digit, 48);
        self.subi(copy, 1);
        self.strb(digit, dest, copy);
        self.branch_const(Cond::Ne, value, 0, &write);
    }
}

/// Returns the 32-bit name of a 64-bit general register.
fn low32(reg: &str) -> String {
    if let Some(number) = reg.strip_prefix('x') {
        return format!("w{number}");
    }
    match reg {
        "rax" => "eax".into(),
        "rcx" => "ecx".into(),
        "rdx" => "edx".into(),
        "rsi" => "esi".into(),
        "rdi" => "edi".into(),
        _ => format!("{reg}d"),
    }
}

/// Returns the 16-bit name of an x86_64 general register.
fn low16(reg: &str) -> String {
    match reg {
        "rax" => "ax".into(),
        "rcx" => "cx".into(),
        "rdx" => "dx".into(),
        "rsi" => "si".into(),
        "rdi" => "di".into(),
        _ => format!("{reg}w"),
    }
}

/// Returns the 8-bit name of an x86_64 general register.
fn low8(reg: &str) -> String {
    match reg {
        "rax" => "al".into(),
        "rcx" => "cl".into(),
        "rdx" => "dl".into(),
        "rsi" => "sil".into(),
        "rdi" => "dil".into(),
        _ => format!("{reg}b"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Verifies the sub-register names both targets need for byte and word operations.
    #[test]
    fn sub_register_names_follow_each_target() {
        assert_eq!(low32("x9"), "w9");
        assert_eq!(low32("r8"), "r8d");
        assert_eq!(low32("rsi"), "esi");
        assert_eq!(low16("r10"), "r10w");
        assert_eq!(low16("rdi"), "di");
        assert_eq!(low8("r11"), "r11b");
        assert_eq!(low8("rsi"), "sil");
    }

    /// Verifies one operation of each kind emits the matching instruction on both targets.
    #[test]
    fn operations_emit_equivalent_instructions_on_both_targets() {
        for (name, expected) in [
            ("macos-aarch64", ["ldrb w10, [x9, x11]", "rev w10, w10", "b.hs demo_end", "udiv x17, x10, x16"]),
            ("linux-x86_64", ["movzx r9d, BYTE PTR [r8 + r10]", "bswap r9d", "jae demo_end", "div rcx"]),
        ] {
            let mut emitter = Emitter::new(Target::parse(name).expect("supported target"));
            let mut asm = Asm::new(&mut emitter, "demo");
            let [base, value, index, rem, ..] = asm.t;
            asm.ldrb(value, base, index);
            asm.byte_swap(value, 4);
            asm.br(Cond::Hs, value, index, "end");
            asm.divmod10(value, rem);
            asm.label("end");
            let assembly = emitter.output();
            for instruction in expected {
                assert!(assembly.contains(instruction), "{name}: {instruction}\n{assembly}");
            }
        }
    }
}
