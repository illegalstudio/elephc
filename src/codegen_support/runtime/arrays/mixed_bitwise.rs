//! Purpose:
//! Applies `&`, `|` and `^` to two boxed values: byte by byte when both hold strings, on integers
//! otherwise.
//!
//! Called from:
//! - The typed EIR `MixedBitwise` operation.
//! - Magician's `__elephc_eval_value_bitwise` for the same three operators.
//!
//! Key details:
//! - Both cells are borrowed; the result is a fresh Mixed owner.
//! - Any pair but string/string keeps the integer casts these operators always used, the left one
//!   first, so its diagnostics keep PHP's order.
//! - Two plain integers skip the frame and the casts: untyped hashing loops run through here.
//! - The operator is a run-time argument (0 = `&`, 1 = `|`, 2 = `^`), the numbering eval passes.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Emits `__rt_mixed_bitwise`.
///
/// Input: AArch64 `x0`/`x1` cells and `x2` operator; x86_64 `rdi`/`rsi` cells and `rdx` operator,
/// both the C argument order. Output: a fresh Mixed cell in the integer result register.
pub(crate) fn emit_mixed_bitwise(e: &mut Emitter) {
    if e.target.arch == Arch::X86_64 { emit_x86_64(e); } else { emit_aarch64(e); }
}

/// Emits the AArch64 string/integer dispatch.
fn emit_aarch64(e: &mut Emitter) {
    e.blank();
    e.comment("--- runtime: mixed_bitwise ---");
    e.label_global("__rt_mixed_bitwise");
    // -- two plain integers need neither a frame nor a conversion --
    e.instruction("cbz x0, __rt_mixed_bitwise_any");                            // an absent left cell takes the general path
    e.instruction("cbz x1, __rt_mixed_bitwise_any");                            // an absent right cell takes the general path
    e.instruction("ldr x9, [x0]");                                              // read the left runtime tag
    e.instruction("ldr x10, [x1]");                                             // read the right runtime tag
    e.instruction("orr x9, x9, x10");                                           // both tags are 0 only for two integers
    e.instruction("cbnz x9, __rt_mixed_bitwise_any");                           // any other pair takes the general path
    e.instruction("ldr x9, [x0, #8]");                                          // load the left integer
    e.instruction("ldr x10, [x1, #8]");                                         // load the right integer
    e.instruction("and x11, x9, x10");                                          // compute the integer AND
    e.instruction("orr x12, x9, x10");                                          // compute the integer OR
    e.instruction("eor x13, x9, x10");                                          // compute the integer XOR
    e.instruction("cmp x2, #1");                                                // order the operator around bitwise OR
    e.instruction("csel x12, x11, x12, lo");                                    // operator 0 is AND
    e.instruction("csel x1, x13, x12, hi");                                     // operator 2 is XOR
    e.instruction("mov x0, #0");                                                // runtime tag 0 = integer
    e.instruction("mov x2, #0");                                                // integer payloads have no high word
    e.instruction("b __rt_mixed_from_value");                                   // box the integer and return to the caller

    e.label("__rt_mixed_bitwise_any");
    e.instruction("sub sp, sp, #64");                                           // reserve both cells, the operator and the unboxed left operand
    e.instruction("stp x29, x30, [sp, #48]");                                   // preserve the caller linkage
    e.instruction("add x29, sp, #48");                                          // establish the helper frame
    e.instruction("stp x0, x1, [sp]");                                          // keep both borrowed cells
    e.instruction("str x2, [sp, #16]");                                         // keep the operator

    // -- two strings combine byte by byte --
    abi::emit_call_label(e, "__rt_mixed_unbox");
    e.instruction("cmp x0, #1");                                                // does the left cell hold a string?
    e.instruction("b.ne __rt_mixed_bitwise_int");                               // any other left operand means integers
    e.instruction("stp x1, x2, [sp, #24]");                                     // keep the left string pair
    e.instruction("ldr x0, [sp, #8]");                                          // reload the right cell
    abi::emit_call_label(e, "__rt_mixed_unbox");
    e.instruction("cmp x0, #1");                                                // does the right cell hold a string too?
    e.instruction("b.ne __rt_mixed_bitwise_int");                               // one string alone is converted to an integer
    e.instruction("mov x3, x1");                                                // pass the right string pointer
    e.instruction("mov x4, x2");                                                // pass the right string length
    e.instruction("ldp x1, x2, [sp, #24]");                                     // pass the left string pair
    e.instruction("ldr x9, [sp, #16]");                                         // reload the operator
    e.instruction("cmp x9, #1");                                                // order the operator around bitwise OR
    e.instruction("b.lo __rt_mixed_bitwise_str_and");                           // operator 0 is AND
    e.instruction("b.eq __rt_mixed_bitwise_str_or");                            // operator 1 is OR
    abi::emit_call_label(e, "__rt_str_bit_xor");
    e.instruction("b __rt_mixed_bitwise_str_box");                              // box the owned result
    e.label("__rt_mixed_bitwise_str_and");
    abi::emit_call_label(e, "__rt_str_bit_and");
    e.instruction("b __rt_mixed_bitwise_str_box");                              // box the owned result
    e.label("__rt_mixed_bitwise_str_or");
    abi::emit_call_label(e, "__rt_str_bit_or");
    e.label("__rt_mixed_bitwise_str_box");
    abi::emit_call_label(e, "__rt_mixed_from_owned_string");
    e.instruction("b __rt_mixed_bitwise_done");                                 // return the boxed string

    // -- every other pair combines as integers --
    e.label("__rt_mixed_bitwise_int");
    e.instruction("ldr x0, [sp]");                                              // convert the left operand first
    abi::emit_call_label(e, "__rt_mixed_cast_int");
    e.instruction("str x0, [sp, #24]");                                         // keep the left integer across the right conversion
    e.instruction("ldr x0, [sp, #8]");                                          // convert the right operand
    abi::emit_call_label(e, "__rt_mixed_cast_int");
    e.instruction("ldr x1, [sp, #24]");                                         // reload the left integer
    e.instruction("ldr x9, [sp, #16]");                                         // reload the operator
    e.instruction("cmp x9, #1");                                                // order the operator around bitwise OR
    e.instruction("b.lo __rt_mixed_bitwise_int_and");                           // operator 0 is AND
    e.instruction("b.eq __rt_mixed_bitwise_int_or");                            // operator 1 is OR
    e.instruction("eor x1, x1, x0");                                            // compute the integer XOR
    e.instruction("b __rt_mixed_bitwise_int_box");                              // box the integer
    e.label("__rt_mixed_bitwise_int_and");
    e.instruction("and x1, x1, x0");                                            // compute the integer AND
    e.instruction("b __rt_mixed_bitwise_int_box");                              // box the integer
    e.label("__rt_mixed_bitwise_int_or");
    e.instruction("orr x1, x1, x0");                                            // compute the integer OR
    e.label("__rt_mixed_bitwise_int_box");
    e.instruction("mov x0, #0");                                                // runtime tag 0 = integer
    e.instruction("mov x2, #0");                                                // integer payloads have no high word
    abi::emit_call_label(e, "__rt_mixed_from_value");
    e.label("__rt_mixed_bitwise_done");
    e.instruction("ldp x29, x30, [sp, #48]");                                   // restore the caller linkage
    e.instruction("add sp, sp, #64");                                           // release the helper frame
    e.instruction("ret");                                                       // return the fresh Mixed owner
}

