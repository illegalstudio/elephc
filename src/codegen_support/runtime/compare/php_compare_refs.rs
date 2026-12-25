//! Purpose:
//! Emits `__rt_php_compare_refs`, PHP ordering for an operand that lives in storage a
//! `__toString()` can rewrite: a global variable or a reference cell.
//!
//! Called from:
//! - The boxed ordering lowering, instead of `__rt_php_compare`, when an operand has storage.
//!
//! Key details:
//! - Inputs are the two triples of `__rt_php_compare`, then each operand's storage address or
//!   zero: AArch64 `x6`/`x7`, x86_64 `r10`/`r11`. The storage holds a boxed Mixed pointer.
//! - As in PHP, a string operand is read again after the object beside it ran `__toString()`.
//!   Every other pair goes straight to `__rt_php_compare`.
//! - The converted string is owned here and guarded while the second comparison runs, which
//!   may convert another object and throw.

use crate::codegen_support::runtime::exceptions::guards;
use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Emits `__rt_php_compare_refs` for the active target.
pub(super) fn emit_php_compare_refs(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: php_compare_refs ---");
    emitter.label_global("__rt_php_compare_refs");
    match emitter.target.arch {
        Arch::AArch64 => emit_aarch64(emitter),
        Arch::X86_64 => emit_x86_64(emitter),
    }
}

/// Emits the AArch64 body. Frame (128 bytes): the left triple at `[sp,#0]`, the right one at
/// `[sp,#24]`, the two storage addresses at `[sp,#48]`, a guard record at `[sp,#64]`, the
/// saved result at `[sp,#96]` and `x29`/`x30` at `[sp,#112]`.
fn emit_aarch64(emitter: &mut Emitter) {
    // -- only an object beside a stored string needs a second read --
    emitter.instruction("cmp x0, #6");                                          // is the left operand an object?
    emitter.instruction("b.ne __rt_pcr_right_object");                          // otherwise try the right one
    emitter.instruction("cmp x3, #1");                                          // is the right operand a string
    emitter.instruction("ccmp x7, #0, #4, eq");                                 // that lives in rewritable storage?
    emitter.instruction("b.ne __rt_pcr_convert");                               // convert first, then read it again
    emitter.instruction("b __rt_php_compare");                                  // every other pair compares its snapshot
    emitter.label("__rt_pcr_right_object");
    emitter.instruction("cmp x3, #6");                                          // is the right operand an object?
    emitter.instruction("b.ne __rt_php_compare");                               // no conversion can run
    emitter.instruction("cmp x0, #1");                                          // is the left operand a string
    emitter.instruction("ccmp x6, #0, #4, eq");                                 // that lives in rewritable storage?
    emitter.instruction("b.eq __rt_php_compare");                               // otherwise compare its snapshot

    // -- keep both triples and both storage addresses across the conversion --
    emitter.label("__rt_pcr_convert");
    emitter.instruction("sub sp, sp, #128");                                    // allocate the comparison frame
    emitter.instruction("stp x29, x30, [sp, #112]");                            // save frame pointer and return address
    emitter.instruction("add x29, sp, #112");                                   // establish the frame pointer
    emitter.instruction("stp x0, x1, [sp, #0]");                                // save the left tag and low word
    emitter.instruction("str x2, [sp, #16]");                                   // save the left high word
    emitter.instruction("stp x3, x4, [sp, #24]");                               // save the right tag and low word
    emitter.instruction("str x5, [sp, #40]");                                   // save the right high word
    emitter.instruction("stp x6, x7, [sp, #48]");                               // save both storage addresses
    emitter.instruction("cmp x0, #6");                                          // which side holds the object?
    emitter.instruction("csel x0, x1, x4, eq");                                 // borrow that object
    emitter.instruction("bl __rt_obj_compare_string");                          // x0 = 1 with an owned __toString result in x1/x2
    emitter.instruction("cbz x0, __rt_pcr_snapshot");                           // without __toString nothing ran

    // -- put the string where the object was and read the other operand again --
    emitter.instruction("ldr x9, [sp, #0]");                                    // which side holds the object?
    emitter.instruction("cmp x9, #6");                                          // the left one?
    emitter.instruction("mov x9, sp");                                          // address the left triple
    emitter.instruction("add x10, sp, #24");                                    // address the right triple
    emitter.instruction("csel x11, x9, x10, eq");                               // the triple of the converted object
    emitter.instruction("stp x0, x1, [x11]");                                   // tag 1 = string, then its pointer
    emitter.instruction("str x2, [x11, #16]");                                  // and its length
    emitter.instruction("str x1, [sp, #96]");                                   // remember the converted string
    emitter.instruction("ldr x12, [sp, #56]");                                  // the right operand's storage
    emitter.instruction("ldr x13, [sp, #48]");                                  // the left operand's storage
    emitter.instruction("csel x12, x12, x13, eq");                              // the storage of the string operand
    emitter.instruction("csel x11, x10, x9, eq");                               // the triple of the string operand
    emitter.instruction("str x11, [sp, #104]");                                 // keep that triple's address across the unbox
    emitter.instruction("ldr x0, [x12]");                                       // load the box the storage holds now
    emitter.instruction("bl __rt_mixed_unbox");                                 // x0/x1/x2 = its current value
    emitter.instruction("ldr x11, [sp, #104]");                                 // recover the string operand's triple
    emitter.instruction("stp x0, x1, [x11]");                                   // replace its tag and low word
    emitter.instruction("str x2, [x11, #16]");                                  // replace its high word

    // -- compare what the storage holds now, under a guard for the converted string --
    emitter.instruction("ldr x0, [sp, #96]");                                   // the converted string is the guarded owner
    guards::guard(emitter, 64, 0);
    emitter.instruction("ldp x0, x1, [sp, #0]");                                // reload the left tag and low word
    emitter.instruction("ldr x2, [sp, #16]");                                   // reload the left high word
    emitter.instruction("ldp x3, x4, [sp, #24]");                               // reload the right tag and low word
    emitter.instruction("ldr x5, [sp, #40]");                                   // reload the right high word
    emitter.instruction("bl __rt_php_compare");                                 // apply PHP's ordering table
    emitter.instruction("stp x0, x1, [sp, #48]");                               // keep the ordering and the unordered flag
    guards::unguard(emitter, 64, 0);
    emitter.instruction("ldr x0, [sp, #96]");                                   // reload the converted string
    emitter.instruction("bl __rt_heap_free_safe");                              // release the __toString result
    emitter.instruction("ldp x0, x1, [sp, #48]");                               // return the ordering and the unordered flag
    emitter.instruction("b __rt_pcr_done");                                     // leave through the shared epilogue

    // -- no conversion ran, so the snapshot is current --
    emitter.label("__rt_pcr_snapshot");
    emitter.instruction("ldp x0, x1, [sp, #0]");                                // reload the left tag and low word
    emitter.instruction("ldr x2, [sp, #16]");                                   // reload the left high word
    emitter.instruction("ldp x3, x4, [sp, #24]");                               // reload the right tag and low word
    emitter.instruction("ldr x5, [sp, #40]");                                   // reload the right high word
    emitter.instruction("bl __rt_php_compare");                                 // apply PHP's ordering table
    emitter.label("__rt_pcr_done");
    emitter.instruction("ldp x29, x30, [sp, #112]");                            // restore frame pointer and return address
    emitter.instruction("add sp, sp, #128");                                    // release the comparison frame
    emitter.instruction("ret");                                                 // return the ordering
}

