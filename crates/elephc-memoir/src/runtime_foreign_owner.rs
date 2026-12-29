//! Purpose:
//! Owns opaque native pointers and handles until their native deallocator must run.
//!
//! Called from:
//! - Magician's PCNTL exec staging, regex provider, and curl bridge.
//!
//! Key details:
//! - Consumers choose the semantic transfer point and supply the matching ABI deallocator.
//! - Memoir owns the exactly-once pointer retirement protocol.

use core::marker::PhantomData;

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

/// Requested native bytes owned by one explicit allocation domain.
#[derive(Default)]
pub struct NativeAllocationAccount {
    current: core::sync::atomic::AtomicUsize,
    peak: core::sync::atomic::AtomicUsize,
}

impl NativeAllocationAccount {
    /// Constructs a counter without allocating storage.
    pub const fn new() -> Self {
        Self { current: core::sync::atomic::AtomicUsize::new(0), peak: core::sync::atomic::AtomicUsize::new(0) }
    }

    /// Returns live requested bytes and the observed high-water mark.
    pub fn snapshot(&self) -> (usize, usize) {
        use core::sync::atomic::Ordering::Relaxed;
        (self.current.load(Relaxed), self.peak.load(Relaxed))
    }

    /// Associates known allocation bytes with an existing cleanup obligation.
    pub fn track<T>(&self, owner: ForeignOpaqueOwner<T>, bytes: usize) -> AccountedForeignOwner<'_, T> {
        use core::sync::atomic::Ordering::Relaxed;
        let mut previous = self.current.load(Relaxed);
        let current = loop {
            let next = previous.checked_add(bytes).expect("native byte accounting overflow");
            match self.current.compare_exchange_weak(previous, next, Relaxed, Relaxed) {
                Ok(_) => break next,
                Err(actual) => previous = actual,
            }
        };
        self.peak.fetch_max(current, Relaxed);
        AccountedForeignOwner { owner: Some(owner), bytes, account: self }
    }
}

/// An opaque owner with caller-supplied allocation size and matching accounting lifetime.
pub struct AccountedForeignOwner<'a, T> {
    owner: Option<ForeignOpaqueOwner<T>>,
    bytes: usize,
    account: &'a NativeAllocationAccount,
}

impl<T> AccountedForeignOwner<'_, T> {
    /// Borrows the underlying allocation while both cleanup and accounting stay active.
    pub fn as_ptr(&self) -> *mut T { self.owner.as_ref().expect("live native owner").as_ptr() }
}

impl<T> Drop for AccountedForeignOwner<'_, T> {
    /// Keep bytes charged through native cleanup, including allocations made by that cleanup.
    fn drop(&mut self) {
        drop(self.owner.take());
        self.account.current.fetch_sub(self.bytes, core::sync::atomic::Ordering::Relaxed);
    }
}

/// Selects the native cleanup for one class of opaque integer handle.
pub trait ForeignHandleRelease {
    /// Releases an owned nonzero handle.
    fn release(handle: i64);
}

/// One native bridge handle with a statically selected cleanup function.
#[repr(transparent)]
pub struct ForeignHandleOwner<Release: ForeignHandleRelease> {
    handle: i64,
    release: PhantomData<Release>,
}

impl<Release: ForeignHandleRelease> ForeignHandleOwner<Release> {
    /// Adopts an already acquired handle. Zero carries no cleanup obligation.
    pub const fn new(handle: i64) -> Self {
        Self { handle, release: PhantomData }
    }

    /// Borrows the bridge identifier without transferring its cleanup obligation.
    pub const fn raw(&self) -> i64 {
        self.handle
    }

    /// Retires this handle before related owners, leaving the slot empty.
    pub fn retire(&mut self) {
        let handle = core::mem::take(&mut self.handle);
        if handle != 0 {
            Release::release(handle);
        }
    }
}

impl<Release: ForeignHandleRelease> Drop for ForeignHandleOwner<Release> {
    /// Retires an unconsumed native handle.
    fn drop(&mut self) {
        self.retire();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::ffi::c_void;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Accounting follows one physical allocation through normal and unwinding cleanup.
    #[test]
    fn accounted_foreign_owner_releases_bytes_during_unwind() {
        /// Releases the test allocation after its accounting lease ends.
        unsafe extern "C" fn release(p: *mut u8) { drop(unsafe { Box::from_raw(p) }); }
        let account = NativeAllocationAccount::new();
        let result = std::panic::catch_unwind(|| {
            let owner = ForeignOpaqueOwner::new(Box::into_raw(Box::new(1)), release).unwrap();
            let _tracked = account.track(owner, 1);
            assert_eq!(account.snapshot(), (1, 1));
            panic!("unwind");
        });
        assert!(result.is_err());
        assert_eq!(account.snapshot(), (0, 1));
    }

    /// Native cleanup can observe its still-live allocation before physical retirement completes.
    #[test]
    fn accounted_foreign_owner_stays_charged_during_cleanup() {
        static ACCOUNT: NativeAllocationAccount = NativeAllocationAccount::new();
        static OBSERVED: AtomicUsize = AtomicUsize::new(0);
        /// Records the charge seen by the native deallocator and frees its allocation.
        unsafe extern "C" fn release(p: *mut u8) {
            OBSERVED.store(ACCOUNT.snapshot().0, Ordering::SeqCst);
            drop(unsafe { Box::from_raw(p) });
        }
        let owner = ForeignOpaqueOwner::new(Box::into_raw(Box::new(1)), release).unwrap();
        drop(ACCOUNT.track(owner, 1));
        assert_eq!(OBSERVED.load(Ordering::SeqCst), 1);
        assert_eq!(ACCOUNT.snapshot(), (0, 1));
    }

    static RELEASES: AtomicUsize = AtomicUsize::new(0);
    static RELEASED_HANDLES: AtomicUsize = AtomicUsize::new(0);

    struct ReleaseTestHandle;

    impl ForeignHandleRelease for ReleaseTestHandle {
        /// Records the retired id using a disjoint test counter.
        fn release(handle: i64) {
            RELEASED_HANDLES.fetch_add(handle as usize, Ordering::SeqCst);
        }
    }

    /// An explicit retirement consumes the obligation, while Drop handles a live fallback.
    #[test]
    fn foreign_handle_retires_once_without_adding_a_stored_callback() {
        assert_eq!(
            core::mem::size_of::<ForeignHandleOwner<ReleaseTestHandle>>(),
            core::mem::size_of::<i64>(),
        );
        let mut handle = ForeignHandleOwner::<ReleaseTestHandle>::new(7);
        assert_eq!(handle.raw(), 7);
        handle.retire();
        assert_eq!(handle.raw(), 0);
        drop(handle);
        assert_eq!(RELEASED_HANDLES.load(Ordering::SeqCst), 7);
        drop(ForeignHandleOwner::<ReleaseTestHandle>::new(3));
        drop(ForeignHandleOwner::<ReleaseTestHandle>::new(0));
        assert_eq!(RELEASED_HANDLES.load(Ordering::SeqCst), 10);
    }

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
