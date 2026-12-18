//! Purpose:
//! Converts an owned Mixed box while keeping the converted result alive through retirement.
//!
//! Called from:
//! - Callable and descriptor result adapters after compiler type selection.
//! - Runtime object-default materialization and exception publication.
//!
//! Key details:
//! - The source box is consumed exactly once after conversion and any required payload retain.
//! - Result shape restoration is target-aware and shared by scalar, float, string and pair ABIs.

use crate::{
    Arch, Emitter, FrameOffset, RecordOffset, activation_records::EXTENDED_BYTES,
    exception_state, frame_owners, gc_frame_slots, owner_records,
};

const SOURCE: usize = 0;
const CONVERTED: usize = 8;
const ACTIVATION: usize = 16;
const BYTES: usize = ACTIVATION + EXTENDED_BYTES;
const RESULT_SPILL: usize = 16;
const CONTEXT: owner_records::Context<'static> = owner_records::Context {
    head: exception_state::CALL_FRAME_CHAIN.symbol(),
    cleanup: "__rt_mixed_transfer_cleanup",
    visitor: "__rt_gc_mixed_transfer_owners",
};

/// Native result shape that must survive source-box retirement.
#[derive(Clone, Copy)]
pub enum ResultShape<'a> {
    /// One integer or pointer result word.
    Word,
    /// One transferred refcounted heap pointer.
    OwnedWord,
    /// One floating-point result word.
    Float,
    /// Canonical pointer/length string result.
    String,
    /// Two caller-selected integer result words.
    Pair(&'a str, &'a str),
}

/// Retires an owned Mixed box when the caller ignores its value.
pub fn emit_discard_owned_box(emitter: &mut impl Emitter) {
    emitter.emit_call_label("__rt_decref_mixed");
}

/// Copies the scalar triple from an owned numeric box into frame storage, then discards the box.
pub fn emit_unbox_owned_numeric_to_frame(emitter: &mut impl Emitter, tag: FrameOffset) {
    let result = emitter.int_result_reg();
    let low = super::mixed_unbox::payload_low_result_reg(emitter.arch());
    let high = super::mixed_unbox::payload_high_result_reg(emitter.arch());
    emitter.emit_push_reg(result);
    if emitter.arch() == Arch::X86_64 {
        emitter.emit_reg_move("rdi", result);
    }
    emitter.emit_call_label("__rt_mixed_unbox");
    emitter.store_at_offset(result, tag.bytes());
    emitter.store_at_offset(low, tag.bytes() - 8);
    emitter.store_at_offset(high, tag.bytes() - 16);
    emitter.emit_pop_reg(result);
    emit_discard_owned_box(emitter);
}

/// Casts and retires an owned callback result after preserving the integer.
pub fn emit_owned_callback_box_cast_to_int(emitter: &mut impl Emitter) {
    let result = emitter.int_result_reg();
    let argument = emitter.int_arg_reg_name(0);
    if result != argument {
        emitter.instruction(&format!("mov {argument}, {result}"));              // adapt the result to the runtime cast argument register
    }
    emitter.emit_push_reg(result);
    emitter.emit_push_reg(argument);
    emitter.emit_call_label("__rt_mixed_cast_int");
    emitter.emit_store_to_sp(result, RESULT_SPILL);
    emitter.emit_pop_reg(result);
    emit_discard_owned_box(emitter);
    emitter.emit_pop_reg(result);
}

/// Moves a private string result's byte owner into the uniform release argument.
pub fn emit_move_string_owner_to_result(emitter: &mut impl Emitter) {
    let (pointer, _) = emitter.string_result_regs();
    emitter.emit_reg_move(emitter.int_result_reg(), pointer);
}

/// Converts a borrowed Mixed cell and adopts owned cast bytes or persists a borrowed result.
pub fn emit_owned_mixed_string(emitter: &mut impl Emitter, owned: &str) {
    emitter.emit_call_label("__rt_mixed_cast_string");
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("cbnz x15, {owned}"));                 // adopt the cast's existing owner
        }
        Arch::X86_64 => {
            emitter.instruction("test r11d, r11d");                             // inspect the published string ownership bit
            emitter.instruction(&format!("jnz {owned}"));                       // transfer the existing owner without a second copy
        }
    }
    emitter.emit_call_label("__rt_str_persist");
    emitter.label(owned);
}

