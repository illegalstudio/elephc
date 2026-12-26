//! Purpose:
//! Emits the eval bridge that points a declared instance property at another reference cell.
//!
//! Called from:
//! - `super::emit_eval_property_helpers()`; Magician uses it for `$object->name = &$value`.
//!
//! Key details:
//! - The slot gets a new cell holding eval's persistent reference wrapper, so both sides share it.
//!   A typed property's cell keeps the declared type of the one it replaces and records itself
//!   as one of that reference's sources.
//! - The displaced value is returned with its own owner, not released here: its destructor may
//!   throw, and Rust releases it through the boundary that keeps native jumps below its frames.

use super::*;
use crate::codegen_support::runtime::property_ref_cells::emit_cell_allocation_like;
use crate::codegen_support::runtime::reference_cells::payload_tag;

/// Emits `__elephc_eval_value_property_rebind_declared(obj, name, len, scope, scope_len, cell)`.
///
/// Returns zero when no bindable property was found, one when nothing is left to release, and
/// the displaced boxed value otherwise.
pub(super) fn emit(module: &Module, emitter: &mut Emitter, data: &mut DataSection, slots: &[EvalPropertySlot]) {
    let slots = slots.iter().filter(|slot| reference_getter::eligible(module, slot)).cloned().collect::<Vec<_>>();
    let fail = "__elephc_eval_property_bind_fail";
    let done = "__elephc_eval_property_bind_done";
    emitter.blank();
    label_c_global(module, emitter, "__elephc_eval_value_property_rebind_declared");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("sub sp, sp, #80");                             // reserve the ordinary scoped-getter frame layout
            emitter.instruction("stp x29, x30, [sp, #64]");                     // preserve the C caller across lookup and binding
            emitter.instruction("add x29, sp, #64");                            // expose the ordinary getter's frame offsets
            emitter.instruction("str x1, [sp]");                                // retain the requested property-name pointer
            emitter.instruction("str x2, [sp, #8]");                            // retain the requested property-name length
            emitter.instruction("str x0, [sp, #24]");                           // preserve the boxed receiver for visibility probes
            emitter.instruction("str x3, [sp, #32]");                           // retain the active lexical class-scope pointer
            emitter.instruction("str x4, [sp, #40]");                           // retain the active lexical class-scope length
            emitter.instruction("str x5, [sp, #48]");                           // retain the borrowed replacement wrapper
            abi::emit_branch_if_int_result_zero(emitter, fail);
            abi::emit_call_label(emitter, "__rt_mixed_unbox");
            emitter.instruction("cmp x0, #6");                                  // only an object can own native property storage
            emitter.instruction(&format!("b.ne {fail}"));                       // decline unsupported receiver shapes
            emitter.instruction("str x1, [sp, #16]");                           // preserve the physical object for the selected body
            emitter.instruction("ldr x9, [x1]");                                // dispatch by the receiver's actual class identifier
            emit_aarch64_property_dispatch(module, emitter, data, &slots, "bindref", fail);
        }
        Arch::X86_64 => {
            emitter.instruction("push rbp");                                    // preserve the C caller and align nested calls
            emitter.instruction("mov rbp, rsp");                                // establish the ordinary scoped-getter frame layout
            emitter.instruction("sub rsp, 64");                                 // reserve lookup spills and the replacement wrapper
            emitter.instruction("mov QWORD PTR [rbp - 8], rsi");                // retain the requested property-name pointer
            emitter.instruction("mov QWORD PTR [rbp - 16], rdx");               // retain the requested property-name length
            emitter.instruction("mov QWORD PTR [rbp - 32], rdi");               // preserve the boxed receiver for visibility probes
            emitter.instruction("mov QWORD PTR [rbp - 40], rcx");               // retain the active lexical class-scope pointer
            emitter.instruction("mov QWORD PTR [rbp - 48], r8");                // retain the active lexical class-scope length
            emitter.instruction("mov QWORD PTR [rbp - 56], r9");                // retain the borrowed replacement wrapper
            emitter.instruction("mov rax, rdi");                                // adapt the boxed receiver to the internal runtime ABI
            abi::emit_branch_if_int_result_zero(emitter, fail);
            abi::emit_call_label(emitter, "__rt_mixed_unbox");
            emitter.instruction("cmp rax, 6");                                  // only an object can own native property storage
            emitter.instruction(&format!("jne {fail}"));                        // decline unsupported receiver shapes
            emitter.instruction("mov QWORD PTR [rbp - 24], rdi");               // preserve the physical object for the selected body
            emitter.instruction("mov r11, QWORD PTR [rdi]");                    // dispatch by the receiver's actual class identifier
            emit_x86_64_property_dispatch(module, emitter, data, &slots, "bindref", fail);
        }
    }
    abi::emit_jump(emitter, fail);
    for slot in &slots {
        emitter.label(&slot_body_label(module, slot, "bindref"));
        emit_slot_body(emitter, slot, done);
    }
    emitter.label(fail);
    abi::emit_load_int_immediate(emitter, abi::int_result_reg(emitter), 0);
    emitter.label(done);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("ldp x29, x30, [sp, #64]");                     // restore the C caller's frame and return address
            emitter.instruction("add sp, sp, #80");                             // discard the lookup spills
        }
        Arch::X86_64 => { emitter.instruction("leave"); }                       // discard spills and restore the C caller's frame pointer
    }
    abi::emit_return(emitter);
}

