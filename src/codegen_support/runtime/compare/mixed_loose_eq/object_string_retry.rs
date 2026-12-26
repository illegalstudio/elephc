//! Purpose:
//! Compares an object's `__toString()` result with the string operand beside it.
//!
//! Called from:
//! - The object arms in `super`, once the other operand is known to be a string.
//!
//! Key details:
//! - The conversion runs PHP code, which may replace the string held by a reference
//!   operand. As in PHP, the comparison reads the operand after the call.
//! - The converted string is a borrowed three-word Mixed cell on the stack; its payload is
//!   owned here and released after the comparison. The reloaded operand may be another
//!   object, so an exception guard owns the payload while the comparison retries.
//! - Parent frame offsets are AArch64 112 bytes and x86_64 96 bytes. The object's own
//!   payload slots hold the saved result, since nothing reads the object afterwards.

use super::object_numeric_retry::emit_reload_operand;
use crate::codegen_support::runtime::exceptions::guards;
use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Emits the `__rt_mle_object_string_{right,left}` arm for an object on the left or right.
/// The label names the side of the string, like the object-versus-number arms.
pub(super) fn emit_compare_stringable_object(emitter: &mut Emitter, left_object: bool) {
    let string_side = if left_object { "right" } else { "left" };
    emitter.label(&format!("__rt_mle_object_string_{string_side}"));
    match emitter.target.arch {
        Arch::AArch64 => {
            let (tag, object) = if left_object { (24, 32) } else { (48, 56) };
            emitter.instruction(&format!("ldr x9, [sp, #{tag}]"));              // identify the operand that reached the object arm
            emitter.instruction("cmp x9, #6");                                  // a Closure descriptor shares this arm but has no __toString
            emitter.instruction("b.ne __rt_mle_false");                         // a Closure never equals a string
            emitter.instruction(&format!("ldr x0, [sp, #{object}]"));           // borrow the object for its string conversion
            emitter.instruction("bl __rt_obj_compare_string");                  // x0 = 1 with an owned __toString result in x1/x2
            emitter.instruction("cbz x0, __rt_mle_false");                      // an object without __toString never equals a string
            emitter.instruction("str x1, [sp, #72]");                           // keep the converted string for release
            emit_reload_operand(emitter, left_object, "string");
            emitter.instruction("sub sp, sp, #64");                             // reserve an aligned borrowed Mixed cell and an exceptional owner
            emitter.instruction("mov x9, #1");                                  // runtime tag 1 = string
            emitter.instruction("stp x9, x1, [sp]");                            // store the string tag and pointer
            emitter.instruction("stp x2, x0, [sp, #16]");                       // store the string length, then keep the other operand
            emitter.instruction("mov x0, x1");                                  // the retried operand may be a second object whose __toString throws
            guards::guard(emitter, 32, 128);
            let (string, converted) = if left_object { ("x1", "x0") } else { ("x0", "x1") };
            emitter.instruction(&format!("ldr {string}, [sp, #24]"));           // restore the current string-side operand
            emitter.instruction(&format!("mov {converted}, sp"));               // place the converted object on its original side
            emitter.instruction("ldr x2, [sp, #80]");                           // compare at the same recursion depth
            abi::emit_call_label(emitter, "__rt_mixed_loose_eq_d");
            emitter.instruction(&format!("str x0, [sp, #{}]", object + 64));    // save the equality across the string release
            guards::unguard(emitter, 32, 128);
            emitter.instruction("add sp, sp, #64");                             // retire the borrowed cell and the owner record
            emitter.instruction("ldr x0, [sp, #72]");                           // reload the converted string
            emitter.instruction("bl __rt_heap_free_safe");                      // release the __toString result
            emitter.instruction(&format!("ldr x0, [sp, #{object}]"));           // reload the equality
            emitter.instruction("b __rt_mle_done");                             // return the string comparison result
        }
        Arch::X86_64 => {
            let (tag, object) = if left_object { (32, 40) } else { (56, 64) };
            emitter.instruction(&format!("cmp QWORD PTR [rbp - {tag}], 6"));    // a Closure descriptor shares this arm but has no __toString
            emitter.instruction("jne __rt_mle_false");                          // a Closure never equals a string
            emitter.instruction(&format!("mov rdi, QWORD PTR [rbp - {object}]")); // borrow the object for its string conversion
            abi::emit_call_label(emitter, "__rt_obj_compare_string");           // rax = 1 with an owned __toString result in rdi/rdx
            emitter.instruction("test rax, rax");                               // does the object have a string form?
            emitter.instruction("jz __rt_mle_false");                           // an object without __toString never equals a string
            emitter.instruction("mov QWORD PTR [rbp - 80], rdi");               // keep the converted string for release
            emit_reload_operand(emitter, left_object, "string");
            emitter.instruction("sub rsp, 64");                                 // reserve an aligned borrowed Mixed cell and an exceptional owner
            emitter.instruction("mov QWORD PTR [rsp], 1");                      // runtime tag 1 = string
            emitter.instruction("mov QWORD PTR [rsp + 8], rdi");                // store the string pointer
            emitter.instruction("mov QWORD PTR [rsp + 16], rdx");               // store the string length
            emitter.instruction("mov QWORD PTR [rsp + 24], rax");               // keep the other operand across the registration
            emitter.instruction("mov rax, rdi");                                // the retried operand may be a second object whose __toString throws
            guards::guard(emitter, 32, 128);
            let (string, converted) = if left_object { ("rsi", "rdi") } else { ("rdi", "rsi") };
            emitter.instruction(&format!("mov {string}, QWORD PTR [rsp + 24]")); // restore the current string-side operand
            abi::emit_reg_move(emitter, converted, "rsp");
            emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");               // compare at the same recursion depth
            abi::emit_call_label(emitter, "__rt_mixed_loose_eq_d");
            emitter.instruction(&format!("mov QWORD PTR [rbp - {object}], rax")); // save the equality across the string release
            guards::unguard(emitter, 32, 128);
            emitter.instruction("add rsp, 64");                                 // retire the borrowed cell and the owner record
            emitter.instruction("mov rax, QWORD PTR [rbp - 80]");               // reload the converted string
            abi::emit_call_label(emitter, "__rt_heap_free_safe");
            emitter.instruction(&format!("mov rax, QWORD PTR [rbp - {object}]")); // reload the equality
            emitter.instruction("jmp __rt_mle_done");                           // return the string comparison result
        }
    }
}