/// Copies a borrowed string payload or scalar formatting result exactly once before releasing its box.
pub fn emit_persist_owned_box_string(emitter: &mut impl Emitter, persist: &str) {
    let result = emitter.int_result_reg();
    emitter.emit_push_reg(result);
    emitter.emit_call_label("__rt_mixed_unbox");
    match emitter.arch() {
        Arch::AArch64 => {
            crate::emit_compare_value_tag(emitter, "x0", crate::ValueTag::STRING); // existing strings borrow the payload held by the saved Mixed owner
            emitter.instruction(&format!("b.eq {persist}"));                    // avoid the string cast's extra owned copy
        }
        Arch::X86_64 => {
            crate::emit_compare_value_tag(emitter, "rax", crate::ValueTag::STRING);                                  // identify an existing string before replacing the tag register
            emitter.instruction("mov rax, rdi");                                // adapt the borrowed string payload to the string-result ABI
            emitter.instruction(&format!("je {persist}"));                      // avoid allocating a string copy that persistence would duplicate
        }
    }
    emitter.emit_load_temporary_stack_slot(result, 0);
    emitter.emit_call_label("__rt_mixed_cast_string");
    emitter.label(persist);
    emitter.emit_call_label("__rt_str_persist");
    emit_retire_stacked_owned_box_preserving_result(emitter, ResultShape::String);
}

/// Detaches one refcounted low payload from an owned Mixed box and consumes the box.
pub fn emit_detach_owned_refcounted_payload(emitter: &mut impl Emitter) {
    emit_convert_owned_box(emitter, ResultShape::OwnedWord, |emitter| {
        emitter.emit_call_label("__rt_mixed_unbox");
        let payload = super::mixed_unbox::payload_low_result_reg(emitter.arch());
        let result = emitter.int_result_reg();
        emitter.emit_reg_move(result, payload);
        emitter.emit_push_reg(result);
        emitter.emit_call_label("__rt_incref");
        emitter.emit_pop_reg(result);
    });
}

/// Protects both the input box and any converted owner until the result transfers.
pub fn emit_convert_owned_box<E: Emitter>(
    emitter: &mut E,
    shape: ResultShape<'_>,
    convert: impl FnOnce(&mut E),
) {
    let source = emitter.int_result_reg();
    let stack = if emitter.arch() == Arch::AArch64 { "sp" } else { "rsp" };
    let address = emitter.tertiary_scratch_reg();
    emitter.emit_reserve_temporary_stack(BYTES);
    emitter.emit_store_to_sp(source, SOURCE);
    emitter.emit_store_zero_to_address(stack, CONVERTED);
    emitter.emit_temporary_stack_address(address, SOURCE);
    owner_records::publish_stack(emitter, address, ACTIVATION, CONTEXT);
    convert(emitter);
    match shape {
        ResultShape::OwnedWord => emitter.emit_store_to_sp(source, CONVERTED),
        ResultShape::String => {
            let (pointer, _) = emitter.string_result_regs();
            emitter.emit_store_to_sp(pointer, CONVERTED);
        }
        _ => {}
    }
    emit_push_result(emitter, shape);
    frame_owners::emit_take_stack(emitter, RecordOffset::new(SOURCE + RESULT_SPILL));
    emitter.emit_call_label("__rt_decref_mixed");
    let record = emitter.secondary_scratch_reg();
    emitter.emit_temporary_stack_address(record, ACTIVATION + RESULT_SPILL);
    owner_records::unlink_record(emitter, CONTEXT.head);
    emit_restore_result(emitter, shape);
    emitter.emit_release_temporary_stack(BYTES);
}

