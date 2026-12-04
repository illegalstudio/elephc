//! Purpose:
//! Consumes owned wrapper callback results once their native ABI has been boxed.
//!
//! Called from:
//! - Native wrapper stat, path stat, and stream configuration dispatch.
//!
//! Key details:
//! - Stat keeps the original box only for valid arrays and hashes.
//! - Boolean conversion retires the source through the shared unwind-safe owner frame.

use crate::{Arch, Emitter, ValueTag, values::{mixed_boxing, mixed_transfer}};

/// Converts an owned Mixed return to the wrapper stat array or boxed false.
pub fn emit_stat_result(emitter: &mut impl Emitter) {
    let result = emitter.int_result_reg();
    let equal = match emitter.arch() {
        Arch::AArch64 => "b.eq",
        Arch::X86_64 => "je",
    };
    let accepted = "__rt_box_wrapper_stat_accepted";
    let done = "__rt_box_wrapper_stat_done";
    emitter.label_global("__rt_box_wrapper_stat_result");
    emitter.emit_frame_prologue(16);
    emitter.emit_push_reg(result);
    emitter.emit_call_label("__rt_mixed_unbox");
    for tag in [ValueTag::INDEXED_ARRAY, ValueTag::ASSOC_ARRAY] {
        crate::emit_compare_value_tag(emitter, result, tag);
        emitter.instruction(&format!("{equal} {accepted}")); // keep a validated stat container
    }
    emitter.emit_pop_reg(result);
    mixed_transfer::emit_discard_owned_box(emitter);
    emitter.emit_load_int_immediate(result, 0);
    mixed_boxing::emit_scalar(emitter, ValueTag::BOOL);
    emitter.emit_jump(done);
    emitter.label(accepted);
    emitter.emit_pop_reg(result);
    emitter.label(done);
    emitter.emit_frame_restore(16);
    emitter.emit_return();
}

/// Converts an owned Mixed return to PHP truthiness and retires the box.
pub fn emit_owned_bool_result(emitter: &mut impl Emitter) {
    emitter.label_global("__rt_wrapper_owned_bool");
    emitter.emit_frame_prologue(16);
    mixed_transfer::emit_convert_owned_box(emitter, mixed_transfer::ResultShape::Word, |emitter| {
        emitter.emit_call_label("__rt_mixed_cast_bool");
    });
    emitter.emit_frame_restore(16);
    emitter.emit_return();
}

/// Retires a returned reference lease and leaves the empty result used for stat failure.
pub fn emit_discard_reference_result(emitter: &mut impl Emitter) {
    emitter.label_global(super::stream_tables::USER_WRAPPER_DISCARD_REFERENCE);
    emitter.emit_frame_prologue(16);
    emitter.emit_call_label("__rt_reference_cell_owner");
    emitter.emit_call_label("__rt_reference_cell_release");
    emitter.emit_load_int_immediate(emitter.int_result_reg(), 0);
    emitter.emit_frame_restore(16);
    emitter.emit_return();
}
