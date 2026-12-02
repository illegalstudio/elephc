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

use crate::Emitter;

/// Native result shape that must survive source-box retirement.
#[derive(Clone, Copy)]
pub enum ResultShape<'a> {
    /// One integer or pointer result word.
    Word,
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

/// Detaches one refcounted low payload from an owned Mixed box and consumes the box.
pub fn emit_detach_owned_refcounted_payload(emitter: &mut impl Emitter) {
    emit_convert_owned_box(emitter, ResultShape::Word, |emitter| {
        emitter.emit_call_label("__rt_mixed_unbox");
        let payload = super::mixed_unbox::payload_low_result_reg(emitter.arch());
        let result = emitter.int_result_reg();
        emitter.emit_reg_move(result, payload);
        emitter.emit_push_reg(result);
        emitter.emit_call_label("__rt_incref");
        emitter.emit_pop_reg(result);
    });
}

/// Runs a conversion, retires the input Mixed box, then restores the converted result.
pub fn emit_convert_owned_box<E: Emitter>(
    emitter: &mut E,
    shape: ResultShape<'_>,
    convert: impl FnOnce(&mut E),
) {
    let source = emitter.int_result_reg();
    emitter.emit_push_reg(source);
    convert(emitter);
    match shape {
        ResultShape::Word => emitter.emit_push_reg(source),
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
    emitter.emit_load_temporary_stack_slot(source, 16);
    emitter.emit_call_label("__rt_decref_mixed");
    match shape {
        ResultShape::Word => emitter.emit_pop_reg(source),
        ResultShape::Float => {
            let result = emitter.float_result_reg();
            emitter.emit_pop_float_reg(result);
        }
        ResultShape::String => {
            let (pointer, length) = emitter.string_result_regs();
            emitter.emit_load_temporary_stack_slot(pointer, 0);
            emitter.emit_load_temporary_stack_slot(length, 8);
            emitter.emit_release_temporary_stack(16);
        }
        ResultShape::Pair(low, high) => {
            emitter.emit_load_temporary_stack_slot(low, 0);
            emitter.emit_load_temporary_stack_slot(high, 8);
            emitter.emit_release_temporary_stack(16);
        }
    }
    emitter.emit_release_temporary_stack(16);
}

/// Retires the owned Mixed box in the caller's top stack slot while preserving a result.
pub fn emit_retire_stacked_owned_box_preserving_result<E: Emitter>(
    emitter: &mut E,
    shape: ResultShape<'_>,
) {
    emit_push_result(emitter, shape);
    let source = emitter.int_result_reg();
    emitter.emit_load_temporary_stack_slot(source, 16);
    emitter.emit_call_label("__rt_decref_mixed");
    emit_restore_result(emitter, shape);
    emitter.emit_release_temporary_stack(16);
}

/// Retires the owned Mixed box in the caller's top stack slot and returns native null.
pub fn emit_retire_stacked_owned_box_to_null(emitter: &mut impl Emitter) {
    let result = emitter.int_result_reg();
    emitter.emit_pop_reg(result);
    emitter.emit_call_label("__rt_decref_mixed");
    emitter.emit_load_int_immediate(result, 0);
}

/// Pushes one result using the stack representation selected by its ABI shape.
fn emit_push_result(emitter: &mut impl Emitter, shape: ResultShape<'_>) {
    match shape {
        ResultShape::Word => {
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
fn emit_restore_result(emitter: &mut impl Emitter, shape: ResultShape<'_>) {
    match shape {
        ResultShape::Word => {
            let result = emitter.int_result_reg();
            emitter.emit_pop_reg(result);
        }
        ResultShape::Float => {
            let result = emitter.float_result_reg();
            emitter.emit_pop_float_reg(result);
        }
        ResultShape::String => {
            let (pointer, length) = emitter.string_result_regs();
            emitter.emit_load_temporary_stack_slot(pointer, 0);
            emitter.emit_load_temporary_stack_slot(length, 8);
            emitter.emit_release_temporary_stack(16);
        }
        ResultShape::Pair(low, high) => {
            emitter.emit_load_temporary_stack_slot(low, 0);
            emitter.emit_load_temporary_stack_slot(high, 8);
            emitter.emit_release_temporary_stack(16);
        }
    }
}
