//! Purpose:
//! Tracks one argument lease as it moves into a native reference pin.
//!
//! Called from:
//! - Foreign invocation boundaries that lend owners to native parameter binders.
//!
//! Key details:
//! - Shared handles carry provenance for a single owner.
//! - A native bind consumes the actual pin field, which the collector can visit.

use crate::owner_layout::ArgumentPin;
use crate::runtime_owners::{RuntimeCell, RuntimeCellHandle, RuntimeOwnerBatch, RuntimeOwnerSlot, RuntimeOwners};
use std::{cell::{RefCell, UnsafeCell}, collections::{HashMap, HashSet, VecDeque}, ffi::c_void, rc::Rc};

/// Shared provenance for one independently acquired argument lease.
#[derive(Clone)]
pub struct RuntimeArgumentOwner(Rc<RefCell<Option<ArgumentLease>>>);

/// Stores the original owner or its stable replacement pin.
struct ArgumentLease {
    value: RuntimeCellHandle,
    pin: Option<Box<UnsafeCell<ArgumentPin>>>,
}

/// One evaluation owner, either directly held or eligible to become a native reference pin.
pub enum RuntimeArgumentCleanupOwner {
    /// An ordinary argument whose storage has no shared provenance.
    Value(RuntimeOwnerSlot),
    /// An argument that may transfer its lease to a native reference parameter.
    Reference(RuntimeArgumentOwner),
}

impl RuntimeArgumentCleanupOwner {
    /// Classifies one acquired argument lease with the host's reference eligibility.
    pub fn new(value: RuntimeCellHandle, reference: bool) -> Self {
        if reference && !value.is_borrowed() {
            Self::Reference(RuntimeArgumentOwner::new(value))
        } else {
            Self::Value(RuntimeOwnerSlot::new(value))
        }
    }

    /// Shares provenance without acquiring another runtime reference.
    pub fn reference(&self) -> Option<RuntimeArgumentOwner> {
        match self {
            Self::Reference(owner) => Some(owner.clone()),
            Self::Value(_) => None,
        }
    }

    /// Detaches the original lease or its still-pending native pin.
    pub fn take<E>(
        &self, unlink: impl FnOnce(*mut c_void) -> Result<Option<RuntimeCellHandle>, E>,
    ) -> Result<Option<RuntimeCellHandle>, E> {
        match self {
            Self::Value(value) => Ok(value.take_optional()),
            Self::Reference(owner) => owner.take(unlink),
        }
    }
}

impl RuntimeOwners for RuntimeArgumentCleanupOwner {
    /// Reports the physical owner slot or native pin without acquiring a lease.
    fn visit_owned_slots(&self, visit: &mut dyn FnMut(*const *mut RuntimeCell)) {
        match self {
            Self::Value(value) => value.visit_owned_slots(visit),
            Self::Reference(owner) => owner.visit_owned_slots(visit),
        }
    }
}

/// Matches reference-eligible descriptors to independent unpacked leases in source order.
pub fn associate_unpacked_argument_owners<T>(
    arguments: &mut [T],
    values: RuntimeOwnerBatch,
    reference_cell: impl Fn(&T) -> Option<RuntimeCellHandle>,
    mut associate: impl FnMut(&mut T, Option<RuntimeArgumentOwner>),
) -> Vec<RuntimeArgumentCleanupOwner> {
    let candidates: HashSet<_> = arguments.iter().filter_map(&reference_cell)
        .map(RuntimeCellHandle::as_ptr).collect();
    let mut references = HashMap::<_, VecDeque<_>>::new();
    let owners = values.into_iter().map(|value| {
        let owner = RuntimeArgumentCleanupOwner::new(value, candidates.contains(&value.as_ptr()));
        if let Some(reference) = owner.reference() {
            references.entry(value.as_ptr()).or_default().push_back(reference);
        }
        owner
    }).collect();
    for argument in arguments {
        if let Some(cell) = reference_cell(argument) {
            associate(argument, references.get_mut(&cell.as_ptr()).and_then(VecDeque::pop_front));
        }
    }
    owners
}

impl RuntimeArgumentOwner {
    /// Adopts an already acquired owner without retaining it again.
    pub fn new(value: RuntimeCellHandle) -> Self {
        Self(Rc::new(RefCell::new(Some(ArgumentLease { value, pin: None }))))
    }

    /// Reads the original lease identity without keeping a borrow across native operations.
    pub fn value(&self) -> Option<RuntimeCellHandle> {
        self.0.borrow().as_ref().map(|lease| lease.value)
    }