/// Emits the x86_64 body. Frame (128 bytes below `rbp`): the left triple from `[rbp-24]`, the
/// right one from `[rbp-48]`, the storage addresses at `[rbp-56]`/`[rbp-64]`, a guard record
/// at `[rbp-112]`, the converted string at `[rbp-120]`.
fn emit_x86_64(emitter: &mut Emitter) {
    // -- only an object beside a stored string needs a second read --
    emitter.instruction("cmp rdi, 6");                                          // is the left operand an object?
    emitter.instruction("jne __rt_pcr_right_object");                           // otherwise try the right one
    emitter.instruction("cmp rcx, 1");                                          // is the right operand a string?
    emitter.instruction("jne __rt_php_compare");                                // no conversion can run
    emitter.instruction("test r11, r11");                                       // does it live in rewritable storage?
    emitter.instruction("jnz __rt_pcr_convert");                                // convert first, then read it again
    emitter.instruction("jmp __rt_php_compare");                                // otherwise compare its snapshot
    emitter.label("__rt_pcr_right_object");
    emitter.instruction("cmp rcx, 6");                                          // is the right operand an object?
    emitter.instruction("jne __rt_php_compare");                                // no conversion can run
    emitter.instruction("cmp rdi, 1");                                          // is the left operand a string?
    emitter.instruction("jne __rt_php_compare");                                // no conversion can run
    emitter.instruction("test r10, r10");                                       // does it live in rewritable storage?
    emitter.instruction("jz __rt_php_compare");                                 // otherwise compare its snapshot

    // -- keep both triples and both storage addresses across the conversion --
    emitter.label("__rt_pcr_convert");
    emitter.instruction("push rbp");                                            // save the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the frame pointer
    emitter.instruction("sub rsp, 128");                                        // allocate the aligned comparison frame
    emitter.instruction("mov QWORD PTR [rbp - 24], rdi");                       // save the left tag
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // save the left low word
    emitter.instruction("mov QWORD PTR [rbp - 8], rdx");                        // save the left high word
    emitter.instruction("mov QWORD PTR [rbp - 48], rcx");                       // save the right tag
    emitter.instruction("mov QWORD PTR [rbp - 40], r8");                        // save the right low word
    emitter.instruction("mov QWORD PTR [rbp - 32], r9");                        // save the right high word
    emitter.instruction("mov QWORD PTR [rbp - 56], r10");                       // save the left storage address
    emitter.instruction("mov QWORD PTR [rbp - 64], r11");                       // save the right storage address
    emitter.instruction("cmp rdi, 6");                                          // which side holds the object?
    emitter.instruction("mov rdi, rsi");                                        // assume the left one
    emitter.instruction("cmovne rdi, r8");                                      // borrow the right one instead
    emitter.instruction("call __rt_obj_compare_string");                        // rax = 1 with an owned __toString result in rdi/rdx
    emitter.instruction("test rax, rax");                                       // did a conversion run?
    emitter.instruction("jz __rt_pcr_snapshot");                                // without __toString nothing ran

    // -- put the string where the object was and read the other operand again --
    emitter.instruction("lea r8, [rbp - 24]");                                  // address the left triple
    emitter.instruction("lea r9, [rbp - 48]");                                  // address the right triple
    emitter.instruction("mov r10, QWORD PTR [rbp - 64]");                       // the right operand's storage
    emitter.instruction("cmp QWORD PTR [rbp - 24], 6");                         // is the object on the left?
    emitter.instruction("je __rt_pcr_sides");                                   // the string operand is then on the right
    emitter.instruction("xchg r8, r9");                                         // otherwise the object is on the right
    emitter.instruction("mov r10, QWORD PTR [rbp - 56]");                       // and the string's storage on the left
    emitter.label("__rt_pcr_sides");
    emitter.instruction("mov QWORD PTR [r8], rax");                             // tag 1 = string for the converted object
    emitter.instruction("mov QWORD PTR [r8 + 8], rdi");                         // its pointer
    emitter.instruction("mov QWORD PTR [r8 + 16], rdx");                        // and its length
    emitter.instruction("mov QWORD PTR [rbp - 120], rdi");                      // remember the converted string
    emitter.instruction("mov QWORD PTR [rbp - 56], r9");                        // keep the string operand's triple across the unbox
    emitter.instruction("mov rax, QWORD PTR [r10]");                            // load the box the storage holds now
    emitter.instruction("call __rt_mixed_unbox");                               // rax/rdi/rdx = its current value
    emitter.instruction("mov r9, QWORD PTR [rbp - 56]");                        // recover the string operand's triple
    emitter.instruction("mov QWORD PTR [r9], rax");                             // replace its tag
    emitter.instruction("mov QWORD PTR [r9 + 8], rdi");                         // replace its low word
    emitter.instruction("mov QWORD PTR [r9 + 16], rdx");                        // replace its high word

    // -- compare what the storage holds now, under a guard for the converted string --
    emitter.instruction("mov rax, QWORD PTR [rbp - 120]");                      // the converted string is the guarded owner
    guards::guard(emitter, 0, 112);
    emitter.instruction("mov rdi, QWORD PTR [rbp - 24]");                       // reload the left tag
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // reload the left low word
    emitter.instruction("mov rdx, QWORD PTR [rbp - 8]");                        // reload the left high word
    emitter.instruction("mov rcx, QWORD PTR [rbp - 48]");                       // reload the right tag
    emitter.instruction("mov r8, QWORD PTR [rbp - 40]");                        // reload the right low word
    emitter.instruction("mov r9, QWORD PTR [rbp - 32]");                        // reload the right high word
    emitter.instruction("call __rt_php_compare");                               // apply PHP's ordering table
    emitter.instruction("mov QWORD PTR [rbp - 56], rax");                       // keep the ordering
    emitter.instruction("mov QWORD PTR [rbp - 64], rdx");                       // keep the unordered flag
    guards::unguard(emitter, 0, 112);
    emitter.instruction("mov rax, QWORD PTR [rbp - 120]");                      // reload the converted string
    emitter.instruction("call __rt_heap_free_safe");                            // release the __toString result
    emitter.instruction("mov rax, QWORD PTR [rbp - 56]");                       // return the ordering
    emitter.instruction("mov rdx, QWORD PTR [rbp - 64]");                       // and the unordered flag
    emitter.instruction("jmp __rt_pcr_done");                                   // leave through the shared epilogue

    // -- no conversion ran, so the snapshot is current --
    emitter.label("__rt_pcr_snapshot");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 24]");                       // reload the left tag
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // reload the left low word
    emitter.instruction("mov rdx, QWORD PTR [rbp - 8]");                        // reload the left high word
    emitter.instruction("mov rcx, QWORD PTR [rbp - 48]");                       // reload the right tag
    emitter.instruction("mov r8, QWORD PTR [rbp - 40]");                        // reload the right low word
    emitter.instruction("mov r9, QWORD PTR [rbp - 32]");                        // reload the right high word
    emitter.instruction("call __rt_php_compare");                               // apply PHP's ordering table
    emitter.label("__rt_pcr_done");
    emitter.instruction("leave");                                               // release the frame and restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the ordering
}
