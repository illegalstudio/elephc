//! Purpose:
//! Exposes Memoir's packed callable array setter to the native runtime inventory.
//!
//! Called from:
//! - The managed runtime emitter when it registers indexed-array writes.
//!
//! Key details:
//! - Memoir publishes the replacement before retiring the displaced descriptor.

pub use elephc_memoir::values::array_set_refcounted::emit_array_set_callable;
