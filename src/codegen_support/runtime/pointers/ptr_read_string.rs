//! Purpose:
//! Re-exports Memoir's generated raw-memory to PHP-string copy helper.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via pointer orchestration.
//!
//! Key details:
//! - Memoir owns the allocation, byte-copy loop and negative-length safety path.

pub use elephc_memoir::interop::raw_pointers::emit_ptr_read_string;
