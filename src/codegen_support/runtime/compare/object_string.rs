//! Purpose:
//! Emits the comparison helpers for a Stringable object beside a string:
//! `__rt_object_stringable` and `__rt_pcmp_object_string`.
//!
//! Called from:
//! - `__rt_php_compare` and `__rt_mixed_loose_eq` when one operand is an object and the other a
//!   string.
//!
//! Key details:
//! - PHP converts the object with `__toString()` and compares two strings. An object without it
//!   keeps the ordinary object rules.
//! - The converted string is owned by the helper and released after the comparison.
//! - An `eval()` class that extends a compiled one keeps the parent's class id, so the bridge is
//!   asked before the compiled class table.
//! - The box built for the cast is guarded, so a throwing `__toString()` releases it.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Emits both helpers for the active target.
pub(super) fn emit_object_string_compare(emitter: &mut Emitter, eval_bridge: bool) {
    if emitter.target.arch == Arch::X86_64 {
        emit_x86_64(emitter, eval_bridge);
    } else {
        emit_aarch64(emitter, eval_bridge);
    }
}

/// Emits the AArch64 variants.
fn emit_aarch64(emitter: &mut Emitter, eval_bridge: bool) {
    emitter.blank();
    emitter.comment("--- runtime: object_string_compare ---");
    emitter.label_global("__rt_object_stringable");
    if eval_bridge {
        emitter.instruction("sub sp, sp, #32");                                 // frame for the object pointer across the bridge probe
        emitter.instruction("stp x29, x30, [sp, #16]");                         // save frame pointer and return address
        emitter.instruction("str x0, [sp, #0]");                                // save the object pointer
        abi::emit_eval_object_has_to_string(emitter, "x0");
        emitter.instruction("mov x10, x0");                                     // x10 = whether an eval class converts the object
        emitter.instruction("ldr x9, [sp, #0]");                                // reload the object pointer
        emitter.instruction("ldp x29, x30, [sp, #16]");                         // restore frame pointer and return address
        emitter.instruction("add sp, sp, #32");                                 // release the probe frame
        emitter.instruction("mov x0, #1");                                      // an eval conversion makes the object Stringable
        emitter.instruction("cbnz x10, __rt_object_stringable_done");           // no need to consult the compiled table
        emitter.instruction("mov x0, x9");                                      // restore the object pointer
    }
    emitter.instruction("mov x9, x0");                                          // x9 = object pointer
    emitter.instruction("mov x0, #0");                                          // default to no string conversion
    emitter.instruction("ldr x10, [x9]");                                       // x10 = dense runtime class id
    emitter.instruction("tbnz x10, #63, __rt_object_stringable_done");          // synthetic ids index no class metadata
    abi::emit_load_symbol_to_reg(emitter, "x11", "_class_tostring_count", 0);
    emitter.instruction("cmp x10, x11");                                        // is the class id inside the table?
    emitter.instruction("b.hs __rt_object_stringable_done");                    // out-of-range ids have no conversion
    abi::emit_symbol_address(emitter, "x11", "_class_tostring_ptrs");
    emitter.instruction("ldr x11, [x11, x10, lsl #3]");                         // resolve the __toString entry
    emitter.instruction("cmp x11, #0");                                         // does the class publish one?
    emitter.instruction("cset x0, ne");                                         // report whether the object converts to a string
    emitter.label("__rt_object_stringable_done");
    emitter.instruction("ret");                                                 // x0 = 1 for a Stringable object

    // -- PHP orders a Stringable object against a string as two strings --
    emitter.label_global("__rt_pcmp_object_string");
    emitter.instruction("sub sp, sp, #112");                                    // reserve both operand triples and a guard record
    emitter.instruction("stp x29, x30, [sp, #96]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #96");                                    // establish the helper frame
    emitter.instruction("stp x0, x1, [sp, #0]");                                // save the left tag and low word
    emitter.instruction("str x2, [sp, #16]");                                   // save the left high word
    emitter.instruction("stp x3, x4, [sp, #24]");                               // save the right tag and low word
    emitter.instruction("str x5, [sp, #40]");                                   // save the right high word
    emitter.instruction("mov x11, #0");                                         // byte offset of the object operand: left by default
    emitter.instruction("cmp x0, #6");                                          // is the left operand the object?
    emitter.instruction("b.eq __rt_pcmp_object_string_probe");                  // convert the left operand
    emitter.instruction("mov x11, #24");                                        // otherwise convert the right operand
    emitter.label("__rt_pcmp_object_string_probe");
    emitter.instruction("str x11, [sp, #48]");                                  // remember which operand is converted
    emitter.instruction("add x12, sp, x11");                                    // address the object triple
    emitter.instruction("ldr x0, [x12, #8]");                                   // x0 = object pointer
    emitter.instruction("bl __rt_object_stringable");                           // does it have __toString?
    emitter.instruction("cbz x0, __rt_pcmp_object_string_plain");               // an ordinary object keeps the object ordering
    emitter.instruction("ldr x11, [sp, #48]");                                  // reload the object operand offset
    emitter.instruction("add x12, sp, x11");                                    // address the object triple
    emitter.instruction("mov x0, #6");                                          // box tag 6 = object
    emitter.instruction("ldr x1, [x12, #8]");                                   // payload = object pointer
    emitter.instruction("mov x2, #0");                                          // objects have no high word
    emitter.instruction("bl __rt_mixed_from_value");                            // box the object for the string cast
    emitter.instruction("str x0, [sp, #56]");                                   // keep the box across the cast
    emitter.instruction("str x0, [sp, #88]");                                   // the guard owns the box while __toString runs
    abi::emit_symbol_address(emitter, "x9", "__rt_exception_release_owned");
    emitter.instruction("str x9, [sp, #72]");                                   // release it if the conversion throws
    emitter.instruction("add x0, sp, #64");                                     // address the guard record
    emitter.instruction("mov x1, #0");                                          // publish it at the head of the unwind chain
    emitter.instruction("bl __rt_exception_guard_owned");                       // guard the box
    emitter.instruction("ldr x0, [sp, #56]");                                   // pass the box to the string cast
    emitter.instruction("bl __rt_mixed_cast_string");                           // x1/x2 = owned __toString result
    emitter.instruction("ldr x11, [sp, #48]");                                  // reload the object operand offset
    emitter.instruction("add x12, sp, x11");                                    // address the converted triple
    emitter.instruction("str x1, [x12, #8]");                                   // publish the string pointer
    emitter.instruction("str x2, [x12, #16]");                                  // publish the string length
    emitter.instruction("add x0, sp, #64");                                     // address the guard record
    emitter.instruction("bl __rt_exception_unguard_owned");                     // the box returns to normal release
    emitter.instruction("ldr x11, [sp, #48]");                                  // reload the object operand offset
    emitter.instruction("add x12, sp, x11");                                    // address the converted triple
    emitter.instruction("mov x9, #1");                                          // the operand is now a string
    emitter.instruction("str x9, [x12]");                                       // publish the string tag
    emitter.instruction("ldr x0, [sp, #56]");                                   // reload the temporary box
    emitter.instruction("bl __rt_decref_mixed");                                // release it
    emitter.instruction("ldp x0, x1, [sp, #0]");                                // reload the left tag and low word
    emitter.instruction("ldr x2, [sp, #16]");                                   // reload the left high word
    emitter.instruction("ldp x3, x4, [sp, #24]");                               // reload the right tag and low word
    emitter.instruction("ldr x5, [sp, #40]");                                   // reload the right high word
    emitter.instruction("bl __rt_php_compare");                                 // order the two strings
    emitter.instruction("str x0, [sp, #56]");                                   // keep the ordering across the release
    emitter.instruction("ldr x11, [sp, #48]");                                  // reload the converted operand offset
    emitter.instruction("add x12, sp, x11");                                    // address the converted triple
    emitter.instruction("ldr x0, [x12, #8]");                                   // x0 = owned string
    emitter.instruction("bl __rt_heap_free_safe");                              // release the converted string
    emitter.instruction("ldr x0, [sp, #56]");                                   // return the ordering
    emitter.instruction("mov x1, #0");                                          // string ordering is never unordered
    emitter.instruction("b __rt_pcmp_object_string_return");                    // leave the helper
    emitter.label("__rt_pcmp_object_string_plain");
    emitter.instruction("ldp x0, x1, [sp, #0]");                                // restore the left tag and low word
    emitter.instruction("ldr x2, [sp, #16]");                                   // restore the left high word
    emitter.instruction("ldp x3, x4, [sp, #24]");                               // restore the right tag and low word
    emitter.instruction("ldr x5, [sp, #40]");                                   // restore the right high word
    emitter.instruction("ldp x29, x30, [sp, #96]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #112");                                    // release the helper frame
    emitter.instruction("b __rt_php_compare_values");                           // compare the object the ordinary way
    emitter.label("__rt_pcmp_object_string_return");
    emitter.instruction("ldp x29, x30, [sp, #96]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #112");                                    // release the helper frame
    emitter.instruction("ret");                                                 // x0 = ordering, x1 = unordered flag
}

