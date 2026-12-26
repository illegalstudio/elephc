//! Purpose:
//! Emits `__rt_compare_object_dispatch`, which asks the program's internal class comparison
//! dispatcher about boxed operands the caller made for this one call.
//!
//! Called from:
//! - The ordering comparison and the `__toString()` probes, around
//!   `__elephc_internal_object_compare`.
//!
//! Key details:
//! - The helper consumes its boxes. A class handler may throw, so each box stays in an exception
//!   guard until the dispatcher returns.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

use super::super::exceptions::guards;

/// Emits `__rt_compare_object_dispatch` for the active target.
///
/// Input: an owned box in AArch64 `x0` / x86_64 `rdi`, and a second owned box in `x1` / `rsi`,
/// or 0 to compare the first with itself. Output: the dispatcher's ordering in `x0` / `rax`.
pub fn emit_compare_object_dispatch(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: compare_object_dispatch ---");
    emitter.label_global("__rt_compare_object_dispatch");
    match emitter.target.arch {
        Arch::AArch64 => emit_aarch64(emitter),
        Arch::X86_64 => emit_x86_64(emitter),
    }
}

/// Emits the AArch64 body. Frame (112 bytes): guard records at `[sp,#0]` and `[sp,#32]`, the
/// boxes at `[sp,#64]`/`[sp,#72]`, the answer at `[sp,#80]`, `x29`/`x30` at `[sp,#96]`.
fn emit_aarch64(emitter: &mut Emitter) {
    let dispatcher = crate::names::function_symbol("__elephc_internal_object_compare");
    // -- publish the boxes as exception owners --
    emitter.instruction("sub sp, sp, #112");                                    // reserve the dispatch frame
    emitter.instruction("stp x29, x30, [sp, #96]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #96");                                    // establish the frame pointer
    emitter.instruction("stp x0, x1, [sp, #64]");                               // keep both owned boxes
    guards::guard(emitter, 0, 32);
    emitter.instruction("ldr x0, [sp, #72]");                                   // is there a second box?
    emitter.instruction("cbz x0, __rt_cod_call");                               // a probe passes only one
    guards::guard(emitter, 32, 64);
    // -- ask the dispatcher --
    emitter.label("__rt_cod_call");
    emitter.instruction("ldr x0, [sp, #64]");                                   // the left operand
    emitter.instruction("ldr x1, [sp, #72]");                                   // the right operand
    emitter.instruction("cmp x1, #0");                                          // a probe compares its box
    emitter.instruction("csel x1, x0, x1, eq");                                 // with itself
    abi::emit_call_label(emitter, &dispatcher);
    emitter.instruction("str x0, [sp, #80]");                                   // keep the answer across the releases
    // -- retire the guards, newest first, and release the boxes --
    emitter.instruction("ldr x0, [sp, #72]");                                   // was there a second box?
    emitter.instruction("cbz x0, __rt_cod_first");                              // only the first one was guarded
    guards::unguard(emitter, 32, 64);
    emitter.instruction("ldr x0, [sp, #72]");                                   // the second box
    emitter.instruction("bl __rt_decref_mixed");                                // release it
    emitter.label("__rt_cod_first");
    guards::unguard(emitter, 0, 32);
    emitter.instruction("ldr x0, [sp, #64]");                                   // the first box
    emitter.instruction("bl __rt_decref_mixed");                                // release it
    emitter.instruction("ldr x0, [sp, #80]");                                   // return the ordering
    emitter.instruction("ldp x29, x30, [sp, #96]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #112");                                    // release the dispatch frame
    emitter.instruction("ret");                                                 // return to the comparison
}

/// Emits the x86_64 body. Frame (96 bytes below `rbp`): guard records at `[rbp-32]` and
/// `[rbp-64]`, the boxes at `[rbp-72]`/`[rbp-80]`, the answer at `[rbp-88]`.
fn emit_x86_64(emitter: &mut Emitter) {
    let dispatcher = crate::names::function_symbol("__elephc_internal_object_compare");
    // -- publish the boxes as exception owners --
    emitter.instruction("push rbp");                                            // save the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the frame pointer
    emitter.instruction("sub rsp, 96");                                         // reserve the aligned dispatch frame
    emitter.instruction("mov QWORD PTR [rbp - 72], rdi");                       // keep the first owned box
    emitter.instruction("mov QWORD PTR [rbp - 80], rsi");                       // keep the second, if any
    emitter.instruction("mov rax, rdi");                                        // the first box is the guarded owner
    guards::guard(emitter, 0, 32);
    emitter.instruction("mov rax, QWORD PTR [rbp - 80]");                       // is there a second box?
    emitter.instruction("test rax, rax");                                       // a probe passes only one
    emitter.instruction("jz __rt_cod_call");                                    // so nothing else to guard
    guards::guard(emitter, 32, 64);
    // -- ask the dispatcher --
    emitter.label("__rt_cod_call");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 72]");                       // the left operand
    emitter.instruction("mov rsi, QWORD PTR [rbp - 80]");                       // the right operand
    emitter.instruction("test rsi, rsi");                                       // a probe compares its box
    emitter.instruction("cmovz rsi, rdi");                                      // with itself
    abi::emit_call_label(emitter, &dispatcher);
    emitter.instruction("mov QWORD PTR [rbp - 88], rax");                       // keep the answer across the releases
    // -- retire the guards, newest first, and release the boxes --
    emitter.instruction("cmp QWORD PTR [rbp - 80], 0");                         // was there a second box?
    emitter.instruction("je __rt_cod_first");                                   // only the first one was guarded
    guards::unguard(emitter, 32, 64);
    emitter.instruction("mov rax, QWORD PTR [rbp - 80]");                       // the second box
    emitter.instruction("call __rt_decref_mixed");                              // release it
    emitter.label("__rt_cod_first");
    guards::unguard(emitter, 0, 32);
    emitter.instruction("mov rax, QWORD PTR [rbp - 72]");                       // the first box
    emitter.instruction("call __rt_decref_mixed");                              // release it
    emitter.instruction("mov rax, QWORD PTR [rbp - 88]");                       // return the ordering
    emitter.instruction("leave");                                               // release the frame and restore the caller frame pointer
    emitter.instruction("ret");                                                 // return to the comparison
}
