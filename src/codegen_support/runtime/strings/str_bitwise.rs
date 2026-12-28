//! Purpose:
//! Emits the byte-wise string forms of PHP's bitwise operators: `&`, `|`, `^` on two strings and
//! `~` on one.
//!
//! Called from:
//! - The typed EIR `StringBitwise` and `StringBitNot` operations.
//! - `__rt_mixed_bitwise` and `__rt_mixed_bit_not` when boxed operands turn out to be strings.
//!
//! Key details:
//! - `&` and `^` cover the shorter operand; `|` covers the longer one, whose tail is copied as is
//!   (the shorter operand counts as padded with NUL bytes).
//! - Operands are borrowed and may be the same string. The result is always an owned heap string.
//! - Whole 16-byte blocks go through a vector register; only the last 0-15 bytes go one by one.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch, sentinels::x86_64_heap_kind_word};

/// Runtime symbol, AArch64 mnemonic, x86_64 mnemonic, x86_64 vector mnemonic and "covers the longer
/// operand" for each two-string operator.
const OPERATORS: [(&str, &str, &str, &str, bool); 3] = [
    ("__rt_str_bit_and", "and", "and", "pand", false),
    ("__rt_str_bit_or", "orr", "or", "por", true),
    ("__rt_str_bit_xor", "eor", "xor", "pxor", false),
];

/// Emits the four byte-wise string operators.
///
/// Two-string operators take AArch64 `x1`/`x2` and `x3`/`x4` (pointer/length pairs), or x86_64
/// `rax`/`rdx` and `rdi`/`rsi`. `__rt_str_bit_not` takes the first pair only. All return an owned
/// string in the target's string result registers.
pub fn emit_str_bitwise(e: &mut Emitter) {
    for (symbol, scalar_arm, scalar_x86, vector_x86, longest) in OPERATORS {
        if e.target.arch == Arch::X86_64 {
            emit_binary_x86_64(e, symbol, scalar_x86, vector_x86, longest);
        } else {
            emit_binary_aarch64(e, symbol, scalar_arm, longest);
        }
    }
    if e.target.arch == Arch::X86_64 { emit_not_x86_64(e); } else { emit_not_aarch64(e); }
}

