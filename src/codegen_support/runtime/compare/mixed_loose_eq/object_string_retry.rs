//! Purpose:
//! Compares an object with a string for `==`: converts through `__toString()` and repeats the
//! comparison with the resulting string in the object's place.
//!
//! Called from:
//! - The object-versus-other arms in `super`.
//!
//! Key details:
//! - An object without `__toString()`, and any Closure, is never equal to a string.
//! - The conversion returns an owned copy of the string operand, so a method that releases the
//!   original leaves this comparison intact. An operand in reference storage is instead read
//!   again after the method ran, as `object_numeric_retry` does.
//! - Both owned strings are guarded during the comparison, because the method may have left
//!   another convertible object in reference storage.
//! - Parent frame offsets are AArch64 112 bytes and x86_64 96 bytes.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Exception-cleanup routine that releases one owned heap value of any kind.
const RELEASE_OWNED: &str = "__rt_exception_release_owned";

/// Emits the object-versus-string comparison; leaves the PHP boolean in the result register.
///
/// Reached only when the other operand is neither int nor float. Branches to
/// `__rt_mle_false` for every pair PHP cannot compare.
///
/// Temporary area (128 bytes from the stack pointer): `[0]` borrowed cell of the converted
/// string, `[24]` the result, `[32]` borrowed cell of the copied operand, `[64]`/`[96]` guards.
pub(super) fn emit_compare_stringable_object(emitter: &mut Emitter, left_object: bool) {
    let loaded = if left_object {
        "__rt_mle_string_right_loaded"
    } else {
        "__rt_mle_string_left_loaded"
    };
    match emitter.target.arch {
        Arch::AArch64 => {
            let (object_tag, other_tag) = if left_object { (24, 48) } else { (48, 24) };
            let (other_length, reference) = if left_object { (32, 8) } else { (56, 16) };
            emitter.instruction(&format!("ldr x9, [sp, #{other_tag}]"));        // reload the runtime tag of the other operand
            emitter.instruction("cmp x9, #1");                                  // is the other operand a string?
            emitter.instruction("b.ne __rt_mle_false");                         // an object never equals a resource or callable
            emitter.instruction(&format!("ldr x9, [sp, #{object_tag}]"));       // reload the runtime tag on the object side
            emitter.instruction("cmp x9, #6");                                  // is it an object rather than a callable descriptor?
            emitter.instruction("b.ne __rt_mle_false");                         // a Closure has no string conversion
            emitter.instruction(&format!("ldr x0, [sp, #{}]", object_tag + 8)); // pass the raw object
            emitter.instruction(&format!("ldp x1, x2, [sp, #{}]", other_tag + 8)); // pass the borrowed string operand
            abi::emit_call_label(emitter, "__rt_object_string_operand");
            emitter.instruction("cbz x0, __rt_mle_false");                      // an object without __toString() is not comparable
            emitter.instruction("sub sp, sp, #128");                            // reserve two borrowed string cells and their owner guards
            emitter.instruction("mov x9, #1");                                  // runtime tag of a string cell
            emitter.instruction("stp x9, x1, [sp]");                            // store the converted string tag and bytes
            emitter.instruction("str x2, [sp, #16]");                           // store the converted string length
            emitter.instruction("stp x9, x3, [sp, #32]");                       // store the copied operand tag and bytes
            emitter.instruction(&format!("ldr x9, [x29, #-{other_length}]"));   // recover the length of the copied operand
            emitter.instruction("str x9, [sp, #48]");                           // complete the copied operand cell
            abi::emit_guard_owned_at_stack(emitter, "x3", RELEASE_OWNED, 96);
            emitter.instruction("ldr x9, [sp, #8]");                            // reload the converted string bytes
            abi::emit_guard_owned_at_stack(emitter, "x9", RELEASE_OWNED, 64);
            emitter.instruction("add x0, sp, #32");                             // compare a value operand through its copy
            emitter.instruction(&format!("ldr x9, [x29, #-{reference}]"));      // recover optional stable reference storage
            emitter.instruction(&format!("cbz x9, {loaded}"));                  // value operands have no newer content
            emitter.instruction("ldr x0, [x9]");                                // read the box the reference cell owns now
            emitter.label(loaded);
            if left_object {
                emitter.instruction("mov x1, x0");                              // keep the other operand on the right
                emitter.instruction("mov x0, sp");                              // place the converted string on the original object side
            } else {
                emitter.instruction("mov x1, sp");                              // place the converted string on the original object side
            }
            emitter.instruction("ldr x2, [x29, #-80]");                         // preserve structural recursion depth across the conversion
            abi::emit_call_label(emitter, "__rt_mixed_loose_eq_d");
            emitter.instruction("str x0, [sp, #24]");                           // save the comparison result across the releases
            abi::emit_unguard_owned_at_stack(emitter, 64);
            abi::emit_unguard_owned_at_stack(emitter, 96);
            emitter.instruction("ldr x0, [sp, #8]");                            // reload the owned conversion result
            emitter.instruction("bl __rt_heap_free_safe");                      // release the converted string
            emitter.instruction("ldr x0, [sp, #40]");                           // reload the owned operand copy
            emitter.instruction("bl __rt_heap_free_safe");                      // release the operand copy
            emitter.instruction("ldr x0, [sp, #24]");                           // restore the comparison result
            emitter.instruction("add sp, sp, #128");                            // retire the borrowed cells
        }
        Arch::X86_64 => {
            let (object_tag, other_tag) = if left_object { (32, 56) } else { (56, 32) };
            let reference = if left_object { 96 } else { 88 };
            emitter.instruction(&format!("cmp QWORD PTR [rbp - {other_tag}], 1")); // is the other operand a string?
            emitter.instruction("jne __rt_mle_false");                          // an object never equals a resource or callable
            emitter.instruction(&format!("cmp QWORD PTR [rbp - {object_tag}], 6")); // is this an object rather than a callable descriptor?
            emitter.instruction("jne __rt_mle_false");                          // a Closure has no string conversion
            emitter.instruction(&format!("mov rdi, QWORD PTR [rbp - {}]", object_tag + 8)); // pass the raw object
            emitter.instruction(&format!("mov rsi, QWORD PTR [rbp - {}]", other_tag + 8)); // pass the borrowed string bytes
            emitter.instruction(&format!("mov rdx, QWORD PTR [rbp - {}]", other_tag + 16)); // pass the borrowed string length
            abi::emit_call_label(emitter, "__rt_object_string_operand");
            emitter.instruction("test rax, rax");                               // did the class convert to a string?
            emitter.instruction("jz __rt_mle_false");                           // an object without __toString() is not comparable
            emitter.instruction("sub rsp, 128");                                // reserve two borrowed string cells and their owner guards
            emitter.instruction("mov QWORD PTR [rsp], 1");                      // store the converted string runtime tag
            emitter.instruction("mov QWORD PTR [rsp + 8], rdi");                // store the converted string bytes
            emitter.instruction("mov QWORD PTR [rsp + 16], rdx");               // store the converted string length
            emitter.instruction("mov QWORD PTR [rsp + 32], 1");                 // store the copied operand runtime tag
            emitter.instruction("mov QWORD PTR [rsp + 40], rsi");               // store the copied operand bytes
            emitter.instruction(&format!("mov rax, QWORD PTR [rbp - {}]", other_tag + 16)); // recover the length of the copied operand
            emitter.instruction("mov QWORD PTR [rsp + 48], rax");               // complete the copied operand cell
            abi::emit_guard_owned_at_stack(emitter, "rsi", RELEASE_OWNED, 96);
            emitter.instruction("mov rax, QWORD PTR [rsp + 8]");                // reload the converted string bytes
            abi::emit_guard_owned_at_stack(emitter, "rax", RELEASE_OWNED, 64);
            emitter.instruction("lea rax, [rsp + 32]");                         // compare a value operand through its copy
            emitter.instruction(&format!("mov r10, QWORD PTR [rbp - {reference}]")); // recover optional stable reference storage
            emitter.instruction("test r10, r10");                               // is the operand held by a reference?
            emitter.instruction(&format!("je {loaded}"));                       // value operands have no newer content
            emitter.instruction("mov rax, QWORD PTR [r10]");                    // read the box the reference cell owns now
            emitter.label(loaded);
            let (other, converted) = if left_object { ("rsi", "rdi") } else { ("rdi", "rsi") };
            abi::emit_reg_move(emitter, other, "rax");
            abi::emit_reg_move(emitter, converted, "rsp");
            emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");               // preserve structural recursion depth across the conversion
            abi::emit_call_label(emitter, "__rt_mixed_loose_eq_d");
            emitter.instruction("mov QWORD PTR [rsp + 24], rax");               // save the comparison result across the releases
            abi::emit_unguard_owned_at_stack(emitter, 64);
            abi::emit_unguard_owned_at_stack(emitter, 96);
            emitter.instruction("mov rax, QWORD PTR [rsp + 8]");                // reload the owned conversion result
            emitter.instruction("call __rt_heap_free_safe");                    // release the converted string
            emitter.instruction("mov rax, QWORD PTR [rsp + 40]");               // reload the owned operand copy
            emitter.instruction("call __rt_heap_free_safe");                    // release the operand copy
            emitter.instruction("mov rax, QWORD PTR [rsp + 24]");               // restore the comparison result
            emitter.instruction("add rsp, 128");                                // retire the borrowed cells
        }
    }
}
