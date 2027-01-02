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
//! - A reference operand is a cell holding a Mixed box, or, when its address has the low bit
//!   set, a statically typed string cell. Its current value is borrowed into a second stack cell.
//! - Parent frame offsets are AArch64 112 bytes and x86_64 96 bytes. The object's own
//!   payload slots hold the saved result, since nothing reads the object afterwards.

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
            // -- only an object with __toString() can still be equal --
            emitter.instruction(&format!("ldr x9, [sp, #{tag}]"));              // identify the operand that reached the object arm
            emitter.instruction("cmp x9, #6");                                  // a Closure descriptor shares this arm but has no __toString
            emitter.instruction("b.ne __rt_mle_false");                         // a Closure never equals a string
            emitter.instruction(&format!("ldr x0, [sp, #{object}]"));           // borrow the object for its string conversion
            emitter.instruction("bl __rt_obj_compare_string");                  // x0 = 1 with an owned __toString result in x1/x2
            emitter.instruction("cbz x0, __rt_mle_false");                      // an object without __toString never equals a string
            emitter.instruction("str x1, [sp, #72]");                           // keep the converted string for release
            emitter.instruction("sub sp, sp, #96");                             // reserve two borrowed Mixed cells and an exceptional owner
            emitter.instruction("mov x9, #1");                                  // runtime tag 1 = string
            emitter.instruction("stp x9, x1, [sp]");                            // store the string tag and pointer
            emitter.instruction("str x2, [sp, #16]");                           // store the string length
            emit_current_string_operand(emitter, left_object);
            emitter.instruction("str x0, [sp, #24]");                           // keep the other operand across the registration
            emitter.instruction("ldr x0, [sp, #8]");                            // the retried operand may be a second object whose __toString throws
            guards::guard(emitter, 32, 128);
            let (string, converted) = if left_object { ("x1", "x0") } else { ("x0", "x1") };
            emitter.instruction(&format!("ldr {string}, [sp, #24]"));           // restore the current string-side operand
            emitter.instruction(&format!("mov {converted}, sp"));               // place the converted object on its original side
            emitter.instruction("ldr x2, [sp, #112]");                          // compare at the same recursion depth
            abi::emit_call_label(emitter, "__rt_mixed_loose_eq_d");
            emitter.instruction(&format!("str x0, [sp, #{}]", object + 96));    // save the equality across the string release
            guards::unguard(emitter, 32, 128);
            emitter.instruction("add sp, sp, #96");                             // retire the borrowed cells and the owner record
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
            emitter.instruction("sub rsp, 96");                                 // reserve two borrowed Mixed cells and an exceptional owner
            emitter.instruction("mov QWORD PTR [rsp], 1");                      // runtime tag 1 = string
            emitter.instruction("mov QWORD PTR [rsp + 8], rdi");                // store the string pointer
            emitter.instruction("mov QWORD PTR [rsp + 16], rdx");               // store the string length
            emit_current_string_operand(emitter, left_object);
            emitter.instruction("mov QWORD PTR [rsp + 24], rax");               // keep the other operand across the registration
            emitter.instruction("mov rax, QWORD PTR [rsp + 8]");                // the retried operand may be a second object whose __toString throws
            guards::guard(emitter, 32, 160);
            let (string, converted) = if left_object { ("rsi", "rdi") } else { ("rdi", "rsi") };
            emitter.instruction(&format!("mov {string}, QWORD PTR [rsp + 24]")); // restore the current string-side operand
            abi::emit_reg_move(emitter, converted, "rsp");
            emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");               // compare at the same recursion depth
            abi::emit_call_label(emitter, "__rt_mixed_loose_eq_d");
            emitter.instruction(&format!("mov QWORD PTR [rbp - {object}], rax")); // save the equality across the string release
            guards::unguard(emitter, 32, 160);
            emitter.instruction("add rsp, 96");                                 // retire the borrowed cells and the owner record
            emitter.instruction("mov rax, QWORD PTR [rbp - 80]");               // reload the converted string
            abi::emit_call_label(emitter, "__rt_heap_free_safe");
            emitter.instruction(&format!("mov rax, QWORD PTR [rbp - {object}]")); // reload the equality
            emitter.instruction("jmp __rt_mle_done");                           // return the string comparison result
        }
    }
}

/// Leaves the boxed string-side operand in the result register, reading it from its reference
/// storage when it has one. The caller has just reserved the 96-byte area below the frame,
/// whose last 32 bytes receive the borrowed cell built from the current value.
fn emit_current_string_operand(emitter: &mut Emitter, left_object: bool) {
    let side = if left_object { "right" } else { "left" };
    let done = format!("__rt_mle_string_{side}_loaded");
    match emitter.target.arch {
        Arch::AArch64 => {
            let (operand, reference) = if left_object { (104, 184) } else { (96, 176) };
            // -- load the string operand, through its cell when it has one --
            emitter.instruction(&format!("ldr x0, [sp, #{operand}]"));          // recover the original value for non-reference operands
            emitter.instruction(&format!("ldr x9, [sp, #{reference}]"));        // recover optional stable reference storage
            emitter.instruction(&format!("cbz x9, {done}"));                    // value operands retain their comparison snapshot
            emitter.instruction("mov x0, x9");                                  // pass the storage address
            emitter.instruction("bl __rt_compare_storage_value");               // x0/x1/x2 = its current value
            emitter.instruction("stp x0, x1, [sp, #64]");                       // borrow it as a Mixed cell
            emitter.instruction("str x2, [sp, #80]");                           // with its high word
            emitter.instruction("add x0, sp, #64");                             // compare against that cell
        }
        Arch::X86_64 => {
            let (operand, reference) = if left_object { (16, 96) } else { (8, 88) };
            emitter.instruction(&format!("mov rax, QWORD PTR [rbp - {operand}]")); // recover the original value for non-reference operands
            emitter.instruction(&format!("mov r10, QWORD PTR [rbp - {reference}]")); // recover optional stable reference storage
            emitter.instruction("test r10, r10");                               // distinguish references from value operands
            emitter.instruction(&format!("jz {done}"));                         // value operands retain their comparison snapshot
            emitter.instruction("mov rax, r10");                                // pass the storage address
            emitter.instruction("call __rt_compare_storage_value");             // rax/rdi/rdx = its current value
            emitter.instruction("mov QWORD PTR [rsp + 64], rax");               // borrow it as a Mixed cell
            emitter.instruction("mov QWORD PTR [rsp + 72], rdi");               // with its low word
            emitter.instruction("mov QWORD PTR [rsp + 80], rdx");               // and its high word
            emitter.instruction("lea rax, [rsp + 64]");                         // compare against that cell
        }
    }
    emitter.label(&done);
}