/// Replaces one slot's cell; the class dispatch already proved the receiver and visibility.
fn emit_slot_body(emitter: &mut Emitter, slot: &EvalPropertySlot, done: &str) {
    let target = emitter.target;
    // Offsets below the frame pointer: the object, the wrapper and three scratch spills.
    let (object, wrapper) = if target.arch == Arch::AArch64 { (48, 16) } else { (24, 56) };
    let (old_cell, new_cell, previous) = if target.arch == Arch::AArch64 { (8, 64, 56) } else { (8, 16, 40) };
    let result = abi::int_result_reg(emitter);
    let scratch = abi::secondary_scratch_reg(emitter);
    let marker = abi::tertiary_scratch_reg(emitter);
    abi::load_at_offset(emitter, result, object);
    abi::emit_load_from_address(emitter, result, result, slot.offset);
    abi::store_at_offset(emitter, result, old_cell);
    abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(target, 0), payload_tag(&PhpType::Mixed));
    let labels = format!("__elephc_eval_property_bind_{}_{}", slot.class_id, slot.offset);
    emit_cell_allocation_like(emitter, old_cell, &labels);
    abi::store_at_offset(emitter, result, new_cell);
    abi::load_at_offset(emitter, result, wrapper);
    abi::emit_incref_if_refcounted(emitter, &PhpType::Mixed);
    abi::load_at_offset(emitter, scratch, new_cell);
    abi::load_at_offset(emitter, marker, wrapper);
    abi::emit_store_to_address(emitter, marker, scratch, 0);
    abi::emit_store_zero_to_address(emitter, scratch, 8);
    for (index, offset) in [old_cell, object, new_cell, object].into_iter().enumerate() {
        abi::load_at_offset(emitter, abi::int_arg_reg_name(target, index), offset);
    }
    abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(target, 4), slot.offset as i64);
    abi::emit_call_label(emitter, "__rt_reference_source_transfer");
    // Keep the displaced value alive past the cell, so no destructor runs under this frame.
    let empty = format!("__elephc_eval_property_bind_empty_{}_{}", slot.class_id, slot.offset);
    let kept = format!("__elephc_eval_property_bind_kept_{}_{}", slot.class_id, slot.offset);
    abi::load_at_offset(emitter, result, old_cell);
    abi::emit_load_from_address(emitter, result, result, 0);
    abi::emit_load_int_immediate(emitter, marker, UNINITIALIZED_TYPED_PROPERTY_SENTINEL);
    abi::emit_branch_if_int_result_zero(emitter, &empty);
    match target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("cmp {result}, {marker}"));            // an uninitialized property holds no value
            emitter.instruction(&format!("b.eq {empty}"));                      // leave the sentinel without an owner
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp {result}, {marker}"));            // an uninitialized property holds no value
            emitter.instruction(&format!("je {empty}"));                        // leave the sentinel without an owner
        }
    }
    abi::store_at_offset(emitter, result, previous);
    abi::emit_incref_if_refcounted(emitter, &PhpType::Mixed);
    abi::emit_jump(emitter, &kept);
    emitter.label(&empty);
    abi::emit_load_int_immediate(emitter, result, 1);
    abi::store_at_offset(emitter, result, previous);
    emitter.label(&kept);
    abi::load_at_offset(emitter, scratch, object);
    abi::load_at_offset(emitter, result, new_cell);
    abi::emit_store_to_address(emitter, result, scratch, slot.offset);
    abi::emit_store_zero_to_address(emitter, scratch, slot.offset + 8);
    abi::load_at_offset(emitter, result, old_cell);
    abi::emit_call_label(emitter, "__rt_reference_cell_release");
    abi::load_at_offset(emitter, result, previous);
    abi::emit_jump(emitter, done);
}
