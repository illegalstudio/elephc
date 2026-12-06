//! Purpose:
//! Re-exports Memoir's generated PHP-string to raw-memory copy helper.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via pointer orchestration.
//!
//! Key details:
//! - Memoir owns the physical destination writes and exact byte-copy loop.

pub use elephc_memoir::interop::raw_pointers::emit_ptr_write_string;
