//! Purpose:
//! Owns physical Rust allocations that need stable addresses and their raw ABI transitions.
//!
//! Called from:
//! - Magician context and activation-scope allocation, publication and teardown.
//! - Magician bytecode VM function scopes that must stay stable while its vectors grow.
//!
//! Key details:
//! - Consumers decide when a semantic owner becomes visible or retires.
//! - Memoir alone converts the owning `Box` to and from its opaque ABI pointer.
//! - Weak address inventories never extend the lifetime of the published owner.

use core::ops::{Deref, DerefMut};

/// One unpublished Rust owner whose concrete allocation stays private to Memoir.
pub struct OpaqueOwner<T>(Box<T>);

impl<T> Deref for OpaqueOwner<T> {
    type Target = T;

    /// Borrows the semantic value while Memoir keeps its physical owner private.
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<T> DerefMut for OpaqueOwner<T> {
    /// Mutably borrows the semantic value before publication or after exclusive reclaim.
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

/// A weak inventory of published opaque owners, stored without borrowing their concrete type.
#[derive(Default)]
pub struct WeakOpaqueOwners(Vec<usize>);

impl WeakOpaqueOwners {
    /// Records one published owner address without acquiring another owner.
    pub fn register(&mut self, address: usize) {
        if address != 0 {
            self.0.push(address);
        }
    }

    /// Removes every weak occurrence before the corresponding owner is reclaimed.
    pub fn unregister(&mut self, address: usize) {
        self.0.retain(|entry| *entry != address);
    }

    /// Copies the current addresses so a consumer can inspect them without borrowing the registry.
    pub fn snapshot(&self) -> Vec<usize> {
        self.0.clone()
    }
}

/// Allocates one Rust owner before the consumer finishes semantic initialization.
pub fn allocate<T>(value: T) -> OpaqueOwner<T> {
    OpaqueOwner(Box::new(value))
}

/// Publishes one initialized owner as an opaque ABI pointer.
pub fn publish<T>(owner: OpaqueOwner<T>) -> *mut T {
    Box::into_raw(owner.0)
}

/// Keep the allocation owned until its weak address has been registered.
/// The callback may only record the address and must not retain it on failure.
pub fn publish_registered<T>(mut owner: OpaqueOwner<T>, register: impl FnOnce(*mut T)) -> *mut T {
    register(&mut *owner);
    publish(owner)
}

/// Allocates and immediately publishes one opaque ABI owner.
pub fn publish_new<T>(value: T) -> *mut T {
    publish(allocate(value))
}

/// Reclaims the exclusive owner behind a live opaque ABI pointer.
///
/// A null pointer has no owner and returns `None`.
///
/// # Safety
/// A non-null pointer must have been returned by [`publish`] or [`publish_new`] for the
/// same `T`, and no other owner may reclaim or use the pointer after this call.
pub unsafe fn reclaim<T>(pointer: *mut T) -> Option<OpaqueOwner<T>> {
    if pointer.is_null() {
        None
    } else {
        Some(OpaqueOwner(unsafe { Box::from_raw(pointer) }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    struct DropProbe(Arc<AtomicUsize>);

    impl Drop for DropProbe {
        /// Records the unique physical retirement of the recovered owner.
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// A published owner is recovered with its value and retired exactly once.
    #[test]
    fn published_owner_reclaims_one_allocation() {
        let drops = Arc::new(AtomicUsize::new(0));
        let pointer = publish_new(DropProbe(Arc::clone(&drops)));
        let owner = unsafe { reclaim(pointer) }.expect("published owner");
        assert_eq!(drops.load(Ordering::SeqCst), 0);
        drop(owner);
        assert_eq!(drops.load(Ordering::SeqCst), 1);
    }

    /// Registration must unwind through the owner and preserve the address on success.
    #[test]
    fn registration_preserves_the_owner_until_publication() {
        let drops = Arc::new(AtomicUsize::new(0));
        let owner = allocate(DropProbe(Arc::clone(&drops)));
        let failure = std::panic::catch_unwind(|| {
            publish_registered(owner, |_| panic!("registry unavailable"));
        });
        assert!(failure.is_err());
        assert_eq!(drops.load(Ordering::SeqCst), 1);

        let mut recorded = std::ptr::null_mut();
        let pointer = publish_registered(allocate(42), |address| recorded = address);
        assert_eq!(recorded, pointer);
        drop(unsafe { reclaim(pointer) });
    }

    /// Exercise generated registration, transfer and retirement traces under Miri and ASan.
    #[test]
    fn generated_opaque_lifetimes() {
        let drops = Arc::new(AtomicUsize::new(0));
        let mut live = Vec::new();
        let mut registry = WeakOpaqueOwners::default();
        let mut seed = 41_u32;
        for step in 0..128 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let owner = allocate(DropProbe(Arc::clone(&drops)));
            live.push(publish_registered(owner, |p| registry.register(p as usize)));
            if seed % 3 != 0 {
                let pointer = live.swap_remove(seed as usize % live.len());
                registry.unregister(pointer as usize);
                let owner = unsafe { reclaim(pointer) }.unwrap();
                if seed & 4 != 0 {
                    live.push(publish_registered(owner, |p| registry.register(p as usize)));
                }
            }
            assert_eq!(registry.snapshot().len(), live.len());
            assert_eq!(drops.load(Ordering::SeqCst) + live.len(), step + 1);
        }
        for pointer in live {
            registry.unregister(pointer as usize);
            drop(unsafe { reclaim(pointer) });
        }
        assert!(registry.snapshot().is_empty());
        assert_eq!(drops.load(Ordering::SeqCst), 128);
    }

    /// A null ABI handle does not fabricate an owner.
    #[test]
    fn null_pointer_has_no_owner() {
        assert!(unsafe { reclaim::<u8>(std::ptr::null_mut()) }.is_none());
    }

    /// Weak publication preserves order and removes a retired address without owning it.
    #[test]
    fn weak_registry_forgets_retired_addresses() {
        let mut owners = WeakOpaqueOwners::default();
        owners.register(11);
        owners.register(22);
        owners.register(11);
        owners.unregister(11);
        assert_eq!(owners.snapshot(), vec![22]);
    }
}
