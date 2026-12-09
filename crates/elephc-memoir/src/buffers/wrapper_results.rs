//! Purpose:
//! Consumes owned wrapper callback results once their native ABI has been boxed.
//!
//! Called from:
//! - Native wrapper stat, path stat, stream selection, and stream configuration dispatch.
//!
//! Key details:
//! - Stat keeps the original box only for valid arrays and hashes.
//! - Boolean conversion retires the source through the shared unwind-safe owner frame.

use crate::{Arch, Emitter, ValueTag, values::{mixed_boxing, mixed_transfer}};
use super::stream_tables::{self, StreamClassTable, UserWrapperMethod};

/// Resolves a descriptor through the typed stream-cast vtable and consumes its result.
pub fn emit_user_wrapper_stream_cast(emitter: &mut impl Emitter) {
    const FRAME: usize = 32;
    const RESULT_TAG: usize = 8;
    const MISSING: &str = "__rt_uwcast_missing";
    const PASSTHROUGH: &str = "__rt_uwcast_passthrough";
    const DONE: &str = "__rt_uwcast_done";
    let (class_id, method) = match emitter.arch() {
        Arch::AArch64 => ("x10", "x11"),
        Arch::X86_64 => ("r10", "r11"),
    };
    let result = emitter.int_result_reg();
    let receiver = emitter.int_arg_reg_name(0);
    emitter.label_global("__rt_user_wrapper_stream_cast");
    emitter.emit_frame_prologue(FRAME);
    stream_tables::emit_branch_if_not_wrapper_fd(emitter, receiver, PASSTHROUGH);
    stream_tables::emit_borrow_wrapper_owner(emitter, MISSING);
    crate::values::object_storage::emit_load_class_id(emitter, class_id, receiver);
    StreamClassTable::WrapperMethods.emit_load(emitter, method, class_id);
    emitter.emit_branch_if_zero_wide(method, MISSING);
    stream_tables::emit_load_user_wrapper_cast_result_tag(emitter, class_id, method);
    emitter.store_at_offset(class_id, RESULT_TAG);
    stream_tables::emit_load_user_wrapper_method(emitter, method, method, UserWrapperMethod::StreamCast);
    emitter.emit_branch_if_zero_wide(method, MISSING);
    emitter.emit_call_reg(method);
    emitter.load_at_offset(class_id, RESULT_TAG);
    emit_consume_select_cast_result(emitter, class_id, MISSING, DONE);

    emitter.label(PASSTHROUGH);
    emitter.emit_reg_move(result, receiver);
    emitter.emit_jump(DONE);
    emitter.label(MISSING);
    emitter.emit_load_int_immediate(result, -1);
    emitter.label(DONE);
    emitter.emit_frame_restore(FRAME);
    emitter.emit_return();
}

/// Converts integer and stream returns to descriptors and retires every owned return shape.
fn emit_consume_select_cast_result(
    emitter: &mut impl Emitter, tag: &str, missing: &str, done: &str,
) {
    const RAW: &str = "__rt_uwcast_raw";
    const MIXED: &str = "__rt_uwcast_mixed";
    const STRING: &str = "__rt_uwcast_string";
    const CALLABLE: &str = "__rt_uwcast_callable";
    const CONTAINER: &str = "__rt_uwcast_container";
    const BOXED_FD: &str = "__rt_uwcast_boxed_fd";
    const RETIRE_BOX: &str = "__rt_uwcast_retire_box";
    let result = emitter.int_result_reg();
    for (value, label) in [
        (ValueTag::INT, RAW), (ValueTag::RESOURCE, RAW), (ValueTag::MIXED, MIXED),
        (ValueTag::STRING, STRING), (ValueTag::CALLABLE, CALLABLE),
        (ValueTag::INDEXED_ARRAY, CONTAINER), (ValueTag::ASSOC_ARRAY, CONTAINER),
        (ValueTag::OBJECT, CONTAINER),
    ] {
        crate::emit_compare_value_tag(emitter, tag, value);
        emitter.emit_branch_if_equal_wide(label);
    }
    emitter.emit_jump(missing);
    emitter.label(STRING);
    mixed_transfer::emit_move_string_owner_to_result(emitter);
    emitter.emit_call_label("__rt_heap_free_safe");
    emitter.emit_jump(missing);
    for (label, release) in [
        (CALLABLE, "__rt_callable_descriptor_release"),
        (CONTAINER, "__rt_decref_any"),
    ] {
        emitter.label(label);
        emitter.emit_call_label(release);
        emitter.emit_jump(missing);
    }
    emitter.label(RAW);
    emitter.emit_branch_if_zero_wide(result, missing);
    emitter.emit_jump(done);
    emitter.label(MIXED);
    emitter.emit_branch_if_zero_wide(result, missing);
    emitter.emit_push_reg(result);
    crate::layout::emit_load_mixed_tag(emitter, tag, result);
    for value in [ValueTag::INT, ValueTag::RESOURCE] {
        crate::emit_compare_value_tag(emitter, tag, value);
        emitter.emit_branch_if_equal_wide(BOXED_FD);
    }
    emitter.emit_load_int_immediate(result, -1);
    emitter.emit_jump(RETIRE_BOX);
    emitter.label(BOXED_FD);
    crate::layout::emit_load_mixed_low(emitter, result, result);
    emitter.label(RETIRE_BOX);
    mixed_transfer::emit_retire_stacked_owned_box_preserving_result(emitter, mixed_transfer::ResultShape::Word);
    emitter.emit_jump(done);
}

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
        emitter.instruction(&format!("{equal} {accepted}"));                    // keep a validated stat container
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
