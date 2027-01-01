//! Purpose:
//! Emits `__rt_callable_param_by_ref`, which reads from a callable descriptor whether the
//! parameter an argument binds to takes it by reference.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()`.
//!
//! Key details:
//! - Reads the descriptor signature record built by `callable_descriptor::signature_record`:
//!   regular count (+16), variadic index (+24), name table (+56), by-ref flag table (+80).
//! - Takes the descriptor, the argument's name (length 0 when positional) and its position,
//!   and returns 0 or 1. Programs with `eval()` use the interpreter's query instead.
//! - An argument a variadic collects takes the variadic parameter's passing mode.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// Emits the by-reference parameter query for the current target.
pub(crate) fn emit_callable_param_by_ref(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: callable_param_by_ref ---");
    emitter.label_global("__rt_callable_param_by_ref");
    if emitter.target.arch == Arch::X86_64 {
        emit_x86_64(emitter);
    } else {
        emit_aarch64(emitter);
    }
}

/// Emits the ARM64 body: x0=descriptor, x1=name, x2=name length, x3=position.
fn emit_aarch64(emitter: &mut Emitter) {
    emitter.instruction("sub sp, sp, #80");                                     // reserve the scan state and frame record
    emitter.instruction("stp x29, x30, [sp, #64]");                             // save the frame pointer and return address
    emitter.instruction("add x29, sp, #64");                                    // establish the helper frame
    emitter.instruction("ldr x9, [x0, #32]");                                   // load the descriptor's signature record
    emitter.instruction("cbz x9, __rt_callable_param_by_ref_no");               // a descriptor without one binds by value
    emitter.instruction("ldr x10, [x9, #80]");                                  // load the by-reference flag table
    emitter.instruction("cbz x10, __rt_callable_param_by_ref_no");              // a target without parameters has none
    emitter.instruction("str x9, [sp, #0]");                                    // keep the signature record across comparisons
    emitter.instruction("str x1, [sp, #8]");                                    // keep the argument name pointer
    emitter.instruction("str x2, [sp, #16]");                                   // keep the argument name length
    emitter.instruction("cbz x2, __rt_callable_param_by_ref_position");         // a positional argument binds by position

    // -- find the declared parameter the named argument binds to --
    emitter.instruction("str xzr, [sp, #24]");                                  // start at the first parameter
    emitter.label("__rt_callable_param_by_ref_name_loop");
    emitter.instruction("ldr x9, [sp, #0]");                                    // reload the signature record
    emitter.instruction("ldr x10, [sp, #24]");                                  // reload the parameter index
    emitter.instruction("ldr x11, [x9, #16]");                                  // load the regular parameter count
    emitter.instruction("cmp x10, x11");                                        // were all regular parameters compared?
    emitter.instruction("b.hs __rt_callable_param_by_ref_variadic");            // an unknown name is collected by the variadic, if any
    emitter.instruction("ldr x11, [x9, #56]");                                  // load the parameter name table
    emitter.instruction("add x11, x11, x10, lsl #4");                           // address this parameter's name entry
    emitter.instruction("ldr x1, [sp, #8]");                                    // pass the argument name as the left string
    emitter.instruction("ldr x2, [sp, #16]");                                   // pass the argument name length
    emitter.instruction("ldr x3, [x11]");                                       // pass the parameter name as the right string
    emitter.instruction("ldr x4, [x11, #8]");                                   // pass the parameter name length
    emitter.instruction("bl __rt_str_eq");                                      // parameter names match case-sensitively
    emitter.instruction("cbnz x0, __rt_callable_param_by_ref_named");           // read the flag of the matching parameter
    emitter.instruction("ldr x10, [sp, #24]");                                  // reload the parameter index
    emitter.instruction("add x10, x10, #1");                                    // advance to the next parameter
    emitter.instruction("str x10, [sp, #24]");                                  // save the advanced index
    emitter.instruction("b __rt_callable_param_by_ref_name_loop");              // compare the next parameter name
    emitter.label("__rt_callable_param_by_ref_named");
    emitter.instruction("ldr x3, [sp, #24]");                                   // the matching index selects the flag
    emitter.instruction("b __rt_callable_param_by_ref_flag");                   // load that parameter's passing mode

    // -- a position past the regular parameters belongs to the variadic --
    emitter.label("__rt_callable_param_by_ref_position");
    emitter.instruction("ldr x9, [sp, #0]");                                    // reload the signature record
    emitter.instruction("ldr x11, [x9, #16]");                                  // load the regular parameter count
    emitter.instruction("cmp x3, x11");                                         // does the position name a regular parameter?
    emitter.instruction("b.lo __rt_callable_param_by_ref_flag");                // a regular parameter has its own passing mode

    // -- collected arguments take the variadic parameter's passing mode --
    emitter.label("__rt_callable_param_by_ref_variadic");
    emitter.instruction("ldr x9, [sp, #0]");                                    // reload the signature record
    emitter.instruction("ldr x3, [x9, #24]");                                   // load the variadic parameter's index
    emitter.instruction("cmn x3, #1");                                          // does the target declare a variadic?
    emitter.instruction("b.eq __rt_callable_param_by_ref_no");                  // without one the argument passes by value

    emitter.label("__rt_callable_param_by_ref_flag");
    emitter.instruction("ldr x9, [sp, #0]");                                    // reload the signature record
    emitter.instruction("ldr x10, [x9, #80]");                                  // load the by-reference flag table
    emitter.instruction("ldr x0, [x10, x3, lsl #3]");                           // return the selected parameter's flag
    emitter.instruction("b __rt_callable_param_by_ref_done");                   // restore the caller frame
    emitter.label("__rt_callable_param_by_ref_no");
    emitter.instruction("mov x0, #0");                                          // the argument passes by value
    emitter.label("__rt_callable_param_by_ref_done");
    emitter.instruction("ldp x29, x30, [sp, #64]");                             // restore the frame pointer and return address
    emitter.instruction("add sp, sp, #80");                                     // release the scan state
    emitter.instruction("ret");                                                 // return the passing mode
}