/// Emits one AArch64 two-string operator.
fn emit_binary_aarch64(e: &mut Emitter, symbol: &str, op: &str, longest: bool) {
    e.blank();
    e.comment(&format!("--- runtime: {} ---", symbol.trim_start_matches("__rt_")));
    e.label_global(symbol);
    e.instruction("sub sp, sp, #64");                                           // reserve operand, length and linkage slots
    e.instruction("stp x29, x30, [sp, #48]");                                   // preserve the caller linkage
    e.instruction("add x29, sp, #48");                                          // establish the helper frame

    // -- order the operands so the first pair is never shorter --
    e.instruction("cmp x2, x4");                                                // compare the operand lengths
    e.instruction(&format!("b.hs {symbol}_ordered"));                           // the first operand already covers the second
    e.instruction("mov x9, x1");                                                // hold the shorter operand's pointer
    e.instruction("mov x10, x2");                                               // hold the shorter operand's length
    e.instruction("mov x1, x3");                                                // the longer operand becomes the first pair
    e.instruction("mov x2, x4");                                                // carry the longer length with its pointer
    e.instruction("mov x3, x9");                                                // the shorter operand becomes the second pair
    e.instruction("mov x4, x10");                                               // carry the shorter length with its pointer
    e.label(&format!("{symbol}_ordered"));
    e.instruction("stp x1, x2, [sp]");                                          // keep the longer borrowed operand across the allocation
    e.instruction("stp x3, x4, [sp, #16]");                                     // keep the shorter borrowed operand across the allocation
    if longest {
        e.instruction("mov x0, x2");                                            // `|` covers the longer operand
    } else {
        e.instruction("mov x0, x4");                                            // `&` and `^` stop at the shorter operand
    }
    abi::emit_call_label(e, "__rt_heap_alloc");
    e.instruction("mov x9, #1");                                                // heap kind 1 = owned elephc string
    e.instruction("str x9, [x0, #-8]");                                         // stamp the result as a string payload
    e.instruction("ldp x1, x2, [sp]");                                          // reload the longer operand
    e.instruction("ldp x3, x4, [sp, #16]");                                     // reload the shorter operand
    e.instruction("mov x9, x0");                                                // start the destination cursor
    e.instruction("mov x10, x4");                                               // both operands cover the shorter length
    e.instruction("sub x11, x2, x4");                                           // the longer operand's uncovered tail

    // -- combine whole 16-byte blocks --
    e.label(&format!("{symbol}_blocks"));
    e.instruction("cmp x10, #16");                                              // is another whole block covered by both operands?
    e.instruction(&format!("b.lo {symbol}_bytes"));                             // finish the last bytes one by one
    e.instruction("ldr q0, [x1], #16");                                         // load the longer operand's block
    e.instruction("ldr q1, [x3], #16");                                         // load the shorter operand's block
    e.instruction(&format!("{op} v0.16b, v0.16b, v1.16b"));                     // apply the operator to sixteen bytes
    e.instruction("str q0, [x9], #16");                                         // store the combined block
    e.instruction("sub x10, x10, #16");                                         // count the covered bytes left
    e.instruction(&format!("b {symbol}_blocks"));                               // try the next block

    // -- combine the last covered bytes --
    e.label(&format!("{symbol}_bytes"));
    e.instruction(&format!("cbz x10, {symbol}_covered"));                       // every covered byte is combined
    e.instruction("ldrb w12, [x1], #1");                                        // load the longer operand's byte
    e.instruction("ldrb w13, [x3], #1");                                        // load the shorter operand's byte
    e.instruction(&format!("{op} w12, w12, w13"));                              // apply the operator to one byte
    e.instruction("strb w12, [x9], #1");                                        // store the combined byte
    e.instruction("sub x10, x10, #1");                                          // count the covered bytes left
    e.instruction(&format!("b {symbol}_bytes"));                                // try the next byte
    e.label(&format!("{symbol}_covered"));
    if longest {
        // -- copy the longer operand's tail, as if combined with NUL bytes --
        e.label(&format!("{symbol}_tail_blocks"));
        e.instruction("cmp x11, #16");                                          // is another whole tail block left?
        e.instruction(&format!("b.lo {symbol}_tail_bytes"));                    // finish the tail one byte at a time
        e.instruction("ldr q0, [x1], #16");                                     // load a tail block
        e.instruction("str q0, [x9], #16");                                     // copy it unchanged
        e.instruction("sub x11, x11, #16");                                     // count the tail bytes left
        e.instruction(&format!("b {symbol}_tail_blocks"));                      // try the next tail block
        e.label(&format!("{symbol}_tail_bytes"));
        e.instruction(&format!("cbz x11, {symbol}_done"));                      // the whole tail is copied
        e.instruction("ldrb w12, [x1], #1");                                    // load a tail byte
        e.instruction("strb w12, [x9], #1");                                    // copy it unchanged
        e.instruction("sub x11, x11, #1");                                      // count the tail bytes left
        e.instruction(&format!("b {symbol}_tail_bytes"));                       // try the next tail byte
        e.label(&format!("{symbol}_done"));
    }
    e.instruction("mov x1, x0");                                                // return the owned result pointer
    if longest {
        e.instruction("ldr x2, [sp, #8]");                                      // the result has the longer operand's length
    } else {
        e.instruction("ldr x2, [sp, #24]");                                     // the result has the shorter operand's length
    }
    e.instruction("ldp x29, x30, [sp, #48]");                                   // restore the caller linkage
    e.instruction("add sp, sp, #64");                                           // release the helper frame
    e.instruction("ret");                                                       // return the owned string pair
}

