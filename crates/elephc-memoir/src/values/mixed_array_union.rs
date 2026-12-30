//! Purpose:
//! Owns the widened operand copies and result of a native boxed array union.
//!
//! Called from:
//! - The compiler runtime's Mixed arithmetic emitter.
//!
//! Key details:
//! - Selecting the PHP operator and the key rules remains in the caller.
//! - Copying and widening are performed on independent containers.
//! - The boxed result becomes the only remaining owner of the union.

use crate::{
    Arch, Emitter, ValueTag, cleanup::NativeOwnerRelease, emit_load_value_tag,
    frame_owners, heap_kind, layout::HASH_KIND,
};
use super::{array_header, mixed_boxing};

/// Retires the two widened operands, then transfers the completed union into an owned Mixed box.
pub fn emit_finish(emitter: &mut impl Emitter, left: usize, right: usize, union: usize) {
    let result = emitter.int_result_reg();
    frame_owners::emit_store_runtime_slot(emitter, result, union);
    frame_owners::emit_retire_runtime_slot(emitter, left, NativeOwnerRelease::Dynamic);
    frame_owners::emit_retire_runtime_slot(emitter, right, NativeOwnerRelease::Dynamic);
    mixed_boxing::emit_box_then_retire_frame_container(emitter, union, left, |emitter| {
        frame_owners::emit_load_runtime_slot(emitter, result, union);
        emitter.emit_call_label("__rt_heap_kind");
        match emitter.arch() {
            Arch::AArch64 => {
                heap_kind::emit_compare_kind(emitter, "x0", HASH_KIND);
                emit_load_value_tag(emitter, "x9", ValueTag::INDEXED_ARRAY);
                emit_load_value_tag(emitter, "x10", ValueTag::ASSOC_ARRAY);
                emitter.instruction("csel x0, x10, x9, eq");                    // use the tag of the resulting storage
                frame_owners::emit_load_runtime_slot(emitter, "x1", union);
                emitter.instruction("mov x2, xzr");                             // containers have no high payload word
            }
            Arch::X86_64 => {
                emit_load_value_tag(emitter, "r10", ValueTag::INDEXED_ARRAY);
                emit_load_value_tag(emitter, "r11", ValueTag::ASSOC_ARRAY);
                heap_kind::emit_compare_kind(emitter, "rax", HASH_KIND);
                emitter.instruction("cmove r10, r11");                          // use the tag of the resulting storage
                emitter.instruction("mov rax, r10");                            // pass the tag to the owning box constructor
                frame_owners::emit_load_runtime_slot(emitter, "rdi", union);
                emitter.instruction("xor rsi, rsi");                            // containers have no high payload word
            }
        }
        mixed_boxing::emit_prepared(emitter);
    });
}

/// Emits the helper that creates an independently owned, Mixed-valued operand copy.
pub fn emit_widen(emitter: &mut impl Emitter) {
    match emitter.arch() {
        Arch::AArch64 => emit_widen_aarch64(emitter),
        Arch::X86_64 => emit_widen_linux_x86_64(emitter),
    }
}

/// Emits `__rt_mixed_operator_widen` for ARM64: `x0` = an array or hash the caller only borrows;
/// returns in `x0` an owned shallow copy whose elements are boxed Mixed cells.
fn emit_widen_aarch64(emitter: &mut impl Emitter) {
    emitter.label_global("__rt_mixed_operator_widen");
    emitter.instruction("sub sp, sp, #32");                                     // reserve the source slot and frame linkage
    emitter.instruction("stp x29, x30, [sp, #16]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #16");                                    // establish a stable helper frame pointer
    emitter.instruction("str x0, [sp]");                                        // keep the borrowed source
    emitter.instruction("bl __rt_heap_kind");                                   // heap kind 3 is a hash
    heap_kind::emit_compare_kind(emitter, "x0", HASH_KIND);
    emitter.instruction("b.eq __rt_mixed_operator_widen_hash");                 // hashes widen through their own helpers
    emitter.instruction("ldr x0, [sp]");                                        // the borrowed indexed array
    emitter.instruction("bl __rt_array_clone_shallow");                         // an owned copy, so widening never writes the operand
    array_header::emit_load_value_type_tag(emitter, "x0", "x1");
    emitter.instruction("bl __rt_array_to_mixed");                              // box every element of the copy in place
    emitter.instruction("b __rt_mixed_operator_widen_done");                    // return the widened copy
    emitter.label("__rt_mixed_operator_widen_hash");
    emitter.instruction("ldr x0, [sp]");                                        // the borrowed hash
    emitter.instruction("bl __rt_hash_clone_shallow");                          // an owned copy, so widening never writes the operand
    emitter.instruction("bl __rt_hash_to_mixed");                               // box every entry of the copy
    emitter.label("__rt_mixed_operator_widen_done");
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #32");                                     // release the helper frame
    emitter.instruction("ret");                                                 // return the owned widened copy
}

/// Emits `__rt_mixed_operator_widen` for x86_64: `rax` = an array or hash the caller only borrows;
/// returns in `rax` an owned shallow copy whose elements are boxed Mixed cells.
fn emit_widen_linux_x86_64(emitter: &mut impl Emitter) {
    emitter.label_global("__rt_mixed_operator_widen");
    emitter.instruction("push rbp");                                            // save the caller frame pointer before nested runtime calls
    emitter.instruction("mov rbp, rsp");                                        // establish a stable helper frame pointer
    emitter.instruction("sub rsp, 16");                                         // reserve the source slot, keeping rsp aligned
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // keep the borrowed source
    emitter.instruction("call __rt_heap_kind");                                 // heap kind 3 is a hash
    heap_kind::emit_compare_kind(emitter, "rax", HASH_KIND);
    emitter.instruction("je __rt_mixed_operator_widen_hash_linux_x86_64");      // hashes widen through their own helpers
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // the borrowed indexed array
    emitter.instruction("call __rt_array_clone_shallow");                       // an owned copy, so widening never writes the operand
    array_header::emit_load_value_type_tag(emitter, "rax", "rsi");
    emitter.instruction("mov rdi, rax");                                        // the copy to widen
    emitter.instruction("call __rt_array_to_mixed");                            // box every element of the copy in place
    emitter.instruction("jmp __rt_mixed_operator_widen_done_linux_x86_64");     // return the widened copy
    emitter.label("__rt_mixed_operator_widen_hash_linux_x86_64");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // the borrowed hash
    emitter.instruction("call __rt_hash_clone_shallow");                        // an owned copy, so widening never writes the operand
    emitter.instruction("mov rdi, rax");                                        // the copy to widen
    emitter.instruction("call __rt_hash_to_mixed");                             // box every entry of the copy
    emitter.label("__rt_mixed_operator_widen_done_linux_x86_64");
    emitter.instruction("mov rsp, rbp");                                        // release the helper frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the owned widened copy
}
