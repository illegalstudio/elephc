//! Purpose:
//! Selects a writable nested query array and returns a protected native cursor.
//!
//! Called from:
//! - The mbstring runtime emitter and native query registration storage tests.
//!
//! Key details:
//! - Unique nested hashes retain their identity; shared arrays or boxes require COW.
//! - Ordinary Mixed storage is transparent, but PHP reference values are replaced.
//! - Active construction borrows require a copy even when their physical owner count is one.
//! - The selected child is pinned before parent replacement can run PHP destructors.

use crate::codegen_support::emit::Emitter;
use elephc_memoir::values::hash_write_guard;

#[cfg(test)]
mod tests;

const NAME: &str = "__rt_mbstring_query_hash_enter";

/// Emits C4 context/parent/normalized-key/output-child entry, returning zero or pending status two.
/// Valid inputs borrow a managed parent and an integer/string descriptor for the whole call.
/// The output receives one child lifetime pin even on pending; its caller must unpin it.
pub(super) fn emit(emitter: &mut Emitter) {
    emitter.label_global(NAME);
    hash_write_guard::emit_open_nested_cursor(
        emitter, NAME, "__rt_mbstring_query_hash_store_array", 4,
    );
}
