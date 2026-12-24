//! Purpose:
//! Writes the class name of an uncaught Throwable whose class was declared by `eval()`.
//!
//! Called from:
//! - `__rt_uncaught_render_one`, before it reads the compiled class-name table.
//!
//! Key details:
//! - Such an object carries its compiled parent's class id, so the table would name the parent.
//! - The bridge returns the name in an owned boxed cell, released here after the write.
//! - The result record is 24 bytes: kind and padding, value cell, throwable cell.

use crate::codegen_support::platform::Arch;
use elephc_memoir::{RecordOffset, owner_layout::EvalResultWords};
use crate::codegen_support::{abi, emit::Emitter};

/// Emits `__rt_uncaught_write_eval_class_name`: raw Throwable in the integer result register,
/// returns 1 there when the eval bridge knew the class and its name was written, else 0.
pub(super) fn emit(emitter: &mut Emitter) {
    let record = RecordOffset::new(0);
    let lookup = emitter.target.extern_symbol("__elephc_eval_dynamic_object_class_name");
    emitter.blank();
    emitter.comment("--- runtime: uncaught_write_eval_class_name ---");
    emitter.label_global("__rt_uncaught_write_eval_class_name");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("sub sp, sp, #48");                             // reserve the bridge result record and linkage
            emitter.instruction("stp x29, x30, [sp, #32]");                     // save frame pointer and return address
            emitter.instruction("add x29, sp, #32");                            // establish the frame pointer
            EvalResultWords::emit_initialize_stack(emitter, record);
            emitter.instruction("mov x1, #0");                                  // lookup kind 0 = the object's own class
            emitter.instruction("mov x2, sp");                                  // the bridge publishes its result here
            abi::emit_call_label(emitter, &lookup);
            emitter.instruction("cbnz w0, __rt_uncaught_eval_name_none");       // not an eval class: the caller uses the native table
            EvalResultWords::emit_borrow_stack_cell(emitter, record);
            emitter.instruction("bl __rt_mixed_unbox");                         // expose the name pointer in x1 and length in x2
            emitter.instruction("mov x0, x1");                                  // the write funnel takes the name pointer in x0
            emitter.instruction("mov x1, x2");                                  // and its length in x1
            emitter.instruction("bl __rt_stdout_write");                        // write the eval class name
            EvalResultWords::emit_release_stack_cell(emitter, record);                          // release it after the write
            emitter.instruction("mov x0, #1");                                  // report that the name was written
            emitter.instruction("b __rt_uncaught_eval_name_done");              // share the frame teardown
            emitter.label("__rt_uncaught_eval_name_none");
            emitter.instruction("mov x0, #0");                                  // report that the native table must answer
            emitter.label("__rt_uncaught_eval_name_done");
            emitter.instruction("ldp x29, x30, [sp, #32]");                     // restore frame pointer and return address
            emitter.instruction("add sp, sp, #48");                             // release the frame
        }
        Arch::X86_64 => {
            emitter.instruction("push rbp");                                    // preserve the caller frame pointer and align the stack
            emitter.instruction("mov rbp, rsp");                                // establish the frame pointer
            emitter.instruction("sub rsp, 32");                                 // reserve the bridge result record, alignment intact
            EvalResultWords::emit_initialize_stack(emitter, record);
            emitter.instruction("mov rdi, rax");                                // pass the borrowed raw Throwable
            emitter.instruction("xor esi, esi");                                // lookup kind 0 = the object's own class
            emitter.instruction("mov rdx, rsp");                                // the bridge publishes its result here
            abi::emit_call_label(emitter, &lookup);
            emitter.instruction("test eax, eax");                               // did the bridge own this object's class?
            emitter.instruction("jnz __rt_uncaught_eval_name_none");            // not an eval class: the caller uses the native table
            EvalResultWords::emit_borrow_stack_cell(emitter, record);
            emitter.instruction("call __rt_mixed_unbox");                       // expose the name pointer in rdi and length in rdx
            emitter.instruction("mov rsi, rdx");                                // the write funnel takes the length in rsi
            emitter.instruction("call __rt_stdout_write");                      // write the eval class name
            EvalResultWords::emit_release_stack_cell(emitter, record);                        // release it after the write
            emitter.instruction("mov eax, 1");                                  // report that the name was written
            emitter.instruction("jmp __rt_uncaught_eval_name_done");            // share the frame teardown
            emitter.label("__rt_uncaught_eval_name_none");
            emitter.instruction("xor eax, eax");                                // report that the native table must answer
            emitter.label("__rt_uncaught_eval_name_done");
            emitter.instruction("leave");                                       // release the frame and restore the caller's
        }
    }
    emitter.instruction("ret");                                                 // back to the exception renderer
}
