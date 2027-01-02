//! Purpose:
//! Emits `__rt_property_hash_entry`, which finds or creates the dynamic property a reference is
//! taken of.
//!
//! Called from:
//! - Managed runtime emission; generated `load_prop_ref_cell` and `bind_property_ref_cell` code.
//!
//! Key details:
//! - PHP creates a missing property as null when a reference to it is taken.
//! - The hash is separated first: an array made from the object may share it.
//! - The returned address is the entry's value word, which `__rt_hash_entry_make_reference` and
//!   `__rt_hash_entry_bind_reference` take.

use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// Emits `__rt_property_hash_entry`.
///
/// Input: the address of the object's hash slot, then the property name (pointer, length).
/// Output: the integer result register holds the address of the entry's value.
pub(crate) fn emit_property_hash_entry(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: property_hash_entry ---");
    emitter.label_global("__rt_property_hash_entry");
    match emitter.target.arch {
        Arch::AArch64 => emit_aarch64(emitter),
        Arch::X86_64 => emit_x86_64(emitter),
    }
}

/// Emits the AArch64 body: the slot address at [sp], the name at [sp + 8] and [sp + 16].
fn emit_aarch64(emitter: &mut Emitter) {
    emitter.instruction("sub sp, sp, #48");                                     // reserve the input slots and the frame linkage
    emitter.instruction("stp x29, x30, [sp, #32]");                             // preserve the caller frame and return address
    emitter.instruction("add x29, sp, #32");                                    // establish the helper frame
    emitter.instruction("str x0, [sp]");                                        // keep the address of the hash slot
    emitter.instruction("stp x1, x2, [sp, #8]");                                // keep the property name
    // -- own the hash before an entry of it changes --
    emitter.instruction("ldr x0, [x0]");                                        // load the object's property hash
    emitter.instruction("cbz x0, __rt_property_hash_entry_create");             // an object without dynamic properties has none yet
    abi::emit_call_label(emitter, "__rt_hash_ensure_unique");
    emitter.instruction("ldr x9, [sp]");                                        // reload the address of the hash slot
    emitter.instruction("str x0, [x9]");                                        // publish the separated hash
    emitter.instruction("ldp x1, x2, [sp, #8]");                                // pass the property name
    abi::emit_call_label(emitter, "__rt_hash_get");
    emitter.instruction("cbnz x4, __rt_property_hash_entry_found");             // an existing property keeps its value
    // -- PHP creates the property as null --
    emitter.label("__rt_property_hash_entry_create");
    emitter.instruction("mov x0, #8");                                          // runtime tag 8 is null
    emitter.instruction("mov x1, #0");                                          // null carries no payload
    emitter.instruction("mov x2, #0");                                          // null carries no high payload word
    abi::emit_call_label(emitter, "__rt_mixed_from_value");
    emitter.instruction("mov x3, x0");                                          // the new property owns the boxed null
    emitter.instruction("ldr x0, [sp]");                                        // pass the address of the hash slot
    emitter.instruction("ldp x1, x2, [sp, #8]");                                // pass the property name
    abi::emit_call_label(emitter, "__rt_property_hash_set");
    emitter.instruction("ldr x0, [sp]");                                        // reload the address of the hash slot
    emitter.instruction("ldr x0, [x0]");                                        // load the hash the store published
    emitter.instruction("ldp x1, x2, [sp, #8]");                                // pass the property name
    abi::emit_call_label(emitter, "__rt_hash_get");
    emitter.label("__rt_property_hash_entry_found");
    emitter.instruction("add x0, x4, #24");                                     // address the value of the matching entry
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore the caller frame and return address
    emitter.instruction("add sp, sp, #48");                                     // release the helper frame
    abi::emit_return(emitter);
}

/// Emits the x86_64 body: the slot address at [rbp - 8], the name at [rbp - 16] and [rbp - 24].
fn emit_x86_64(emitter: &mut Emitter) {
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame
    emitter.instruction("sub rsp, 32");                                         // reserve the input slots
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // keep the address of the hash slot
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // keep the property name pointer
    emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                       // keep the property name length
    // -- own the hash before an entry of it changes --
    emitter.instruction("mov rdi, QWORD PTR [rdi]");                            // load the object's property hash
    emitter.instruction("test rdi, rdi");                                       // does the object have dynamic properties?
    emitter.instruction("je __rt_property_hash_entry_create");                  // it has none yet
    abi::emit_call_label(emitter, "__rt_hash_ensure_unique");
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the address of the hash slot
    emitter.instruction("mov QWORD PTR [r10], rax");                            // publish the separated hash
    emitter.instruction("mov rdi, rax");                                        // look the property up in it
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // pass the property name pointer
    emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                       // pass the property name length
    abi::emit_call_label(emitter, "__rt_hash_get");
    emitter.instruction("test r8, r8");                                         // does the property exist?
    emitter.instruction("jne __rt_property_hash_entry_found");                  // an existing property keeps its value
    // -- PHP creates the property as null --
    emitter.label("__rt_property_hash_entry_create");
    emitter.instruction("mov eax, 8");                                          // runtime tag 8 is null
    emitter.instruction("xor edi, edi");                                        // null carries no payload
    emitter.instruction("xor esi, esi");                                        // null carries no high payload word
    abi::emit_call_label(emitter, "__rt_mixed_from_value");
    emitter.instruction("mov rcx, rax");                                        // the new property owns the boxed null
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // pass the address of the hash slot
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // pass the property name pointer
    emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                       // pass the property name length
    abi::emit_call_label(emitter, "__rt_property_hash_set");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the address of the hash slot
    emitter.instruction("mov rdi, QWORD PTR [rdi]");                            // load the hash the store published
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // pass the property name pointer
    emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                       // pass the property name length
    abi::emit_call_label(emitter, "__rt_hash_get");
    emitter.label("__rt_property_hash_entry_found");
    emitter.instruction("lea rax, [r8 + 24]");                                  // address the value of the matching entry
    emitter.instruction("mov rsp, rbp");                                        // release the helper frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    abi::emit_return(emitter);
}
