//! Purpose:
//! Emits the eval bridge that points a dynamic property at another reference cell.
//!
//! Called from:
//! - `super::emit_eval_property_helpers()`; Magician uses it for `$object->name = &$value`.
//!
//! Key details:
//! - An ordinary property write goes through a reference the slot already holds, so rebinding
//!   replaces the slot's boxed cell. The entry stays where it is, which keeps property order.
//! - The hash is made unique first; the slot takes its own owner of the new cell.
//! - The displaced cell is returned, not released: its destructor may throw, and Rust releases it
//!   through the boundary that keeps native jumps below the interpreter's frames.

use super::*;

/// Emits `__elephc_eval_value_dynamic_property_rebind(Mixed*, name, len, Mixed* cell) -> Mixed*`.
pub(super) fn emit_dynamic_property_rebind_helper(module: &Module, emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- eval bridge: dynamic property reference rebinding ---");
    label_c_global(module, emitter, "__elephc_eval_value_dynamic_property_rebind");
    match module.target.arch {
        Arch::AArch64 => emit_aarch64(emitter),
        Arch::X86_64 => emit_x86_64(emitter),
    }
}

/// Emits the ARM64 body; it returns the displaced cell, or zero when the object has no boxed entry of that name.
fn emit_aarch64(emitter: &mut Emitter) {
    let miss = "__elephc_eval_value_dynamic_property_rebind_miss";
    let done = "__elephc_eval_value_dynamic_property_rebind_done";
    emitter.instruction("sub sp, sp, #64");                                     // reserve helper state and frame metadata
    emitter.instruction("stp x29, x30, [sp, #48]");                             // preserve the Rust caller frame
    emitter.instruction("add x29, sp, #48");                                    // establish a stable helper frame pointer
    emitter.instruction("stp x1, x2, [sp, #0]");                                // preserve the property name and its length
    emitter.instruction("str x3, [sp, #16]");                                   // preserve the borrowed replacement cell
    emitter.instruction(&format!("cbz x0, {miss}"));                            // a null boxed receiver owns no entry
    emitter.instruction("bl __rt_mixed_unbox");                                 // expose the receiver tag and object payload
    emitter.instruction("cmp x0, #6");                                          // runtime tag 6 identifies an object
    emitter.instruction(&format!("b.ne {miss}"));                               // other values own no entry
    emitter.instruction("mov x0, x1");                                          // pass the native object
    abi::emit_call_label(emitter, dynamic_properties::SLOT_HELPER);
    emitter.instruction(&format!("cbz x0, {miss}"));                            // the layout has no property hash
    emitter.instruction("str x0, [sp, #24]");                                   // preserve the hash-slot address
    emitter.instruction("ldr x0, [x0]");                                        // load the current property hash
    emitter.instruction(&format!("cbz x0, {miss}"));                            // no hash was allocated yet
    abi::emit_call_label(emitter, "__rt_hash_ensure_unique");
    emitter.instruction("ldr x9, [sp, #24]");                                   // recover the hash-slot address
    emitter.instruction("str x0, [x9]");                                        // publish the hash this object alone owns
    emitter.instruction("ldp x1, x2, [sp, #0]");                                // recover the property name
    abi::emit_call_label(emitter, "__rt_hash_get");
    emitter.instruction(&format!("cbz x4, {miss}"));                            // the property does not exist
    emitter.instruction("ldr x9, [x4, #40]");                                   // read the entry's own value tag
    emitter.instruction("cmp x9, #7");                                          // only a boxed cell can be exchanged
    emitter.instruction(&format!("b.ne {miss}"));                               // leave other entry shapes untouched
    emitter.instruction("str x4, [sp, #32]");                                   // preserve the entry address
    emitter.instruction("ldr x0, [sp, #16]");                                   // acquire the slot's owner of the new cell
    abi::emit_call_label(emitter, "__rt_incref");
    emitter.instruction("ldr x4, [sp, #32]");                                   // recover the entry address
    emitter.instruction("ldr x0, [x4, #24]");                                   // take the displaced cell
    emitter.instruction("ldr x9, [sp, #16]");                                   // recover the new cell
    emitter.instruction("str x9, [x4, #24]");                                   // publish it and hand the displaced owner to Rust
    emitter.instruction(&format!("b {done}"));                                  // join the epilogue
    emitter.label(miss);
    emitter.instruction("mov x0, xzr");                                         // report that nothing changed
    emitter.label(done);
    emitter.instruction("ldp x29, x30, [sp, #48]");                             // restore the Rust caller frame
    emitter.instruction("add sp, sp, #64");                                     // release the helper frame
    emitter.instruction("ret");                                                 // return the outcome to Rust
}

