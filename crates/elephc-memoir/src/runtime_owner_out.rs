//! Purpose:
//! Publishes one owned runtime cell through a caller-provided C ABI output slot.
//!
//! Called from:
//! - Magician FFI adapters returning owned results or escaping Throwables.
//!
//! Key details:
//! - Construction clears the slot before any fallible operation begins.
//! - Publication transfers an existing cleanup obligation without changing refcounts.
//! - Borrowed handles are rejected in debug builds.

use std::ptr::NonNull;

use crate::runtime_owners::{RuntimeCell, RuntimeCellHandle};

/// One validated writable output slot that receives an owned runtime cell.
#[derive(Clone, Copy)]
pub struct RuntimeOwnerOut {
    slot: NonNull<*mut RuntimeCell>,
}

impl RuntimeOwnerOut {
    /// Validates and clears a raw C ABI output slot before an operation can fail.
    ///
    /// # Safety
    /// `slot` must be null or point to writable storage for one runtime-cell pointer.
    pub unsafe fn prepare(slot: *mut *mut RuntimeCell) -> Option<Self> {
        let slot = NonNull::new(slot)?;
        unsafe { slot.as_ptr().write(std::ptr::null_mut()); }
        Some(Self { slot })
    }

    /// Publishes one independently owned cell without changing its reference count.
    pub fn publish(self, owner: RuntimeCellHandle) {
        debug_assert!(!owner.is_null(), "an owned output cannot publish a null cell");
        debug_assert!(!owner.is_borrowed(), "an owned output cannot publish a borrowed cell");
        unsafe { self.slot.as_ptr().write(owner.as_ptr()); }
    }

    /// Publishes the owner when present and otherwise leaves the prepared slot empty.
    pub fn publish_optional(self, owner: Option<RuntimeCellHandle>) -> bool {
        if let Some(owner) = owner {
            self.publish(owner);
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Preparing an output clears stale state before publishing an owned cell.
    #[test]
    fn owner_output_clears_then_publishes() {
        let mut raw = 8usize as *mut RuntimeCell;
        let output = unsafe { RuntimeOwnerOut::prepare(&mut raw) }.unwrap();
        assert!(raw.is_null());
        output.publish(RuntimeCellHandle::from_raw(16usize as *mut RuntimeCell));
        assert_eq!(raw as usize, 16);
    }

    /// A null ABI slot is rejected without dereferencing it.
    #[test]
    fn owner_output_rejects_null_slot() {
        assert!(unsafe { RuntimeOwnerOut::prepare(std::ptr::null_mut()) }.is_none());
    }
}
