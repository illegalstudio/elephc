//! Purpose:
//! Emits the `__rt_str_shuffle` runtime helper for the PHP `str_shuffle` builtin.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::strings`.
//!
//! Key details:
//! - The source arrives in `x1`/`x2` (AArch64) or `rax`/`rdx` (x86_64) and the shuffled copy
//!   leaves in the same pair, reserved through `__rt_concat_reserve`.
//! - The shuffle is php-src's `php_string_shuffle()`: a Fisher-Yates walk from the last byte
//!   down to index 1, drawing `j` in `[0, i]` from the global Mt19937 state, so a program
//!   that seeds with `mt_srand()` gets PHP's permutation.
//! - Draws go through `__rt_mt_uniform`, the trampoline over the late-bound random bridge
//!   entry. The backend lowering publishes that entry before calling this helper, exactly as
//!   `shuffle()` does, so a program without `str_shuffle()` names no bridge symbol.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// Emits `__rt_str_shuffle` for the active target.
pub fn emit_str_shuffle(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_str_shuffle_linux_x86_64(emitter);
        return;
    }
    emit_str_shuffle_aarch64(emitter);
}

/// Emits the AArch64 `__rt_str_shuffle` helper.
///
/// Frame: `[sp]`/`[sp, #8]` = source pointer and length, `[sp, #16]` = result pointer,
/// `[sp, #24]` = descending cursor `i`.
fn emit_str_shuffle_aarch64(e: &mut Emitter) {
    e.blank();
    e.comment("--- runtime: str_shuffle ---");
    e.label_global("__rt_str_shuffle");

    // -- copy the source into a fresh reservation --
    e.instruction("sub sp, sp, #48");                                           // allocate the helper frame
    e.instruction("stp x29, x30, [sp, #32]");                                   // save the frame pointer and return address
    e.instruction("add x29, sp, #32");                                          // establish the helper frame pointer
    e.instruction("stp x1, x2, [sp]");                                          // save the source across the reservation
    e.instruction("mov x0, x2");                                                // the result has the source length
    e.instruction("bl __rt_concat_reserve");                                    // reserve scratch or heap storage for the result
    e.instruction("str x0, [sp, #16]");                                         // save the result pointer across the draws
    e.instruction("ldp x1, x2, [sp]");                                          // reload the source
    e.instruction("mov x9, #0");                                                // copy index
    e.label("__rt_str_shuffle_copy");
    e.instruction("cmp x9, x2");                                                // was every byte copied?
    e.instruction("b.hs __rt_str_shuffle_copied");                              // start shuffling
    e.instruction("ldrb w10, [x1, x9]");                                        // load the source byte
    e.instruction("strb w10, [x0, x9]");                                        // store it in the result
    e.instruction("add x9, x9, #1");                                            // advance the copy index
    e.instruction("b __rt_str_shuffle_copy");                                   // copy the next byte
    e.label("__rt_str_shuffle_copied");
    e.instruction("cmp x2, #2");                                                // fewer than two bytes cannot be reordered
    e.instruction("b.lo __rt_str_shuffle_done");                                // and draw nothing, as in php-src
    e.instruction("sub x9, x2, #1");                                            // start at the last byte
    e.instruction("str x9, [sp, #24]");                                         // save the descending cursor

    // -- Fisher-Yates from the last byte down to index 1 --
    e.label("__rt_str_shuffle_loop");
    e.instruction("ldr x9, [sp, #24]");                                         // reload the cursor i
    e.instruction("cbz x9, __rt_str_shuffle_done");                             // index 0 has no predecessor to swap with
    e.instruction("add x0, x9, #1");                                            // exclusive bound i + 1
    e.instruction("bl __rt_mt_uniform");                                        // draw j in [0, i] from the global Mt19937 state
    e.instruction("ldr x9, [sp, #24]");                                         // reload the cursor after the bridge call
    e.instruction("ldr x10, [sp, #16]");                                        // reload the result pointer
    e.instruction("ldrb w11, [x10, x9]");                                       // load byte i
    e.instruction("ldrb w12, [x10, x0]");                                       // load byte j
    e.instruction("strb w12, [x10, x9]");                                       // byte j moves to i
    e.instruction("strb w11, [x10, x0]");                                       // byte i moves to j
    e.instruction("sub x9, x9, #1");                                            // step the cursor down
    e.instruction("str x9, [sp, #24]");                                         // save it for the next draw
    e.instruction("b __rt_str_shuffle_loop");                                   // continue the walk

    e.label("__rt_str_shuffle_done");
    e.instruction("ldr x1, [sp, #16]");                                         // result pointer
    e.instruction("ldr x2, [sp, #8]");                                          // result length
    e.instruction("bl __rt_concat_publish");                                    // advance the scratch offset for a scratch-backed result
    e.instruction("ldp x29, x30, [sp, #32]");                                   // restore the frame pointer and return address
    e.instruction("add sp, sp, #48");                                           // release the helper frame
    e.instruction("ret");                                                       // return the shuffled string
}