/// Emits the unwinder and collector entry points for owned box conversions.
pub fn emit_conversion_callbacks(emitter: &mut impl Emitter) {
    frame_owners::emit_addressed_unwind_cleanup(
        emitter, CONTEXT.cleanup,
        &[(CONVERTED, "__rt_decref_any"), (SOURCE, "__rt_decref_mixed")],
    );
    gc_frame_slots::emit_native_frame_owners(emitter, CONTEXT.visitor, &[SOURCE, CONVERTED]);
}

/// Retires the owned Mixed box in the caller's top stack slot while preserving a result.
///
/// The spill preserves the result registers. Any heap owner must already be reachable or
/// otherwise safe across retirement, since the spill is not a collector root.
pub fn emit_retire_stacked_owned_box_preserving_result<E: Emitter>(
    emitter: &mut E,
    shape: ResultShape<'_>,
) {
    emit_retire_stacked_box_and_release(emitter, shape, RESULT_SPILL);
}

/// Retains a result word borrowed from the stacked box, then retires the box.
pub fn emit_retain_result_and_retire_stacked_box(emitter: &mut impl Emitter) {
    emitter.emit_call_label("__rt_incref");
    emit_retire_stacked_owned_box_preserving_result(emitter, ResultShape::OwnedWord);
}

/// Publishes a replacement box at the saved destination before releasing its previous owner.
///
/// The previous box occupies the top stack slot, followed by its destination address.
pub fn emit_publish_stacked_box_replacement(emitter: &mut impl Emitter, address: &str) {
    let result = emitter.int_result_reg();
    emitter.emit_load_temporary_stack_slot(address, RESULT_SPILL);
    emitter.emit_store_to_address(result, address, 0);
    emit_retire_stacked_box_and_release(emitter, ResultShape::OwnedWord, 2 * RESULT_SPILL);
}

/// Spills the result while retiring the old box, then discards the caller's saved slots.
fn emit_retire_stacked_box_and_release(
    emitter: &mut impl Emitter,
    shape: ResultShape<'_>,
    stacked_bytes: usize,
) {
    emit_push_result(emitter, shape);
    let source = emitter.int_result_reg();
    emitter.emit_load_temporary_stack_slot(source, RESULT_SPILL);
    emitter.emit_call_label("__rt_decref_mixed");
    emit_restore_result(emitter, shape);
    emitter.emit_release_temporary_stack(stacked_bytes);
}

/// Retires the owned Mixed box in the caller's top stack slot and returns native null.
pub fn emit_retire_stacked_owned_box_to_null(emitter: &mut impl Emitter) {
    let result = emitter.int_result_reg();
    emitter.emit_pop_reg(result);
    emitter.emit_call_label("__rt_decref_mixed");
    emitter.emit_load_int_immediate(result, 0);
}

/// Pushes one result using the stack representation selected by its ABI shape.
pub(crate) fn emit_push_result(emitter: &mut impl Emitter, shape: ResultShape<'_>) {
    match shape {
        ResultShape::Word | ResultShape::OwnedWord => {
            let result = emitter.int_result_reg();
            emitter.emit_push_reg(result);
        }
        ResultShape::Float => {
            let result = emitter.float_result_reg();
            emitter.emit_push_float_reg(result);
        }
        ResultShape::String => {
            let (pointer, length) = emitter.string_result_regs();
            emitter.emit_push_reg_pair(pointer, length);
        }
        ResultShape::Pair(low, high) => emitter.emit_push_reg_pair(low, high),
    }
}

/// Restores one result from the stack representation selected by its ABI shape.
pub(crate) fn emit_restore_result(emitter: &mut impl Emitter, shape: ResultShape<'_>) {
    match shape {
        ResultShape::Word | ResultShape::OwnedWord => {
            let result = emitter.int_result_reg();
            emitter.emit_pop_reg(result);
        }
        ResultShape::Float => {
            let result = emitter.float_result_reg();
            emitter.emit_pop_float_reg(result);
        }
        ResultShape::String => {
            let (pointer, length) = emitter.string_result_regs();
            emitter.emit_pop_reg_pair(pointer, length);
        }
        ResultShape::Pair(low, high) => emitter.emit_pop_reg_pair(low, high),
    }
}