/// Emits one System V two-string operator with the same coverage and ownership.
fn emit_binary_x86_64(e: &mut Emitter, symbol: &str, op: &str, vector: &str, longest: bool) {
    e.blank();
    e.comment(&format!("--- runtime: {} ---", symbol.trim_start_matches("__rt_")));
    e.label_global(symbol);
    e.instruction("push rbp");                                                  // preserve and align the caller frame
    e.instruction("mov rbp, rsp");                                              // establish the helper frame
    e.instruction("sub rsp, 32");                                               // reserve both operand pairs

    // -- order the operands so the first pair is never shorter --
    e.instruction("cmp rdx, rsi");                                              // compare the operand lengths
    e.instruction(&format!("jae {symbol}_ordered"));                            // the first operand already covers the second
    e.instruction("xchg rax, rdi");                                             // swap the operand pointers
    e.instruction("xchg rdx, rsi");                                             // swap the operand lengths
    e.label(&format!("{symbol}_ordered"));
    e.instruction("mov QWORD PTR [rbp - 8], rax");                              // keep the longer borrowed pointer across the allocation
    e.instruction("mov QWORD PTR [rbp - 16], rdx");                             // keep the longer length
    e.instruction("mov QWORD PTR [rbp - 24], rdi");                             // keep the shorter borrowed pointer
    e.instruction("mov QWORD PTR [rbp - 32], rsi");                             // keep the shorter length
    if longest {
        e.instruction("mov rax, rdx");                                          // `|` covers the longer operand
    } else {
        e.instruction("mov rax, rsi");                                          // `&` and `^` stop at the shorter operand
    }
    abi::emit_call_label(e, "__rt_heap_alloc");
    e.instruction(&format!("mov r10, 0x{:x}", x86_64_heap_kind_word(1)));       // materialize the owned-string heap header
    e.instruction("mov QWORD PTR [rax - 8], r10");                              // stamp the result as a string payload
    e.instruction("mov r8, QWORD PTR [rbp - 8]");                               // reload the longer operand cursor
    e.instruction("mov r9, QWORD PTR [rbp - 24]");                              // reload the shorter operand cursor
    e.instruction("mov rcx, QWORD PTR [rbp - 32]");                             // both operands cover the shorter length
    e.instruction("mov r11, rax");                                              // start the destination cursor

    // -- combine whole 16-byte blocks --
    e.label(&format!("{symbol}_blocks"));
    e.instruction("cmp rcx, 16");                                               // is another whole block covered by both operands?
    e.instruction(&format!("jb {symbol}_bytes"));                               // finish the last bytes one by one
    e.instruction("movdqu xmm0, XMMWORD PTR [r8]");                             // load the longer operand's block
    e.instruction("movdqu xmm1, XMMWORD PTR [r9]");                             // load the shorter operand's block
    e.instruction(&format!("{vector} xmm0, xmm1"));                             // apply the operator to sixteen bytes
    e.instruction("movdqu XMMWORD PTR [r11], xmm0");                            // store the combined block
    e.instruction("add r8, 16");                                                // advance the longer operand cursor
    e.instruction("add r9, 16");                                                // advance the shorter operand cursor
    e.instruction("add r11, 16");                                               // advance the destination cursor
    e.instruction("sub rcx, 16");                                               // count the covered bytes left
    e.instruction(&format!("jmp {symbol}_blocks"));                             // try the next block

    // -- combine the last covered bytes --
    e.label(&format!("{symbol}_bytes"));
    e.instruction("test rcx, rcx");                                             // is any covered byte left?
    e.instruction(&format!("jz {symbol}_covered"));                             // every covered byte is combined
    e.instruction("mov dl, BYTE PTR [r8]");                                     // load the longer operand's byte
    e.instruction(&format!("{op} dl, BYTE PTR [r9]"));                          // apply the operator to one byte
    e.instruction("mov BYTE PTR [r11], dl");                                    // store the combined byte
    e.instruction("add r8, 1");                                                 // advance the longer operand cursor
    e.instruction("add r9, 1");                                                 // advance the shorter operand cursor
    e.instruction("add r11, 1");                                                // advance the destination cursor
    e.instruction("sub rcx, 1");                                                // count the covered bytes left
    e.instruction(&format!("jmp {symbol}_bytes"));                              // try the next byte
    e.label(&format!("{symbol}_covered"));
    if longest {
        // -- copy the longer operand's tail, as if combined with NUL bytes --
        e.instruction("mov rcx, QWORD PTR [rbp - 16]");                         // start from the longer length
        e.instruction("sub rcx, QWORD PTR [rbp - 32]");                         // keep only the uncovered tail
        e.label(&format!("{symbol}_tail_blocks"));
        e.instruction("cmp rcx, 16");                                           // is another whole tail block left?
        e.instruction(&format!("jb {symbol}_tail_bytes"));                      // finish the tail one byte at a time
        e.instruction("movdqu xmm0, XMMWORD PTR [r8]");                         // load a tail block
        e.instruction("movdqu XMMWORD PTR [r11], xmm0");                        // copy it unchanged
        e.instruction("add r8, 16");                                            // advance the tail cursor
        e.instruction("add r11, 16");                                           // advance the destination cursor
        e.instruction("sub rcx, 16");                                           // count the tail bytes left
        e.instruction(&format!("jmp {symbol}_tail_blocks"));                    // try the next tail block
        e.label(&format!("{symbol}_tail_bytes"));
        e.instruction("test rcx, rcx");                                         // is any tail byte left?
        e.instruction(&format!("jz {symbol}_done"));                            // the whole tail is copied
        e.instruction("mov dl, BYTE PTR [r8]");                                 // load a tail byte
        e.instruction("mov BYTE PTR [r11], dl");                                // copy it unchanged
        e.instruction("add r8, 1");                                             // advance the tail cursor
        e.instruction("add r11, 1");                                            // advance the destination cursor
        e.instruction("sub rcx, 1");                                            // count the tail bytes left
        e.instruction(&format!("jmp {symbol}_tail_bytes"));                     // try the next tail byte
        e.label(&format!("{symbol}_done"));
        e.instruction("mov rdx, QWORD PTR [rbp - 16]");                         // the result has the longer operand's length
    } else {
        e.instruction("mov rdx, QWORD PTR [rbp - 32]");                         // the result has the shorter operand's length
    }
    e.instruction("leave");                                                     // release the helper frame
    e.instruction("ret");                                                       // return the owned string pair
}