    /// Publishes a replacement pin and returns the previous owner for release.
    /// Installation may write and link the pin, but may not reenter argument ownership or PHP.
    pub fn try_pin<E>(
        &self,
        cell: u64,
        staging: *mut c_void,
        install: impl FnOnce(RuntimeCellHandle, *mut c_void, u64, *mut c_void) -> Result<bool, E>,
    ) -> Result<Option<RuntimeCellHandle>, E> {
        let value = {
            let lease = self.0.borrow();
            let Some(lease) = lease.as_ref() else { return Ok(None); };
            if lease.pin.is_some() || lease.value.is_borrowed() { return Ok(None); }
            lease.value
        };
        let pin = Box::new(UnsafeCell::new(ArgumentPin::default()));
        if !install(value, pin.get().cast(), cell, staging)? { return Ok(None); }
        self.0.borrow_mut().as_mut().expect("lease remains live during pin installation").pin = Some(pin);
        Ok(Some(value))
    }

    /// Detaches the last owner, unlinking a published pin before freeing its storage.
    /// The callback must unlink the pin on every outcome and return its owner if still pending.
    pub fn take<E>(
        &self,
        unlink: impl FnOnce(*mut c_void) -> Result<Option<RuntimeCellHandle>, E>,
    ) -> Result<Option<RuntimeCellHandle>, E> {
        let lease = self.0.borrow_mut().take();
        let Some(lease) = lease else { return Ok(None); };
        match lease.pin {
            Some(pin) => unlink(pin.get().cast()),
            None => Ok(Some(lease.value)),
        }
    }
}

impl RuntimeOwners for RuntimeArgumentOwner {
    /// Visits the native pin's actual owner field when a bind has yet to consume it.
    #[allow(unsafe_code)]
    fn visit_owned_slots(&self, visit: &mut dyn FnMut(*const *mut RuntimeCell)) {
        let lease = self.0.borrow();
        if let Some(lease) = lease.as_ref() {
            if let Some(pin) = &lease.pin {
                let slot = unsafe { &raw const (*pin.get()).validation.owner }.cast::<*mut RuntimeCell>();
                if !unsafe { *slot }.is_null() { visit(slot); }
            } else {
                lease.value.visit_owned_slots(visit);
            }
        }
    }
}

#[cfg(test)]
#[allow(unsafe_code)]
mod tests {
    use super::*;

    /// Two independently acquired leases at the same address are matched in order.
    #[test]
    fn unpacked_argument_owners_keep_independent_leases_at_the_same_address() {
        let mut cell = 0u64;
        let value = RuntimeCellHandle::from_raw((&raw mut cell).cast());
        let mut arguments = [(value, None), (value, None), (value, None)];
        let owners = associate_unpacked_argument_owners(
            &mut arguments, [value, value].into_iter().collect(),
            |argument| Some(argument.0), |argument, owner| argument.1 = owner,
        );
        let first = arguments[0].1.as_ref().expect("first argument received the first lease");
        let second = arguments[1].1.as_ref().expect("second argument received the second lease");
        assert!(arguments[2].1.is_none());
        assert_eq!(owners[0].take(|_| Ok::<_, ()>(None)), Ok(Some(value)));
        assert_eq!(first.value(), None);
        assert_eq!(second.value(), Some(value));
        assert_eq!(owners[1].take(|_| Ok::<_, ()>(None)), Ok(Some(value)));
        assert_eq!(second.value(), None);
    }

    /// Pending native pins expose their actual owner field, and native consumption removes it.
    #[test]
    fn pending_argument_pin_owner_slot_disappears_at_native_consumption() {
        let mut cell = 0u64;
        let value = RuntimeCellHandle::from_raw((&raw mut cell).cast());
        let owner = RuntimeArgumentOwner::new(value);
        let mut installed_slot = None;
        let old = owner.try_pin(16, std::ptr::null_mut(), |value, storage, _, _| {
            installed_slot = Some(storage as usize + ArgumentPin::OWNER);
            let record = unsafe { &mut *storage.cast::<ArgumentPin>() };
            record.validation.owner = value.as_ptr() as u64;
            record.validation.kind = ArgumentPin::PENDING as u64;
            Ok::<_, ()>(true)
        });
        assert_eq!(old, Ok(Some(value)));
        let mut slots = Vec::new();
        owner.visit_owned_slots(&mut |slot| {
            assert_eq!(unsafe { *slot }, value.as_ptr());
            slots.push(slot as usize);
        });
        assert_eq!(slots, [installed_slot.expect("the installer ran")],
            "only the native pin field owns the transferred source lease");
        // This is the native activate transition, which clears before releasing the source.
        {
            let mut lease = owner.0.borrow_mut();
            let pin = lease.as_mut().and_then(|lease| lease.pin.as_deref_mut())
                .expect("the installed pin is still owned");
            let record = pin.get_mut();
            record.validation.owner = 0;
            record.validation.kind = ArgumentPin::ACTIVE as u64;
        }
        owner.visit_owned_slots(&mut |_| panic!("the consumed pin and stale descriptor own no value"));
        assert_eq!(owner.take(|_| Ok::<_, ()>(None)), Ok(None));
        assert_eq!(owner.take(|_| panic!("the pin was already detached")), Ok::<_, ()>(None));
    }
}
