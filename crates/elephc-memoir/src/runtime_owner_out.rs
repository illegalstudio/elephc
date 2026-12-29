//! Purpose:
//! Publishes borrowed scope entries or an owned runtime cell through a caller-provided C ABI output slot.
//!
//! Called from:
//! - Magician FFI adapters returning owned results or escaping Throwables.
//!
//! Key details:
//! - Construction clears the slot before any fallible operation begins.
//! - Publication transfers an existing cleanup obligation without changing refcounts.
//! - Borrowed scope outputs never transfer cleanup obligations.

use std::ptr::NonNull;

use crate::runtime_owners::{RuntimeCell, RuntimeCellHandle};

/// Publish the requested fields of a borrowed scope lookup.
///
/// # Safety
/// Each non-null output must be aligned and writable for its type.
pub unsafe fn publish_borrowed_scope_entry(
    out_cell: *mut *mut RuntimeCell,
    out_flags: *mut u32,
    cell: *mut RuntimeCell,
    flags: u32,
) {
    if !out_cell.is_null() { unsafe { out_cell.write(cell); } }
    if !out_flags.is_null() { unsafe { out_flags.write(flags); } }
}

/// Check independently optional outputs, including a missing entry.
#[cfg(test)]
#[test]
fn borrowed_scope_outputs_are_independent() {
    use std::ptr::{dangling_mut, null_mut};
    let mut cell = dangling_mut();
    let mut flags = 1;
    unsafe {
        publish_borrowed_scope_entry(&mut cell, null_mut(), null_mut(), 2);
        assert!(cell.is_null());
        publish_borrowed_scope_entry(null_mut(), &mut flags, dangling_mut(), 3);
        assert_eq!(flags, 3);
        publish_borrowed_scope_entry(null_mut(), null_mut(), null_mut(), 0);
    }
}

/// One validated writable output slot that receives an owned runtime cell.
///
/// Publication consumes the output so the same slot cannot be published twice.
/// ```compile_fail,E0382
/// use elephc_memoir::runtime_owner_out::RuntimeOwnerOut;
/// fn twice(out: RuntimeOwnerOut) {
///     out.publish_optional(None);
///     out.publish_optional(None);
/// }
/// ```
///
/// ```compile_fail,E0599
/// use elephc_memoir::runtime_owner_out::RuntimeOwnerOut;
/// fn duplicate(out: RuntimeOwnerOut) {
///     let _ = out.clone();
/// }
/// ```
pub struct RuntimeOwnerOut {
    slot: NonNull<*mut RuntimeCell>,
}

impl RuntimeOwnerOut {
    /// Validates and clears a raw C ABI output slot before an operation can fail.
    ///
    /// # Safety
    /// A non-null `slot` must remain valid for an exclusive runtime-cell pointer write
    /// until the returned output is consumed or dropped.
    pub unsafe fn prepare(slot: *mut *mut RuntimeCell) -> Option<Self> {
        let slot = NonNull::new(slot)?;
        unsafe { slot.as_ptr().write(std::ptr::null_mut()); }
        Some(Self { slot })
    }

    /// Takes the existing pending owner, clears its slot during cleanup and publishes
    /// the surviving owner. A null value represents an empty slot.
    ///
    /// # Safety
    /// A non-null value must transfer one live owned cell to `cleanup`. The callback
    /// must return at most one owned cell and must not access the slot itself.
    pub unsafe fn replace_pending(
        slot: &mut *mut RuntimeCell,
        cleanup: impl FnOnce(Option<RuntimeCellHandle>) -> Option<RuntimeCellHandle>,
    ) {
        let earlier = (!slot.is_null()).then(|| RuntimeCellHandle::from_raw(*slot));
        let output = unsafe { Self::prepare(slot) }.expect("a borrowed slot is non-null");
        output.publish_optional(cleanup(earlier));
    }

