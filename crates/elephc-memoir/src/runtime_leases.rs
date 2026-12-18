//! Purpose:
//! Owns small runtime lease counters and detached-address lifetime registries.
//!
//! Called from:
//! - Magician's opaque ABI context ownership and process-global PCNTL registry.
//!
//! Key details:
//! - Policy about what references an address remains with the caller.
//! - Memoir owns counter overflow, last-lease detection, and detached-address reclamation mechanics.

use std::collections::{HashMap, HashSet};

/// Unique opaque addresses carrying one caller-owned lifetime obligation each.
#[derive(Default)]
pub struct RuntimeAddressOwnerList {
    addresses: Vec<usize>,
}

impl RuntimeAddressOwnerList {
    /// Inserts one nonzero address if the list does not already own it.
    pub fn insert_unique(&mut self, address: usize) -> bool {
        self.try_acquire_unique(address, || true)
    }

    /// Acquires one obligation and publishes its address only after successful acquisition.
    pub fn try_acquire_unique(&mut self, address: usize, acquire: impl FnOnce() -> bool) -> bool {
        if address == 0 || self.contains(address) || !acquire() {
            return false;
        }
        self.addresses.push(address);
        true
    }

    /// Removes the most recently inserted address for ordered shutdown.
    pub fn pop(&mut self) -> Option<usize> {
        self.addresses.pop()
    }

    /// Reports whether this list currently owns the selected address.
    pub fn contains(&self, address: usize) -> bool {
        self.addresses.contains(&address)
    }

    /// Reports whether no opaque address remains owned.
    pub fn is_empty(&self) -> bool {
        self.addresses.is_empty()
    }
}

/// A checked count of opaque owners keeping one runtime allocation alive.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RuntimeLeaseCounter {
    owners: usize,
}

impl RuntimeLeaseCounter {
    /// Creates a counter with the caller's initial owner count.
    pub const fn new(owners: usize) -> Self {
        Self { owners }
    }

    /// Adds one owner, returning false rather than wrapping at the representable limit.
    pub fn try_retain(&mut self) -> bool {
        let Some(owners) = self.owners.checked_add(1) else {
            return false;
        };
        self.owners = owners;
        true
    }

    /// Reports whether at least one owner keeps the allocation alive.
    pub const fn has_owners(&self) -> bool {
        self.owners != 0
    }

    /// Releases one owner and reports whether that was the final live lease.
    pub fn release(&mut self) -> bool {
        if self.owners == 0 {
            return false;
        }
        self.owners -= 1;
        self.owners == 0
    }
}

/// One active-use obligation for an opaque allocation, or a borrowed pointer to it.
pub struct RuntimeAddressLease<T> {
    address: *mut T,
    counted: bool,
}

impl<T> RuntimeAddressLease<T> {
    /// Adopts the address and a count already acquired from its owning registry, if any.
    pub fn new(address: *mut T, counted: bool) -> Self {
        debug_assert!(!counted || !address.is_null());
        Self { address, counted }
    }

    /// Borrows the allocation address without acquiring another active use.
    pub fn address(&self) -> *mut T {
        self.address
    }

    /// Attempts to acquire a separate obligation when cloning an active-use lease.
    pub fn renew(&self, acquire: impl FnOnce(*mut T) -> bool) -> Self {
        Self::new(self.address, self.counted && acquire(self.address))
    }

    /// Consumes the active use once and lets the registry decide whether it can be reclaimed.
    pub fn claim(&mut self, release: impl FnOnce(*mut T) -> bool) -> bool {
        std::mem::take(&mut self.counted) && release(self.address)
    }
}

/// Active and detached leases for allocations named by stable nonzero addresses.
#[derive(Default)]
pub struct RuntimeAddressLeaseRegistry {
    detached: HashSet<usize>,
    active: HashMap<usize, usize>,
}

impl RuntimeAddressLeaseRegistry {
    /// Acquires one active-use lease, returning false for null addresses or counter overflow.
    pub fn try_acquire(&mut self, address: usize) -> bool {
        if address == 0 {
            return false;
        }
        let count = self.active.entry(address).or_default();
        let Some(next) = count.checked_add(1) else {
            return false;
        };
        *count = next;
        true
    }

    /// Marks an allocation detached when an external reference or active use still retains it.
    pub fn defer_if_referenced(&mut self, address: usize, externally_referenced: bool) -> bool {
        if address == 0 || !(externally_referenced || self.active.contains_key(&address)) {
            return false;
        }
        self.detached.insert(address);
        true
    }

