//! Purpose:
//! Re-exports Memoir's generated raw-pointer null guard.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via pointer orchestration.
//!
//! Key details:
//! - Memoir owns the physical dereference safety policy and emitted helper body.

pub use elephc_memoir::interop::raw_pointers::emit_ptr_check_nonnull;
