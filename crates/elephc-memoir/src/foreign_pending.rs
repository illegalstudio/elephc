//! Purpose:
//! Adapts a native pending-Throwable owner slot to a foreign boxed-cell callback.
//!
//! Called from:
//! - Eval scope snapshot retirement before generated code resumes native cleanup.
//!
//! Key details:
//! - Native cleanup keeps one raw Throwable owner in the caller's stack slot.
//! - Rust callbacks receive and return one owned boxed RuntimeCell through that same slot.
//! - Null input and output remain null without allocating a fabricated object cell.

use crate::{Emitter, RecordOffset, frame_owners};

/// Unique labels needed while one pending owner crosses a boxed foreign callback.
#[derive(Clone, Copy)]
pub struct Labels<'a> {
    /// Continues into the callback when no native pending owner needed boxing.
    pub input_ready: &'a str,
    /// Continues in native code when the callback returned no boxed owner.
    pub output_ready: &'a str,
}

/// Calls a foreign boxed-cell operation while retaining the caller's raw native representation.
pub fn emit_boxed_call<E: Emitter>(
    emitter: &mut E,
    pending: RecordOffset,
    labels: Labels<'_>,
    call: impl FnOnce(&mut E),
) {
    let result = emitter.int_result_reg();
    emitter.emit_load_temporary_stack_slot(result, pending.bytes());
    emitter.emit_branch_if_int_result_zero(labels.input_ready);
    emitter.emit_call_label("__rt_throwable_box_owned");
    emitter.emit_store_to_sp(result, pending.bytes());
    emitter.label(labels.input_ready);

    call(emitter);

    frame_owners::emit_take_stack(emitter, pending);
    emitter.emit_branch_if_int_result_zero(labels.output_ready);
    emitter.emit_call_label("__rt_throwable_take_boxed");
    emitter.emit_store_to_sp(result, pending.bytes());
    emitter.label(labels.output_ready);
}
