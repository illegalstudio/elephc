//! Purpose:
//! Collects runtime emitters for the compiler pointer extension.
//! The module owns re-export wiring for pointer formatting, null checks, and C-string conversion helpers.
//!
//! Called from:
//! - `crate::runtime::emitters::emit_runtime()` during the pointer runtime section.
//!
//! Key details:
//! - Pointer helpers must keep null checks and C-string conversions aligned with the pointer extension ABI.

pub mod cstr_to_str;
pub mod ptoa;
pub mod ptr_check_nonnull;
pub mod ptr_read_string;
pub mod ptr_write_string;
pub mod str_to_cstr;

pub use cstr_to_str::emit_cstr_to_str;
pub use ptoa::emit_ptoa;
pub use ptr_check_nonnull::emit_ptr_check_nonnull;
pub use ptr_read_string::emit_ptr_read_string;
pub use ptr_write_string::emit_ptr_write_string;
pub use str_to_cstr::emit_str_to_cstr;