/// Emits the System V dispatch with the same order and ownership.
fn emit_x86_64(e: &mut Emitter) {
    e.blank();
    e.comment("--- runtime: mixed_bitwise ---");
    e.label_global("__rt_mixed_bitwise");
    // -- two plain integers need neither a frame nor a conversion --
    e.instruction("test rdi, rdi");                                             // an absent left cell takes the general path
    e.instruction("jz __rt_mixed_bitwise_any");                                 // leave the integer path
    e.instruction("test rsi, rsi");                                             // an absent right cell takes the general path
    e.instruction("jz __rt_mixed_bitwise_any");                                 // leave the integer path
    e.instruction("mov r8, QWORD PTR [rdi]");                                   // read the left runtime tag
    e.instruction("or r8, QWORD PTR [rsi]");                                    // both tags are 0 only for two integers
    e.instruction("jnz __rt_mixed_bitwise_any");                                // any other pair takes the general path
    e.instruction("mov r8, QWORD PTR [rdi + 8]");                               // load the left integer
    e.instruction("mov r9, QWORD PTR [rsi + 8]");                               // load the right integer
    e.instruction("mov r10, r8");                                               // copy the left integer for AND
    e.instruction("and r10, r9");                                               // compute the integer AND
    e.instruction("mov rdi, r8");                                               // copy the left integer for OR
    e.instruction("or rdi, r9");                                                // compute the integer OR
    e.instruction("xor r8, r9");                                                // compute the integer XOR
    e.instruction("cmp rdx, 1");                                                // order the operator around bitwise OR
    e.instruction("cmovb rdi, r10");                                            // operator 0 is AND
    e.instruction("cmova rdi, r8");                                             // operator 2 is XOR
    e.instruction("xor esi, esi");                                              // integer payloads have no high word
    e.instruction("xor eax, eax");                                              // runtime tag 0 = integer
    e.instruction("jmp __rt_mixed_from_value");                                 // box the integer and return to the caller

    e.label("__rt_mixed_bitwise_any");
    e.instruction("push rbp");                                                  // preserve and align the caller frame
    e.instruction("mov rbp, rsp");                                              // establish the helper frame
    e.instruction("sub rsp, 48");                                               // reserve both cells, the operator and the unboxed left operand
    e.instruction("mov QWORD PTR [rbp - 8], rdi");                              // keep the borrowed left cell
    e.instruction("mov QWORD PTR [rbp - 16], rsi");                             // keep the borrowed right cell
    e.instruction("mov QWORD PTR [rbp - 24], rdx");                             // keep the operator

    // -- two strings combine byte by byte --
    e.instruction("mov rax, rdi");                                              // inspect the left cell
    abi::emit_call_label(e, "__rt_mixed_unbox");
    e.instruction("cmp rax, 1");                                                // does the left cell hold a string?
    e.instruction("jne __rt_mixed_bitwise_int");                                // any other left operand means integers
    e.instruction("mov QWORD PTR [rbp - 32], rdi");                             // keep the left string pointer
    e.instruction("mov QWORD PTR [rbp - 40], rdx");                             // keep the left string length
    e.instruction("mov rax, QWORD PTR [rbp - 16]");                             // inspect the right cell
    abi::emit_call_label(e, "__rt_mixed_unbox");
    e.instruction("cmp rax, 1");                                                // does the right cell hold a string too?
    e.instruction("jne __rt_mixed_bitwise_int");                                // one string alone is converted to an integer
    e.instruction("mov rsi, rdx");                                              // pass the right string length beside its pointer in rdi
    e.instruction("mov rax, QWORD PTR [rbp - 32]");                             // pass the left string pointer
    e.instruction("mov rdx, QWORD PTR [rbp - 40]");                             // pass the left string length
    e.instruction("cmp QWORD PTR [rbp - 24], 1");                               // order the operator around bitwise OR
    e.instruction("jb __rt_mixed_bitwise_str_and");                             // operator 0 is AND
    e.instruction("je __rt_mixed_bitwise_str_or");                              // operator 1 is OR
    abi::emit_call_label(e, "__rt_str_bit_xor");
    e.instruction("jmp __rt_mixed_bitwise_str_box");                            // box the owned result
    e.label("__rt_mixed_bitwise_str_and");
    abi::emit_call_label(e, "__rt_str_bit_and");
    e.instruction("jmp __rt_mixed_bitwise_str_box");                            // box the owned result
    e.label("__rt_mixed_bitwise_str_or");
    abi::emit_call_label(e, "__rt_str_bit_or");
    e.label("__rt_mixed_bitwise_str_box");
    abi::emit_call_label(e, "__rt_mixed_from_owned_string");
    e.instruction("jmp __rt_mixed_bitwise_done");                               // return the boxed string

    // -- every other pair combines as integers --
    e.label("__rt_mixed_bitwise_int");
    e.instruction("mov rax, QWORD PTR [rbp - 8]");                              // convert the left operand first
    abi::emit_call_label(e, "__rt_mixed_cast_int");
    e.instruction("mov QWORD PTR [rbp - 32], rax");                             // keep the left integer across the right conversion
    e.instruction("mov rax, QWORD PTR [rbp - 16]");                             // convert the right operand
    abi::emit_call_label(e, "__rt_mixed_cast_int");
    e.instruction("mov rdi, QWORD PTR [rbp - 32]");                             // reload the left integer
    e.instruction("cmp QWORD PTR [rbp - 24], 1");                               // order the operator around bitwise OR
    e.instruction("jb __rt_mixed_bitwise_int_and");                             // operator 0 is AND
    e.instruction("je __rt_mixed_bitwise_int_or");                              // operator 1 is OR
    e.instruction("xor rdi, rax");                                              // compute the integer XOR
    e.instruction("jmp __rt_mixed_bitwise_int_box");                            // box the integer
    e.label("__rt_mixed_bitwise_int_and");
    e.instruction("and rdi, rax");                                              // compute the integer AND
    e.instruction("jmp __rt_mixed_bitwise_int_box");                            // box the integer
    e.label("__rt_mixed_bitwise_int_or");
    e.instruction("or rdi, rax");                                               // compute the integer OR
    e.label("__rt_mixed_bitwise_int_box");
    e.instruction("xor eax, eax");                                              // runtime tag 0 = integer
    e.instruction("xor esi, esi");                                              // integer payloads have no high word
    abi::emit_call_label(e, "__rt_mixed_from_value");
    e.label("__rt_mixed_bitwise_done");
    e.instruction("leave");                                                     // release the helper frame
    e.instruction("ret");                                                       // return the fresh Mixed owner
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Every target checks both tags before the string operators and keeps the integer casts.
    #[test]
    fn mixed_bitwise_dispatches_on_both_tags_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_mixed_bitwise(&mut emitter);
            let asm = emitter.output();
            assert!(asm.contains("__rt_mixed_bitwise_any:"), "{name}: {asm}");
            assert_eq!(asm.matches("__rt_mixed_unbox").count(), 2, "{name}: {asm}");
            assert_eq!(asm.matches("__rt_mixed_cast_int").count(), 2, "{name}: {asm}");
            for symbol in ["__rt_str_bit_and", "__rt_str_bit_or", "__rt_str_bit_xor"] {
                assert_eq!(asm.matches(symbol).count(), 1, "{name}: {symbol}");
            }
        }
    }
}