/// Emits the x86_64 SysV `__rt_str_shuffle` helper.
///
/// Frame: `[rbp - 8]`/`[rbp - 16]` = source pointer and length, `[rbp - 24]` = result
/// pointer, `[rbp - 32]` = descending cursor `i`.
fn emit_str_shuffle_linux_x86_64(e: &mut Emitter) {
    e.blank();
    e.comment("--- runtime: str_shuffle ---");
    e.label_global("__rt_str_shuffle");

    // -- copy the source into a fresh reservation --
    e.instruction("push rbp");                                                  // preserve the caller frame pointer
    e.instruction("mov rbp, rsp");                                              // establish the helper frame
    e.instruction("sub rsp, 32");                                               // reserve aligned spill slots
    e.instruction("mov QWORD PTR [rbp - 8], rax");                              // save the source pointer across the reservation
    e.instruction("mov QWORD PTR [rbp - 16], rdx");                             // save the source length across the reservation
    e.instruction("mov rax, rdx");                                              // the result has the source length
    e.instruction("call __rt_concat_reserve");                                  // reserve scratch or heap storage for the result
    e.instruction("mov QWORD PTR [rbp - 24], rax");                             // save the result pointer across the draws
    e.instruction("mov rsi, QWORD PTR [rbp - 8]");                              // reload the source pointer
    e.instruction("mov rcx, QWORD PTR [rbp - 16]");                             // reload the source length
    e.instruction("xor r8d, r8d");                                              // copy index
    e.label("__rt_str_shuffle_copy_linux_x86_64");
    e.instruction("cmp r8, rcx");                                               // was every byte copied?
    e.instruction("jae __rt_str_shuffle_copied_linux_x86_64");                  // start shuffling
    e.instruction("movzx edx, BYTE PTR [rsi + r8]");                            // load the source byte
    e.instruction("mov BYTE PTR [rax + r8], dl");                               // store it in the result
    e.instruction("add r8, 1");                                                 // advance the copy index
    e.instruction("jmp __rt_str_shuffle_copy_linux_x86_64");                    // copy the next byte
    e.label("__rt_str_shuffle_copied_linux_x86_64");
    e.instruction("cmp rcx, 2");                                                // fewer than two bytes cannot be reordered
    e.instruction("jb __rt_str_shuffle_done_linux_x86_64");                     // and draw nothing, as in php-src
    e.instruction("sub rcx, 1");                                                // start at the last byte
    e.instruction("mov QWORD PTR [rbp - 32], rcx");                             // save the descending cursor

    // -- Fisher-Yates from the last byte down to index 1 --
    e.label("__rt_str_shuffle_loop_linux_x86_64");
    e.instruction("mov r10, QWORD PTR [rbp - 32]");                             // reload the cursor i
    e.instruction("test r10, r10");                                             // index 0 has no predecessor to swap with
    e.instruction("jz __rt_str_shuffle_done_linux_x86_64");                     // the walk is complete
    e.instruction("lea rdi, [r10 + 1]");                                        // exclusive bound i + 1
    e.instruction("call __rt_mt_uniform");                                      // draw j in [0, i] from the global Mt19937 state
    e.instruction("mov r10, QWORD PTR [rbp - 32]");                             // reload the cursor after the bridge call
    e.instruction("mov r9, QWORD PTR [rbp - 24]");                              // reload the result pointer
    e.instruction("movzx ecx, BYTE PTR [r9 + r10]");                            // load byte i
    e.instruction("movzx edx, BYTE PTR [r9 + rax]");                            // load byte j
    e.instruction("mov BYTE PTR [r9 + r10], dl");                               // byte j moves to i
    e.instruction("mov BYTE PTR [r9 + rax], cl");                               // byte i moves to j
    e.instruction("sub r10, 1");                                                // step the cursor down
    e.instruction("mov QWORD PTR [rbp - 32], r10");                             // save it for the next draw
    e.instruction("jmp __rt_str_shuffle_loop_linux_x86_64");                    // continue the walk

    e.label("__rt_str_shuffle_done_linux_x86_64");
    e.instruction("mov rax, QWORD PTR [rbp - 24]");                             // result pointer
    e.instruction("mov rdx, QWORD PTR [rbp - 16]");                             // result length
    e.instruction("call __rt_concat_publish");                                  // advance the scratch offset for a scratch-backed result
    e.instruction("add rsp, 32");                                               // release the spill slots
    e.instruction("pop rbp");                                                   // restore the caller frame pointer
    e.instruction("ret");                                                       // return the shuffled string
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Verifies both targets draw through the late-bound trampoline, never the bridge symbol.
    #[test]
    fn str_shuffle_draws_through_the_uniform_trampoline_on_all_targets() {
        for name in ["macos-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_str_shuffle(&mut emitter);
            let assembly = emitter.output();
            assert!(assembly.contains("__rt_mt_uniform"), "{name}: {assembly}");
            assert!(!assembly.contains("elephc_random"), "{name}: {assembly}");
        }
    }
}