/// Emits the x86_64 variants.
fn emit_x86_64(emitter: &mut Emitter, eval_bridge: bool) {
    emitter.blank();
    emitter.comment("--- runtime: object_string_compare ---");
    emitter.label_global("__rt_object_stringable");
    if eval_bridge {
        emitter.instruction("push rbp");                                        // preserve the caller frame pointer
        emitter.instruction("mov rbp, rsp");                                    // establish the probe frame
        emitter.instruction("sub rsp, 16");                                     // keep the object pointer across the bridge probe
        emitter.instruction("mov [rsp], rax");                                  // save the object pointer
        abi::emit_eval_object_has_to_string(emitter, "rax");
        emitter.instruction("mov r10, rax");                                    // r10 = whether an eval class converts the object
        emitter.instruction("mov r11, [rsp]");                                  // reload the object pointer
        emitter.instruction("mov rsp, rbp");                                    // release the probe frame
        emitter.instruction("pop rbp");                                         // restore the caller frame pointer
        emitter.instruction("mov eax, 1");                                      // an eval conversion makes the object Stringable
        emitter.instruction("test r10, r10");                                   // did the bridge claim the object?
        emitter.instruction("jnz __rt_object_stringable_done");                 // no need to consult the compiled table
        emitter.instruction("mov rax, r11");                                    // restore the object pointer
    }
    emitter.instruction("mov r10, rax");                                        // r10 = object pointer
    emitter.instruction("xor eax, eax");                                        // default to no string conversion
    emitter.instruction("mov r10, QWORD PTR [r10]");                            // r10 = dense runtime class id
    emitter.instruction("test r10, r10");                                       // synthetic ids are negative
    emitter.instruction("js __rt_object_stringable_done");                      // they index no class metadata
    abi::emit_load_symbol_to_reg(emitter, "r11", "_class_tostring_count", 0);
    emitter.instruction("cmp r10, r11");                                        // is the class id inside the table?
    emitter.instruction("jae __rt_object_stringable_done");                     // out-of-range ids have no conversion
    abi::emit_symbol_address(emitter, "r11", "_class_tostring_ptrs");
    emitter.instruction("cmp QWORD PTR [r11 + r10 * 8], 0");                    // does the class publish __toString?
    emitter.instruction("setne al");                                            // report whether the object converts to a string
    emitter.label("__rt_object_stringable_done");
    emitter.instruction("ret");                                                 // rax = 1 for a Stringable object

    // -- PHP orders a Stringable object against a string as two strings --
    emitter.label_global("__rt_pcmp_object_string");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame
    emitter.instruction("sub rsp, 96");                                         // reserve both operand triples, two work slots and a guard record
    emitter.instruction("mov [rsp+0], rdi");                                    // save the left tag
    emitter.instruction("mov [rsp+8], rsi");                                    // save the left low word
    emitter.instruction("mov [rsp+16], rdx");                                   // save the left high word
    emitter.instruction("mov [rsp+24], rcx");                                   // save the right tag
    emitter.instruction("mov [rsp+32], r8");                                    // save the right low word
    emitter.instruction("mov [rsp+40], r9");                                    // save the right high word
    emitter.instruction("xor r11d, r11d");                                      // byte offset of the object operand: left by default
    emitter.instruction("cmp rdi, 6");                                          // is the left operand the object?
    emitter.instruction("je __rt_pcmp_object_string_probe");                    // convert the left operand
    emitter.instruction("mov r11d, 24");                                        // otherwise convert the right operand
    emitter.label("__rt_pcmp_object_string_probe");
    emitter.instruction("mov [rsp+48], r11");                                   // remember which operand is converted
    emitter.instruction("mov rax, [rsp+r11+8]");                                // rax = object pointer
    emitter.instruction("call __rt_object_stringable");                         // does it have __toString?
    emitter.instruction("test rax, rax");                                       // is the object Stringable?
    emitter.instruction("jz __rt_pcmp_object_string_plain");                    // an ordinary object keeps the object ordering
    emitter.instruction("mov r11, [rsp+48]");                                   // reload the object operand offset
    emitter.instruction("mov rdi, [rsp+r11+8]");                                // payload = object pointer
    emitter.instruction("mov rax, 6");                                          // box tag 6 = object
    emitter.instruction("xor esi, esi");                                        // objects have no high word
    emitter.instruction("call __rt_mixed_from_value");                          // box the object for the string cast
    emitter.instruction("mov [rsp+56], rax");                                   // keep the box across the cast
    emitter.instruction("mov [rsp+88], rax");                                   // the guard owns the box while __toString runs
    abi::emit_symbol_address(emitter, "r10", "__rt_exception_release_owned");
    emitter.instruction("mov [rsp+72], r10");                                   // release it if the conversion throws
    emitter.instruction("lea rdi, [rsp+64]");                                   // address the guard record
    emitter.instruction("xor esi, esi");                                        // publish it at the head of the unwind chain
    emitter.instruction("call __rt_exception_guard_owned");                     // guard the box
    emitter.instruction("mov rax, [rsp+56]");                                   // pass the box to the string cast
    emitter.instruction("call __rt_mixed_cast_string");                         // rax/rdx = owned __toString result
    emitter.instruction("mov r11, [rsp+48]");                                   // reload the object operand offset
    emitter.instruction("mov [rsp+r11+8], rax");                                // publish the string pointer
    emitter.instruction("mov [rsp+r11+16], rdx");                               // publish the string length
    emitter.instruction("lea rdi, [rsp+64]");                                   // address the guard record
    emitter.instruction("call __rt_exception_unguard_owned");                   // the box returns to normal release
    emitter.instruction("mov r11, [rsp+48]");                                   // reload the object operand offset
    emitter.instruction("mov QWORD PTR [rsp+r11], 1");                          // the operand is now a string
    emitter.instruction("mov rax, [rsp+56]");                                   // reload the temporary box
    emitter.instruction("call __rt_decref_mixed");                              // release it
    emitter.instruction("mov rdi, [rsp+0]");                                    // reload the left tag
    emitter.instruction("mov rsi, [rsp+8]");                                    // reload the left low word
    emitter.instruction("mov rdx, [rsp+16]");                                   // reload the left high word
    emitter.instruction("mov rcx, [rsp+24]");                                   // reload the right tag
    emitter.instruction("mov r8, [rsp+32]");                                    // reload the right low word
    emitter.instruction("mov r9, [rsp+40]");                                    // reload the right high word
    emitter.instruction("call __rt_php_compare");                               // order the two strings
    emitter.instruction("mov [rsp+56], rax");                                   // keep the ordering across the release
    emitter.instruction("mov r11, [rsp+48]");                                   // reload the converted operand offset
    emitter.instruction("mov rax, [rsp+r11+8]");                                // rax = owned string
    emitter.instruction("call __rt_heap_free_safe");                            // release the converted string
    emitter.instruction("mov rax, [rsp+56]");                                   // return the ordering
    emitter.instruction("xor edx, edx");                                        // string ordering is never unordered
    emitter.instruction("jmp __rt_pcmp_object_string_return");                  // leave the helper
    emitter.label("__rt_pcmp_object_string_plain");
    emitter.instruction("mov rdi, [rsp+0]");                                    // restore the left tag
    emitter.instruction("mov rsi, [rsp+8]");                                    // restore the left low word
    emitter.instruction("mov rdx, [rsp+16]");                                   // restore the left high word
    emitter.instruction("mov rcx, [rsp+24]");                                   // restore the right tag
    emitter.instruction("mov r8, [rsp+32]");                                    // restore the right low word
    emitter.instruction("mov r9, [rsp+40]");                                    // restore the right high word
    emitter.instruction("mov rsp, rbp");                                        // release the helper frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("jmp __rt_php_compare_values");                         // compare the object the ordinary way
    emitter.label("__rt_pcmp_object_string_return");
    emitter.instruction("mov rsp, rbp");                                        // release the helper frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // rax = ordering, rdx = unordered flag
}