    /// Publishes one independently owned cell without changing its reference count.
    pub fn publish(self, owner: RuntimeCellHandle) {
        assert!(!owner.is_null(), "an owned output cannot publish a null cell");
        assert!(!owner.is_borrowed(), "an owned output cannot publish a borrowed cell");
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

/// Owns the initial and returned cell for a caller-side native out or in/out argument.
#[derive(Default)]
#[must_use]
pub struct RuntimeOwnerInOut {
    owner: *mut RuntimeCell,
    caught: bool,
}

impl RuntimeOwnerInOut {
    /// Moves an optional owner into the slot without retaining it.
    #[inline]
    pub fn new(owner: Option<RuntimeCellHandle>) -> Self {
        assert!(owner.is_none_or(|cell| !cell.is_null() && !cell.is_borrowed()),
                "an in/out slot requires a non-null owned cell");
        Self { owner: owner.map_or(std::ptr::null_mut(), RuntimeCellHandle::as_ptr), caught: false }
    }

    /// Exposes the cell slot for a native call that consumes and replaces its owner.
    #[inline]
    pub fn as_mut_ptr(&mut self) -> *mut *mut RuntimeCell {
        &mut self.owner
    }

    /// Records a newly caught exception independently of the already pending owner.
    #[inline]
    pub fn record_caught(&mut self, caught: bool) {
        self.caught |= caught;
    }

    /// Transfers the surviving owner and reports whether any call caught an exception.
    #[inline]
    pub fn finish(self) -> (Option<RuntimeCellHandle>, bool) {
        ((!self.owner.is_null()).then(|| RuntimeCellHandle::from_raw(self.owner)), self.caught)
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

    /// Cleanup receives the previous owner once and can replace, clear or seed the slot.
    #[test]
    fn owner_output_replaces_pending_owners() {
        let mut raw = 8usize as *mut RuntimeCell;
        let next = 16usize as *mut RuntimeCell;
        unsafe {
            RuntimeOwnerOut::replace_pending(&mut raw, |earlier| {
                assert_eq!(earlier.unwrap().as_ptr() as usize, 8);
                Some(RuntimeCellHandle::from_raw(next))
            });
            assert_eq!(raw, next);
            RuntimeOwnerOut::replace_pending(&mut raw, |earlier| {
                assert_eq!(earlier.unwrap().as_ptr(), next);
                None
            });
            assert!(raw.is_null());
            RuntimeOwnerOut::replace_pending(&mut raw, |earlier| {
                assert!(earlier.is_none());
                Some(RuntimeCellHandle::from_raw(next))
            });
            assert_eq!(raw, next);
        }
    }

    /// Publishing an observation would give the caller a nonexistent release obligation.
    #[test]
    #[should_panic(expected = "cannot publish a borrowed cell")]
    fn owner_output_rejects_borrowed_handles() {
        let mut raw = std::ptr::null_mut();
        let out = unsafe { RuntimeOwnerOut::prepare(&mut raw) }.unwrap();
        out.publish(RuntimeCellHandle::from_raw(8usize as *mut RuntimeCell).borrowed());
    }

    /// Missing results use publish_optional, never a null owner.
    #[test]
    #[should_panic(expected = "cannot publish a null cell")]
    fn owner_output_rejects_null_handles() {
        let mut raw = std::ptr::null_mut();
        let out = unsafe { RuntimeOwnerOut::prepare(&mut raw) }.unwrap();
        out.publish(RuntimeCellHandle::from_raw(std::ptr::null_mut()));
    }

    /// A null ABI slot is rejected without dereferencing it.
    #[test]
    fn owner_output_rejects_null_slot() {
        assert!(unsafe { RuntimeOwnerOut::prepare(std::ptr::null_mut()) }.is_none());
    }

    /// Initial in/out cells must remain owned in optimized builds too.
    #[test]
    #[should_panic(expected = "non-null owned cell")]
    fn owner_slot_rejects_borrowed_input() {
        let handle = RuntimeCellHandle::from_raw(8usize as *mut RuntimeCell);
        let _ = RuntimeOwnerInOut::new(Some(handle.borrowed()));
    }

    /// An empty slot uses None rather than a null owner.
    #[test]
    #[should_panic(expected = "non-null owned cell")]
    fn owner_slot_rejects_null_input() {
        let _ = RuntimeOwnerInOut::new(Some(RuntimeCellHandle::from_raw(std::ptr::null_mut())));
    }

    /// An earlier pending owner alone does not count as a newly caught exception.
    #[test]
    fn owner_slot_reports_only_new_throws() {
        let earlier = RuntimeCellHandle::from_raw(8usize as *mut RuntimeCell);
        let (owner, caught) = RuntimeOwnerInOut::new(Some(earlier)).finish();
        assert_eq!(owner.unwrap().as_ptr(), earlier.as_ptr());
        assert!(!caught);
        let mut slot = RuntimeOwnerInOut::new(Some(earlier));
        slot.owner = 16usize as *mut RuntimeCell;
        slot.record_caught(true);
        slot.record_caught(false);
        let (owner, caught) = slot.finish();
        assert_eq!(owner.unwrap().as_ptr() as usize, 16);
        assert!(caught);
    }
}