/// Emits the AArch64 `~` on a string.
fn emit_not_aarch64(e: &mut Emitter) {
    e.blank();
    e.comment("--- runtime: str_bit_not ---");
    e.label_global("__rt_str_bit_not");
    e.instruction("sub sp, sp, #32");                                           // reserve the operand and linkage slots
    e.instruction("stp x29, x30, [sp, #16]");                                   // preserve the caller linkage
    e.instruction("add x29, sp, #16");                                          // establish the helper frame
    e.instruction("stp x1, x2, [sp]");                                          // keep the borrowed operand across the allocation
    e.instruction("mov x0, x2");                                                // the result has the operand's length
    abi::emit_call_label(e, "__rt_heap_alloc");
    e.instruction("mov x9, #1");                                                // heap kind 1 = owned elephc string
    e.instruction("str x9, [x0, #-8]");                                         // stamp the result as a string payload
    e.instruction("ldp x1, x2, [sp]");                                          // reload the operand
    e.instruction("mov x9, x0");                                                // start the destination cursor
    e.instruction("mov x10, x2");                                               // every byte is complemented

    // -- complement whole 16-byte blocks --
    e.label("__rt_str_bit_not_blocks");
    e.instruction("cmp x10, #16");                                              // is another whole block left?
    e.instruction("b.lo __rt_str_bit_not_bytes");                               // finish the last bytes one by one
    e.instruction("ldr q0, [x1], #16");                                         // load a block
    e.instruction("mvn v0.16b, v0.16b");                                        // complement sixteen bytes
    e.instruction("str q0, [x9], #16");                                         // store the complemented block
    e.instruction("sub x10, x10, #16");                                         // count the bytes left
    e.instruction("b __rt_str_bit_not_blocks");                                 // try the next block

    // -- complement the last bytes --
    e.label("__rt_str_bit_not_bytes");
    e.instruction("cbz x10, __rt_str_bit_not_done");                            // every byte is complemented
    e.instruction("ldrb w12, [x1], #1");                                        // load a byte
    e.instruction("mvn w12, w12");                                              // complement it
    e.instruction("strb w12, [x9], #1");                                        // store the complemented byte
    e.instruction("sub x10, x10, #1");                                          // count the bytes left
    e.instruction("b __rt_str_bit_not_bytes");                                  // try the next byte
    e.label("__rt_str_bit_not_done");
    e.instruction("mov x1, x0");                                                // return the owned result pointer with its unchanged length
    e.instruction("ldp x29, x30, [sp, #16]");                                   // restore the caller linkage
    e.instruction("add sp, sp, #32");                                           // release the helper frame
    e.instruction("ret");                                                       // return the owned string pair
}