/// Emits the x86_64 body: rdi=descriptor, rsi=name, rdx=name length, rcx=position.
fn emit_x86_64(emitter: &mut Emitter) {
    emitter.instruction("push rbp");                                            // save the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame
    emitter.instruction("sub rsp, 48");                                         // reserve the scan state, keeping calls aligned
    emitter.instruction("mov rax, QWORD PTR [rdi + 32]");                       // load the descriptor's signature record
    emitter.instruction("test rax, rax");                                       // does the descriptor carry a signature?
    emitter.instruction("jz __rt_callable_param_by_ref_no");                    // a descriptor without one binds by value
    emitter.instruction("cmp QWORD PTR [rax + 80], 0");                         // is there a by-reference flag table?
    emitter.instruction("je __rt_callable_param_by_ref_no");                    // a target without parameters has none
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // keep the signature record across comparisons
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // keep the argument name pointer
    emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                       // keep the argument name length
    emitter.instruction("test rdx, rdx");                                       // is the argument named?
    emitter.instruction("jz __rt_callable_param_by_ref_position");              // a positional argument binds by position

    // -- find the declared parameter the named argument binds to --
    emitter.instruction("mov QWORD PTR [rbp - 32], 0");                         // start at the first parameter
    emitter.label("__rt_callable_param_by_ref_name_loop");
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // reload the signature record
    emitter.instruction("mov r10, QWORD PTR [rbp - 32]");                       // reload the parameter index
    emitter.instruction("cmp r10, QWORD PTR [rax + 16]");                       // were all regular parameters compared?
    emitter.instruction("jae __rt_callable_param_by_ref_variadic");             // an unknown name is collected by the variadic, if any
    emitter.instruction("shl r10, 4");                                          // scale the index to a name entry
    emitter.instruction("add r10, QWORD PTR [rax + 56]");                       // address this parameter's name entry
    emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // pass the argument name as the left string
    emitter.instruction("mov rsi, QWORD PTR [rbp - 24]");                       // pass the argument name length
    emitter.instruction("mov rdx, QWORD PTR [r10]");                            // pass the parameter name as the right string
    emitter.instruction("mov rcx, QWORD PTR [r10 + 8]");                        // pass the parameter name length
    emitter.instruction("call __rt_str_eq");                                    // parameter names match case-sensitively
    emitter.instruction("test rax, rax");                                       // did this parameter name match?
    emitter.instruction("jnz __rt_callable_param_by_ref_named");                // read the flag of the matching parameter
    emitter.instruction("add QWORD PTR [rbp - 32], 1");                         // advance to the next parameter
    emitter.instruction("jmp __rt_callable_param_by_ref_name_loop");            // compare the next parameter name
    emitter.label("__rt_callable_param_by_ref_named");
    emitter.instruction("mov rcx, QWORD PTR [rbp - 32]");                       // the matching index selects the flag
    emitter.instruction("jmp __rt_callable_param_by_ref_flag");                 // load that parameter's passing mode

    // -- a position past the regular parameters belongs to the variadic --
    emitter.label("__rt_callable_param_by_ref_position");
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // reload the signature record
    emitter.instruction("cmp rcx, QWORD PTR [rax + 16]");                       // does the position name a regular parameter?
    emitter.instruction("jb __rt_callable_param_by_ref_flag");                  // a regular parameter has its own passing mode

    // -- collected arguments take the variadic parameter's passing mode --
    emitter.label("__rt_callable_param_by_ref_variadic");
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // reload the signature record
    emitter.instruction("mov rcx, QWORD PTR [rax + 24]");                       // load the variadic parameter's index
    emitter.instruction("cmp rcx, -1");                                         // does the target declare a variadic?
    emitter.instruction("je __rt_callable_param_by_ref_no");                    // without one the argument passes by value

    emitter.label("__rt_callable_param_by_ref_flag");
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // reload the signature record
    emitter.instruction("mov rax, QWORD PTR [rax + 80]");                       // load the by-reference flag table
    emitter.instruction("mov rax, QWORD PTR [rax + rcx * 8]");                  // return the selected parameter's flag
    emitter.instruction("jmp __rt_callable_param_by_ref_done");                 // restore the caller frame
    emitter.label("__rt_callable_param_by_ref_no");
    emitter.instruction("xor eax, eax");                                        // the argument passes by value
    emitter.label("__rt_callable_param_by_ref_done");
    emitter.instruction("leave");                                               // release the scan state and restore rbp
    emitter.instruction("ret");                                                 // return the passing mode
}