/// Emits the x86_64 body; it returns the displaced cell, or zero when the object has no boxed entry of that name.
fn emit_x86_64(emitter: &mut Emitter) {
    let miss = "__elephc_eval_value_dynamic_property_rebind_miss_x";
    let done = "__elephc_eval_value_dynamic_property_rebind_done_x";
    emitter.instruction("push rbp");                                            // preserve the Rust caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish a stable helper frame pointer
    emitter.instruction("sub rsp, 48");                                         // reserve aligned spill slots
    emitter.instruction("mov QWORD PTR [rbp - 8], rsi");                        // preserve the property name
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // preserve the name length
    emitter.instruction("mov QWORD PTR [rbp - 24], rcx");                       // preserve the borrowed replacement cell
    emitter.instruction("test rdi, rdi");                                       // check for a null boxed receiver
    emitter.instruction(&format!("jz {miss}"));                                 // it owns no entry
    emitter.instruction("mov rax, rdi");                                        // pass the receiver to mixed-unbox
    emitter.instruction("call __rt_mixed_unbox");                               // expose the receiver tag and object payload
    emitter.instruction("cmp rax, 6");                                          // runtime tag 6 identifies an object
    emitter.instruction(&format!("jne {miss}"));                                // other values own no entry
    abi::emit_call_label(emitter, dynamic_properties::SLOT_HELPER);
    emitter.instruction("test rax, rax");                                       // inspect the hash-slot address
    emitter.instruction(&format!("jz {miss}"));                                 // the layout has no property hash
    emitter.instruction("mov QWORD PTR [rbp - 32], rax");                       // preserve the hash-slot address
    emitter.instruction("mov rdi, QWORD PTR [rax]");                            // load the current property hash
    emitter.instruction("test rdi, rdi");                                       // was a hash allocated?
    emitter.instruction(&format!("jz {miss}"));                                 // no property exists yet
    abi::emit_call_label(emitter, "__rt_hash_ensure_unique");
    emitter.instruction("mov r10, QWORD PTR [rbp - 32]");                       // recover the hash-slot address
    emitter.instruction("mov QWORD PTR [r10], rax");                            // publish the hash this object alone owns
    emitter.instruction("mov rdi, rax");                                        // look the property up in that hash
    emitter.instruction("mov rsi, QWORD PTR [rbp - 8]");                        // recover the property name
    emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                       // recover the name length
    abi::emit_call_label(emitter, "__rt_hash_get");
    emitter.instruction("test r8, r8");                                         // was the entry found?
    emitter.instruction(&format!("jz {miss}"));                                 // the property does not exist
    emitter.instruction("cmp QWORD PTR [r8 + 40], 7");                          // only a boxed cell can be exchanged
    emitter.instruction(&format!("jne {miss}"));                                // leave other entry shapes untouched
    emitter.instruction("mov QWORD PTR [rbp - 40], r8");                        // preserve the entry address
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // acquire the slot's owner of the new cell
    abi::emit_call_label(emitter, "__rt_incref");
    emitter.instruction("mov r8, QWORD PTR [rbp - 40]");                        // recover the entry address
    emitter.instruction("mov rax, QWORD PTR [r8 + 24]");                        // take the displaced cell
    emitter.instruction("mov r10, QWORD PTR [rbp - 24]");                       // recover the new cell
    emitter.instruction("mov QWORD PTR [r8 + 24], r10");                        // publish it and hand the displaced owner to Rust
    emitter.instruction(&format!("jmp {done}"));                                // join the epilogue
    emitter.label(miss);
    emitter.instruction("xor eax, eax");                                        // report that nothing changed
    emitter.label(done);
    emitter.instruction("leave");                                               // release spills and restore the caller frame
    emitter.instruction("ret");                                                 // return the outcome to Rust
}
