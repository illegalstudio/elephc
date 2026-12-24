//! Purpose:
//! Emits reference count changes for the pointer already in the result register.
//!
//! Called from:
//! - Runtime helpers and EIR adapters that have prepared a pointer.
//!
//! Key details:
//! - Tail transfers reuse caller linkage. Ordinary calls can clobber caller scratch registers.

use crate::TargetAbi;

/// Acquires a new lease on the prepared pointer.
pub fn retain(e: &mut impl TargetAbi) {
    e.emit_call_label("__rt_incref");
}

/// Consumes the prepared owner using the heap kind dispatcher.
pub fn release(e: &mut impl TargetAbi) {
    e.emit_call_label("__rt_decref_any");
}

/// Returns directly through the retaining helper.
pub fn tail_retain(e: &mut impl TargetAbi) {
    e.emit_jump("__rt_incref");
}

/// Returns directly through the releasing helper.
pub fn tail_release(e: &mut impl TargetAbi) {
    e.emit_jump("__rt_decref_any");
}
