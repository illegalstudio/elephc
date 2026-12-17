//! Purpose:
//! Operations the ini parser needs beyond `crate::codegen_support::runtime::portable::Asm`:
//! bit tests, bitwise arithmetic, the floating-point result register, and the context loads
//! and stores every routine of the parser repeats.
//!
//! Called from:
//! - The emitters of `crate::codegen_support::runtime::system::ini_parse`.
//!
//! Key details:
//! - Each operation emits the equivalent instructions for the active target, like the
//!   portable assembler it extends.
//! - Every routine of the parser keeps the context pointer in frame slot `CTX`; `ctx_load` and
//!   `ctx_store` reach a context word through one temporary.

use crate::codegen_support::runtime::portable::Asm;

/// The frame slot every ini parser routine keeps its context pointer in.
pub(super) const CTX: usize = 8;

/// Returns whether the assembler targets x86_64.
pub(super) fn x86(a: &Asm<'_>) -> bool {
    a.e.target.arch == crate::codegen_support::platform::Arch::X86_64
}

/// Branches to `label` when no bit of `mask` is set in `reg`.
pub(super) fn branch_bits_clear(a: &mut Asm<'_>, reg: &str, mask: u16, label: &str) {
    if x86(a) {
        a.e.instruction(&format!("test {reg}, {mask}"));                        // test the class bits
        a.e.instruction(&format!("je {label}"));                                // none of them is set
    } else {
        a.e.instruction(&format!("tst {reg}, #{mask}"));                        // test the class bits
        a.e.instruction(&format!("b.eq {label}"));                              // none of them is set
    }
}

/// Branches to `label` when a bit of `mask` is set in `reg`.
pub(super) fn branch_bits_set(a: &mut Asm<'_>, reg: &str, mask: u16, label: &str) {
    if x86(a) {
        a.e.instruction(&format!("test {reg}, {mask}"));                        // test the class bits
        a.e.instruction(&format!("jne {label}"));                               // one of them is set
    } else {
        a.e.instruction(&format!("tst {reg}, #{mask}"));                        // test the class bits
        a.e.instruction(&format!("b.ne {label}"));                              // one of them is set
    }
}

/// `dst |= src`.
pub(super) fn or(a: &mut Asm<'_>, dst: &str, src: &str) {
    if x86(a) {
        a.e.instruction(&format!("or {dst}, {src}"));                           // combine the bits
    } else {
        a.e.instruction(&format!("orr {dst}, {dst}, {src}"));                   // combine the bits
    }
}

/// `dst &= src`.
pub(super) fn and(a: &mut Asm<'_>, dst: &str, src: &str) {
    if x86(a) {
        a.e.instruction(&format!("and {dst}, {src}"));                          // keep the common bits
    } else {
        a.e.instruction(&format!("and {dst}, {dst}, {src}"));                   // keep the common bits
    }
}

/// `dst ^= src`.
pub(super) fn xor(a: &mut Asm<'_>, dst: &str, src: &str) {
    if x86(a) {
        a.e.instruction(&format!("xor {dst}, {src}"));                          // flip the differing bits
    } else {
        a.e.instruction(&format!("eor {dst}, {dst}, {src}"));                   // flip the differing bits
    }
}

/// `dst = !dst`, bitwise.
pub(super) fn not(a: &mut Asm<'_>, dst: &str) {
    if x86(a) {
        a.e.instruction(&format!("not {dst}"));                                 // complement every bit
    } else {
        a.e.instruction(&format!("mvn {dst}, {dst}"));                          // complement every bit
    }
}

/// `dst = (dst == 0) ? 1 : 0`.
pub(super) fn logical_not(a: &mut Asm<'_>, dst: &str) {
    if x86(a) {
        a.e.instruction(&format!("cmp {dst}, 1"));                              // the carry is set only for zero
        a.e.instruction(&format!("mov {dst}, 0"));                              // clear without touching the flags
        a.e.instruction(&format!("adc {dst}, 0"));                              // one when the operand was zero
    } else {
        a.e.instruction(&format!("cmp {dst}, #0"));                             // is the operand zero?
        a.e.instruction(&format!("cset {dst}, eq"));                            // one when it is
    }
}

/// Multiplies `dst` by ten and adds `digit`, both unsigned 64-bit; the carry is lost.
pub(super) fn mul10_add(a: &mut Asm<'_>, dst: &str, digit: &str) {
    if x86(a) {
        a.e.instruction(&format!("imul {dst}, {dst}, 10"));                     // shift the accumulator one decimal place
        a.e.instruction(&format!("add {dst}, {digit}"));                        // and append the digit
    } else {
        a.e.instruction("mov x16, #10");                                        // the decimal base
        a.e.instruction(&format!("madd {dst}, {dst}, x16, {digit}"));           // accumulator * 10 + digit
    }
}

/// Copies the double in the floating-point result register into `dst` as raw bits.
pub(super) fn float_result_bits(a: &mut Asm<'_>, dst: &str) {
    if x86(a) {
        a.e.instruction(&format!("movq {dst}, xmm0"));                          // the double's bits
    } else {
        a.e.instruction(&format!("fmov {dst}, d0"));                            // the double's bits
    }
}

/// Loads the context word at `offset` into `dst`.
pub(super) fn ctx_load(a: &mut Asm<'_>, dst: &str, offset: usize) {
    a.load(dst, CTX);
    a.load_word(dst, dst, offset);
}

/// Stores `src` into the context word at `offset`; `scratch` holds the context pointer.
pub(super) fn ctx_store(a: &mut Asm<'_>, src: &str, offset: usize, scratch: &str) {
    a.load(scratch, CTX);
    a.store_word(src, scratch, offset);
}

/// Stores the constant `value` into the context word at `offset`.
pub(super) fn ctx_store_const(a: &mut Asm<'_>, value: i64, offset: usize, [reg, scratch]: [&str; 2]) {
    a.li(reg, value);
    ctx_store(a, reg, offset, scratch);
}
