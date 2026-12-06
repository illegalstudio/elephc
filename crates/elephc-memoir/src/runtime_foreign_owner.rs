//! Purpose:
//! Owns temporary opaque native pointers until a consumer transfers them or lets them retire.
//!
//! Called from:
//! - Magician's PCNTL exec staging and optional regex provider.
//!
//! Key details:
//! - Consumers choose the semantic transfer point and supply the matching ABI deallocator.
//! - Memoir owns the exactly-once pointer retirement protocol.

/// One non-null opaque foreign allocation paired with its exact ABI deallocator.
pub struct ForeignOpaqueOwner<T> {
    pointer: *mut T,
    release: unsafe extern "C" fn(*mut T),
}

impl<T> ForeignOpaqueOwner<T> {
    /// Adopts one non-null foreign pointer without acquiring or copying it.
    pub fn new(pointer: *mut T, release: unsafe extern "C" fn(*mut T)) -> Option<Self> {
        (!pointer.is_null()).then_some(Self { pointer, release })
    }

    /// Borrows the foreign pointer while this owner keeps its allocation live.
    pub const fn as_ptr(&self) -> *mut T {
        self.pointer
    }

    /// Transfers the allocation to a foreign callee and disables local retirement.
    pub fn into_raw(mut self) -> *mut T {
        core::mem::replace(&mut self.pointer, core::ptr::null_mut())
    }
}

impl<T> Drop for ForeignOpaqueOwner<T> {
    /// Releases an untransferred allocation exactly once through its matching ABI callback.
    fn drop(&mut self) {
        if !self.pointer.is_null() {
            unsafe { (self.release)(self.pointer) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::ffi::c_void;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static RELEASES: AtomicUsize = AtomicUsize::new(0);

    /// Reclaims one test allocation and records the physical retirement.
    unsafe extern "C" fn release_test_owner(pointer: *mut c_void) {
        RELEASES.fetch_add(1, Ordering::SeqCst);
        drop(unsafe { Box::from_raw(pointer.cast::<u8>()) });
    }

    /// Dropping an adopted foreign pointer invokes its deallocator once.
    #[test]
    fn foreign_owner_releases_an_untransferred_pointer_once() {
        RELEASES.store(0, Ordering::SeqCst);
        let pointer = Box::into_raw(Box::new(7_u8)).cast();
        let owner = ForeignOpaqueOwner::new(pointer, release_test_owner).expect("owner");
        assert_eq!(owner.as_ptr(), pointer);
        drop(owner);
        assert_eq!(RELEASES.load(Ordering::SeqCst), 1);
    }

    /// Transferring a foreign pointer prevents local retirement.
    #[test]
    fn foreign_owner_transfer_preserves_the_external_allocation() {
        RELEASES.store(0, Ordering::SeqCst);
        let pointer = Box::into_raw(Box::new(9_u8)).cast();
        let owner = ForeignOpaqueOwner::new(pointer, release_test_owner).expect("owner");
        let transferred = owner.into_raw();
        assert_eq!(transferred, pointer);
        assert_eq!(RELEASES.load(Ordering::SeqCst), 0);
        unsafe { release_test_owner(transferred) };
        assert_eq!(RELEASES.load(Ordering::SeqCst), 1);
    }

    /// A null pointer never fabricates a foreign owner.
    #[test]
    fn foreign_owner_rejects_a_null_pointer() {
        RELEASES.store(0, Ordering::SeqCst);
        assert!(ForeignOpaqueOwner::new(core::ptr::null_mut(), release_test_owner).is_none());
        assert_eq!(RELEASES.load(Ordering::SeqCst), 0);
    }
}