    /// Claims a detached allocation only after external and active references have disappeared.
    pub fn take_if_unreferenced(&mut self, address: usize, externally_referenced: bool) -> bool {
        if address == 0 || externally_referenced || self.active.contains_key(&address) {
            return false;
        }
        self.detached.remove(&address)
    }

    /// Releases one active use and claims the detached allocation when it becomes unreferenced.
    pub fn release_and_take_if_unreferenced(
        &mut self,
        address: usize,
        externally_referenced: bool,
    ) -> bool {
        if address == 0 {
            return false;
        }
        let Some(count) = self.active.get_mut(&address) else {
            return false;
        };
        if *count > 1 {
            *count -= 1;
            return false;
        }
        self.active.remove(&address);
        if externally_referenced {
            return false;
        }
        self.detached.remove(&address)
    }

    /// Reports whether the address currently has an active-use lease.
    pub fn is_active(&self, address: usize) -> bool {
        self.active.contains_key(&address)
    }

    /// Reports whether teardown has detached the allocation for deferred reclamation.
    pub fn is_detached(&self, address: usize) -> bool {
        self.detached.contains(&address)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Renewed active leases are separate claims and borrowed views consume no registry count.
    #[test]
    fn address_lease_claims_each_active_use_once() {
        let address = 8usize as *mut ();
        let mut registry = RuntimeAddressLeaseRegistry::default();
        assert!(registry.try_acquire(address as usize));
        let mut original = RuntimeAddressLease::new(address, true);
        let mut renewed = original.renew(|owner| registry.try_acquire(owner as usize));
        assert!(registry.defer_if_referenced(address as usize, false));
        let mut borrowed = RuntimeAddressLease::new(address, false)
            .renew(|_| panic!("borrowed addresses cannot renew"));
        assert!(!borrowed.claim(|_| panic!("borrowed addresses have no active use")));
        assert!(!original.claim(|owner| registry.release_and_take_if_unreferenced(owner as usize, false)));
        assert!(!original.claim(|_| panic!("the original lease was consumed")));
        assert!(renewed.claim(|owner| registry.release_and_take_if_unreferenced(owner as usize, false)));
        assert!(!registry.is_active(address as usize));
        assert!(!registry.is_detached(address as usize));
    }

    /// The final owner release is reported once without underflowing.
    #[test]
    fn runtime_lease_counter_reports_only_the_final_release() {
        let mut leases = RuntimeLeaseCounter::new(1);
        assert!(leases.try_retain());
        assert!(!leases.release());
        assert!(leases.release());
        assert!(!leases.release());
    }

    /// Detached addresses become collectable after their last active lease and external reference.
    #[test]
    fn runtime_address_registry_claims_only_unreferenced_detached_addresses() {
        let mut leases = RuntimeAddressLeaseRegistry::default();
        assert!(leases.try_acquire(7));
        assert!(leases.defer_if_referenced(7, true));
        assert!(!leases.release_and_take_if_unreferenced(7, true));
        assert!(leases.is_detached(7));
        assert!(leases.take_if_unreferenced(7, false));
        assert!(!leases.is_detached(7));
    }

    /// Opaque owner addresses stay unique and detach in reverse publication order.
    #[test]
    fn runtime_address_owner_list_deduplicates_and_pops() {
        let mut owners = RuntimeAddressOwnerList::default();
        assert!(!owners.insert_unique(0));
        assert!(owners.insert_unique(7));
        assert!(!owners.insert_unique(7));
        assert!(owners.insert_unique(11));
        assert!(owners.contains(7));
        assert_eq!(owners.pop(), Some(11));
        assert_eq!(owners.pop(), Some(7));
        assert!(owners.is_empty());
    }

    /// Null and duplicate addresses never acquire, and a refused acquisition leaves no owner.
    #[test]
    fn runtime_address_owner_list_publishes_only_successful_acquisitions() {
        let mut owners = RuntimeAddressOwnerList::default();
        assert!(!owners.try_acquire_unique(0, || panic!("null address")));
        assert!(!owners.try_acquire_unique(7, || false));
        assert!(owners.is_empty());
        assert!(owners.try_acquire_unique(7, || true));
        assert!(!owners.try_acquire_unique(7, || panic!("address already owned")));
        assert_eq!(owners.pop(), Some(7));
        assert!(owners.is_empty());
    }
}
