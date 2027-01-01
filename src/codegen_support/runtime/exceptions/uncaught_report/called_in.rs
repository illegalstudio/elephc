//! Purpose:
//! Writes the ` and defined` PHP puts between an argument `TypeError` and its location.
//!
//! Called from:
//! - `__rt_uncaught_render_one`, right after the message, for reports and `__toString()`.
//!
//! Key details:
//! - Such a message ends with the caller's place (`..., called in <file> on line <n>`), and the
//!   location that follows is the callee's declaration, hence the two words between them.
//! - `getMessage()` does not have them. Only interpreted code raises these messages.

use crate::codegen_support::platform::Arch;
use crate::codegen_support::{abi, emit::Emitter};

/// Text that marks a message naming the calling line.
const CALLED_IN: &str = ", called in ";

/// Text written between that message and the location.
const AND_DEFINED: &str = " and defined";

/// Returns the two strings as assembler data.
pub(in crate::codegen_support::runtime) fn data() -> String {
    format!(
        ".globl _uncaught_exc_called_in\n_uncaught_exc_called_in:\n    .ascii \"{CALLED_IN}\"\n\
         .globl _uncaught_exc_and_defined\n_uncaught_exc_and_defined:\n    .ascii \"{AND_DEFINED}\"\n"
    )
}

/// Emits `__rt_uncaught_write_and_defined`: raw Throwable in the integer result register, nothing
/// returned.
pub(super) fn emit(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: uncaught_write_and_defined ---");
    emitter.label_global("__rt_uncaught_write_and_defined");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("stp x29, x30, [sp, #-16]!");                   // save frame pointer and return address
            emitter.instruction("mov x29, sp");                                 // establish the frame pointer
            emitter.instruction("ldr x10, [x0]");                               // class id from the object header
            abi::emit_load_symbol_to_reg(emitter, "x9", "_spl_type_error_class_id", 0);
            emitter.instruction("cmp x10, x9");                                 // PHP adds the words to a TypeError only
            emitter.instruction("b.ne __rt_uncaught_write_and_defined_done");   // any other class keeps its message as it is
            emitter.instruction("ldp x1, x2, [x0, #8]");                        // message pointer and length, the haystack
            abi::emit_symbol_address(emitter, "x3", "_uncaught_exc_called_in");
            emitter.instruction(&format!("mov x4, #{}", CALLED_IN.len()));      // length of the searched text
            emitter.instruction("bl __rt_strpos");                              // offset in x0, or -1
            emitter.instruction("cmn x0, #1");                                  // does the message name the calling line?
            emitter.instruction("b.eq __rt_uncaught_write_and_defined_done");   // no: nothing to add
            abi::emit_symbol_address(emitter, "x0", "_uncaught_exc_and_defined");
            emitter.instruction(&format!("mov x1, #{}", AND_DEFINED.len()));    // " and defined"
            emitter.instruction("bl __rt_stdout_write");                        // introduce the declaration's place
            emitter.label("__rt_uncaught_write_and_defined_done");
            emitter.instruction("ldp x29, x30, [sp], #16");                     // restore frame pointer and return address
        }
        Arch::X86_64 => {
            emitter.instruction("push rbp");                                    // preserve the caller frame pointer and align the stack
            emitter.instruction("mov rbp, rsp");                                // establish the frame pointer
            abi::emit_load_symbol_to_reg(emitter, "r10", "_spl_type_error_class_id", 0);
            emitter.instruction("cmp QWORD PTR [rax], r10");                    // PHP adds the words to a TypeError only
            emitter.instruction("jne __rt_uncaught_write_and_defined_done");    // any other class keeps its message as it is
            emitter.instruction("mov rdi, QWORD PTR [rax + 8]");                // message pointer, the haystack
            emitter.instruction("mov rsi, QWORD PTR [rax + 16]");               // message length
            abi::emit_symbol_address(emitter, "rdx", "_uncaught_exc_called_in");
            emitter.instruction(&format!("mov ecx, {}", CALLED_IN.len()));      // length of the searched text
            emitter.instruction("call __rt_strpos");                            // offset in rax, or -1
            emitter.instruction("cmp rax, -1");                                 // does the message name the calling line?
            emitter.instruction("je __rt_uncaught_write_and_defined_done");     // no: nothing to add
            abi::emit_symbol_address(emitter, "rdi", "_uncaught_exc_and_defined");
            emitter.instruction(&format!("mov esi, {}", AND_DEFINED.len()));    // " and defined"
            emitter.instruction("call __rt_stdout_write");                      // introduce the declaration's place
            emitter.label("__rt_uncaught_write_and_defined_done");
            emitter.instruction("pop rbp");                                     // restore the caller frame pointer
        }
    }
    emitter.instruction("ret");                                                 // back to the exception renderer
}
