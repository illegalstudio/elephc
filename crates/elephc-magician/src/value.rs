//! Purpose:
//! Names the opaque runtime cell/value handles used by eval internals.
//! Prevents the eval bridge from introducing a second PHP value system.
//!
//! Called from:
//! - `crate::scope`, `crate::interpreter`, and the eval FFI adapters.
//!
//! Key details:
//! - Handles carry Rust-only result provenance; native ABI slots contain raw pointers only.
//! - Copying a handle does not retain its cell. Borrowed reads must acquire a lease before cleanup.

use std::ffi::c_void;

/// Opaque pointer to an elephc runtime cell.
pub type RuntimeCell = c_void;

/// Wraps a runtime pointer and records whether an expression borrows an existing owner's cell.
#[derive(Clone, Copy, Debug)]
pub struct RuntimeCellHandle {
    ptr: *mut RuntimeCell,
    borrowed: bool,
    name: bool,
}

impl RuntimeCellHandle {
    /// Accepts ownership transferred through a raw runtime-cell pointer.
    ///
    /// Storage lookup paths must explicitly mark their returned view as borrowed.
    pub const fn from_raw(ptr: *mut RuntimeCell) -> Self {
        Self { ptr, borrowed: false, name: false }
    }

    /// Returns the raw runtime-cell pointer for ABI calls back into elephc.
    pub const fn as_ptr(self) -> *mut RuntimeCell {
        self.ptr
    }

    /// Borrows the actual pointer field for a pure collector owner-slot callback.
    /// The enclosing owner must stay immobile and unchanged through the callback.
    pub(crate) fn owner_slot(&self) -> *const *mut RuntimeCell {
        &self.ptr
    }

    /// Returns true when this handle does not reference a runtime cell.
    pub const fn is_null(self) -> bool {
        self.ptr.is_null()
    }

    /// Marks a storage read as borrowed without changing the runtime reference count.
    pub(crate) const fn borrowed(self) -> Self {
        Self { borrowed: true, ..self }
    }

    /// Marks a string key that is an argument name reading as an integer. Array reads and writes
    /// given such a handle use the string as written instead of normalizing it.
    pub(crate) const fn named(self) -> Self {
        Self { name: true, ..self }
    }

    /// Drops the name mark: a key that reaches a PHP variable is an ordinary string again.
    pub(crate) const fn unnamed(self) -> Self {
        Self { name: false, ..self }
    }

    /// Returns whether this key keeps its string spelling in arrays.
    pub(crate) const fn is_name(self) -> bool {
        self.name
    }

    /// Marks a fixture value as independently owned without changing its runtime count.
    #[cfg(test)]
    pub(crate) const fn owned(self) -> Self {
        Self { borrowed: false, ..self }
    }

    /// Returns whether the expression must retain this cell before consuming it.
    pub(crate) const fn is_borrowed(self) -> bool {
        self.borrowed
    }
}

impl PartialEq for RuntimeCellHandle {
    /// Compares cell identity independently of how the current expression obtained its handle.
    fn eq(&self, other: &Self) -> bool {
        self.ptr == other.ptr
    }
}

impl Eq for RuntimeCellHandle {}