/// Emits the System V `~` on a string.
fn emit_not_x86_64(e: &mut Emitter) {
    e.blank();
    e.comment("--- runtime: str_bit_not ---");
    e.label_global("__rt_str_bit_not");
    e.instruction("push rbp");                                                  // preserve and align the caller frame
    e.instruction("mov rbp, rsp");                                              // establish the helper frame
    e.instruction("sub rsp, 16");                                               // reserve the operand pair
    e.instruction("mov QWORD PTR [rbp - 8], rax");                              // keep the borrowed pointer across the allocation
    e.instruction("mov QWORD PTR [rbp - 16], rdx");                             // keep the operand length
    e.instruction("mov rax, rdx");                                              // the result has the operand's length
    abi::emit_call_label(e, "__rt_heap_alloc");
    e.instruction(&format!("mov r10, 0x{:x}", x86_64_heap_kind_word(1)));       // materialize the owned-string heap header
    e.instruction("mov QWORD PTR [rax - 8], r10");                              // stamp the result as a string payload
    e.instruction("mov r8, QWORD PTR [rbp - 8]");                               // reload the operand cursor
    e.instruction("mov rcx, QWORD PTR [rbp - 16]");                             // every byte is complemented
    e.instruction("mov r11, rax");                                              // start the destination cursor
    e.instruction("pcmpeqd xmm1, xmm1");                                        // sixteen 0xff bytes complement a block by exclusive or

    // -- complement whole 16-byte blocks --
    e.label("__rt_str_bit_not_blocks");
    e.instruction("cmp rcx, 16");                                               // is another whole block left?
    e.instruction("jb __rt_str_bit_not_bytes");                                 // finish the last bytes one by one
    e.instruction("movdqu xmm0, XMMWORD PTR [r8]");                             // load a block
    e.instruction("pxor xmm0, xmm1");                                           // complement sixteen bytes
    e.instruction("movdqu XMMWORD PTR [r11], xmm0");                            // store the complemented block
    e.instruction("add r8, 16");                                                // advance the operand cursor
    e.instruction("add r11, 16");                                               // advance the destination cursor
    e.instruction("sub rcx, 16");                                               // count the bytes left
    e.instruction("jmp __rt_str_bit_not_blocks");                               // try the next block

    // -- complement the last bytes --
    e.label("__rt_str_bit_not_bytes");
    e.instruction("test rcx, rcx");                                             // is any byte left?
    e.instruction("jz __rt_str_bit_not_done");                                  // every byte is complemented
    e.instruction("mov dl, BYTE PTR [r8]");                                     // load a byte
    e.instruction("not dl");                                                    // complement it
    e.instruction("mov BYTE PTR [r11], dl");                                    // store the complemented byte
    e.instruction("add r8, 1");                                                 // advance the operand cursor
    e.instruction("add r11, 1");                                                // advance the destination cursor
    e.instruction("sub rcx, 1");                                                // count the bytes left
    e.instruction("jmp __rt_str_bit_not_bytes");                                // try the next byte
    e.label("__rt_str_bit_not_done");
    e.instruction("mov rdx, QWORD PTR [rbp - 16]");                             // the length is unchanged
    e.instruction("leave");                                                     // release the helper frame
    e.instruction("ret");                                                       // return the owned string pair
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Every target emits the four operators, each allocating its own owned result, and only `|`
    /// copies the longer operand's tail.
    #[test]
    fn string_bitwise_operators_allocate_owned_results_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_str_bitwise(&mut emitter);
            let asm = emitter.output();
            for symbol in ["__rt_str_bit_and", "__rt_str_bit_or", "__rt_str_bit_xor", "__rt_str_bit_not"] {
                assert!(asm.contains(&format!("{symbol}:\n")), "{name}: {symbol} is missing");
                let tail = asm.contains(&format!("{symbol}_tail_blocks:\n"));
                assert_eq!(tail, symbol == "__rt_str_bit_or", "{name}: {symbol}");
            }
            assert_eq!(asm.matches("__rt_heap_alloc").count(), 4, "{name}: one allocation per operator");
        }
    }
}
