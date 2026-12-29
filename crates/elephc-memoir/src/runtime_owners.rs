//! Purpose:
//! Owns opaque native cell handles, runtime owner slots and protected retirement.
//!
//! Called from:
//! - Magician's scope, interpreter, and the eval FFI adapters.
//!
//! Key details:
//! - Handles carry Rust-only result provenance; native ABI slots contain raw pointers only.
//! - Copying a handle does not retain its cell. Borrowed reads must acquire a lease before cleanup.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    ffi::c_void,
    hash::Hash,
};

/// Opaque pointer to an elephc runtime cell.
pub type RuntimeCell = c_void;

/// Common unary, binary and short argument lists fit on the activation stack.
const INLINE_OPERAND_CAPACITY: usize = 4;

/// Lends scratch slots for a known number of operands, spilling large lists to the heap.
pub fn with_runtime_operand_slots<R>(
    count: usize,
    consume: impl FnOnce(&mut [RuntimeCellHandle]) -> R,
) -> R {
    with_inline_runtime_storage(count, RuntimeOwnerSlot::vacant(), consume)
}

/// Projects borrowed operands to a contiguous array of native ABI pointers for one call.
pub fn with_runtime_abi_operands<R>(
    cells: &[RuntimeCellHandle],
    consume: impl FnOnce(&[*mut RuntimeCell]) -> R,
) -> R {
    with_inline_runtime_storage(cells.len(), std::ptr::null_mut(), |slots| {
        for (slot, cell) in slots.iter_mut().zip(cells) {
            *slot = cell.as_ptr();
        }
        consume(slots)
    })
}

/// Uses stack storage up to the shared operand capacity and a vector above it.
fn with_inline_runtime_storage<T: Copy, R>(
    count: usize,
    vacant: T,
    consume: impl FnOnce(&mut [T]) -> R,
) -> R {
    let mut inline = [vacant; INLINE_OPERAND_CAPACITY];
    if let Some(slots) = inline.get_mut(..count) {
        consume(slots)
    } else {
        consume(&mut vec![vacant; count])
    }
}

/// Materializes an owner inventory before invoking any callback that can collect.
pub fn with_runtime_operand_owners<R>(
    cells: impl IntoIterator<Item = RuntimeCellHandle>,
    consume: impl FnOnce(&[RuntimeOwnerSlot]) -> R,
) -> R {
    let mut owners = cells.into_iter().map(RuntimeOwnerSlot::new);
    if owners.size_hint().0 > INLINE_OPERAND_CAPACITY {
        return consume(&owners.collect::<Vec<_>>());
    }

    let mut inline: [_; INLINE_OPERAND_CAPACITY] = std::array::from_fn(|_| RuntimeOwnerSlot::empty());
    for index in 0..inline.len() {
        let Some(owner) = owners.next() else {
            return consume(&inline[..index]);
        };
        inline[index] = owner;
    }
    if let Some(extra) = owners.next() {
        consume(&inline.into_iter().chain([extra]).chain(owners).collect::<Vec<_>>())
    } else {
        consume(&inline)
    }
}

/// Detached cell owners that must be retired as one explicit cleanup batch.
#[derive(Default)]
#[must_use = "detached runtime owners must be transferred or released"]
pub struct RuntimeOwnerBatch {
    first: Option<RuntimeOwnerSlot>,
    rest: Vec<RuntimeOwnerSlot>,
}

/// A persistent LIFO operand inventory whose live fields remain visible to the collector.
#[derive(Default)]
pub struct RuntimeOwnerStack {
    cells: Vec<RuntimeOwnerSlot>,
}

impl RuntimeOwnerBatch {
    /// Creates an empty detached batch.
    pub const fn empty() -> Self {
        Self { first: None, rest: Vec::new() }
    }

    /// Collects detached owners in their semantic acquisition order.
    #[inline]
    pub fn new(cells: impl IntoIterator<Item = RuntimeCellHandle>) -> Self {
        Self::from_slots(cells.into_iter().map(RuntimeOwnerSlot::new))
    }

    /// Holds the common single-slot retirement inline and preserves full batch order.
    #[inline]
    fn from_slots(slots: impl IntoIterator<Item = RuntimeOwnerSlot>) -> Self {
        let mut slots = slots.into_iter();
        Self { first: slots.next(), rest: slots.collect() }
    }

    /// Walks the immutable topology while individual owner fields are taken.
    #[inline]
    fn slots(&self) -> impl DoubleEndedIterator<Item = &RuntimeOwnerSlot> {
        self.first.iter().chain(&self.rest)
    }

    /// Reports whether the batch carries no cleanup obligations.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.first.is_none()
    }

    /// Returns the number of detached cleanup obligations.
    #[inline]
    pub fn len(&self) -> usize {
        usize::from(self.first.is_some()) + self.rest.len()
    }

    /// Borrows the detached owners without transferring the batch obligation.
    #[inline]
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = RuntimeCellHandle> + '_ {
        self.slots()
            .map(RuntimeOwnerSlot::borrowed)
            .filter(|cell| !cell.is_null())
    }

    /// Reports whether this detached inventory already carries the same cell obligation.
    pub fn contains(&self, cell: &RuntimeCellHandle) -> bool {
        self.slots().any(|owner| owner.borrowed() == *cell)
    }

    /// Appends another detached inventory without releasing between batches.
    pub fn extend(&mut self, cells: impl IntoIterator<Item = RuntimeCellHandle>) {
        let mut slots = cells.into_iter().map(RuntimeOwnerSlot::new);
        if self.first.is_none() {
            self.first = slots.next();
        }
        self.rest.extend(slots);
    }

    /// Appends one detached owner at the end of the semantic acquisition order.
    pub fn push(&mut self, cell: RuntimeCellHandle) {
        let slot = RuntimeOwnerSlot::new(cell);
        if self.first.is_none() {
            self.first = Some(slot);
        } else {
            self.rest.push(slot);
        }
    }

    /// Moves an independent lease into this batch while leaving its source usable as a borrow.
    pub fn capture(&mut self, cell: &mut RuntimeCellHandle) {
        if !cell.is_borrowed() && !cell.is_null() {
            self.push(*cell);
            *cell = cell.borrowed();
        }
    }

    /// Detaches the newest outstanding owner while preserving every older batch slot.
    pub fn pop(&mut self) -> Option<RuntimeCellHandle> {
        while let Some(slot) = self.rest.pop() {
            if let Some(cell) = slot.take_optional() {
                return Some(cell);
            }
        }
        self.first.take().and_then(|slot| slot.take_optional())
    }

    /// Moves the newest queued owner into a vacant, collector-visible slot.
    pub fn pop_into(&mut self, current: &RuntimeOwnerSlot) -> bool {
        debug_assert!(current.is_empty(), "the previous walk owner must already be retired");
        let Some(value) = self.pop() else { return false; };
        current.publish(value);
        true
    }

    /// Detaches one indexed owner while preserving the batch's stable inventory shape.
    #[inline]
    pub fn take_at(&self, index: usize) -> Option<RuntimeCellHandle> {
        match index {
            0 => self.first.as_ref(),
            _ => self.rest.get(index - 1),
        }.and_then(RuntimeOwnerSlot::take_optional)
    }

    /// Appends another detached batch without exposing either inventory as raw handles.
    pub fn append(&mut self, mut other: Self) {
        if self.first.is_none() {
            *self = other;
        } else if let Some(first) = other.first.take() {
            self.rest.push(first);
            self.rest.append(&mut other.rest);
        }
    }

    /// Transfers every outstanding owner to one lower-level batch adapter.
    pub fn transfer(self) -> Vec<RuntimeCellHandle> {
        self.slots()
            .filter_map(RuntimeOwnerSlot::take_optional)
            .collect()
    }

    /// Retires every owner under an explicit ordering and error policy.
    pub fn release<E>(
        &self,
        order: ReleaseOrder,
        errors: CleanupErrorPolicy,
        mut release: impl FnMut(RuntimeCellHandle) -> Result<(), E>,
    ) -> Result<(), E> {
        let retire = |slot: &RuntimeOwnerSlot| slot.take_optional().map_or(Ok(()), &mut release);
        match order {
            ReleaseOrder::Forward => release_in_order(self.slots(), errors, retire),
            ReleaseOrder::Reverse => release_in_order(self.slots().rev(), errors, retire),
        }
    }

    /// Retires the batch before transferring a rooted result, discarding it on cleanup failure.
    pub fn finish<E>(
        &self,
        operation: Result<(), E>,
        result: &RuntimeOwnerSlot,
        order: ReleaseOrder,
        errors: CleanupErrorPolicy,
        mut release: impl FnMut(RuntimeCellHandle) -> Result<(), E>,
    ) -> Result<RuntimeCellHandle, E> {
        let cleanup = self.release(order, errors, &mut release);
        result.finish(operation.and(cleanup), release)
    }
}

impl RuntimeOwnerStack {
    /// Creates an empty persistent owner stack.
    pub const fn empty() -> Self { Self { cells: Vec::new() } }

    /// Returns the number of operand slots currently on the stack.
    pub fn len(&self) -> usize { self.cells.len() }

    /// Reports whether the operand stack contains no slots.
    pub fn is_empty(&self) -> bool { self.cells.is_empty() }

    /// Pushes one owned operand onto the collector-visible stack.
    pub fn push(&mut self, cell: RuntimeCellHandle) {
        self.cells.push(RuntimeOwnerSlot::new(cell));
    }

    /// Detaches and removes the newest owned operand.
    pub fn pop(&mut self) -> Option<RuntimeCellHandle> {
        self.cells.pop().and_then(|slot| slot.take_optional())
    }

    /// Borrows the newest operand without transferring its cleanup obligation.
    pub fn last(&self) -> Option<RuntimeCellHandle> {
        self.cells.last().and_then(|slot| {
            let cell = slot.borrowed();
            (!cell.is_null()).then_some(cell)
        })
    }

    /// Detaches a suffix as one rooted cleanup or argument-transfer batch.
    pub fn split_off(&mut self, at: usize) -> RuntimeOwnerBatch {
        RuntimeOwnerBatch::from_slots(self.cells.split_off(at))
    }
}

impl From<Vec<RuntimeCellHandle>> for RuntimeOwnerBatch {
    /// Wraps an existing detached inventory without copying its owner handles.
    fn from(cells: Vec<RuntimeCellHandle>) -> Self {
        Self::new(cells)
    }
}

impl From<Option<RuntimeCellHandle>> for RuntimeOwnerBatch {
    /// Adopts a single displaced owner without allocating.
    fn from(cell: Option<RuntimeCellHandle>) -> Self {
        Self { first: cell.map(RuntimeOwnerSlot::new), rest: Vec::new() }
    }
}

impl FromIterator<RuntimeCellHandle> for RuntimeOwnerBatch {
    /// Collects an iterator directly into an explicit detached-owner batch.
    #[inline]
    fn from_iter<T: IntoIterator<Item = RuntimeCellHandle>>(iter: T) -> Self {
        Self::new(iter)
    }
}

impl IntoIterator for RuntimeOwnerBatch {
    type Item = RuntimeCellHandle;
    type IntoIter = std::vec::IntoIter<RuntimeCellHandle>;

    /// Transfers the detached obligations to a consumer that owns their cleanup protocol.
    fn into_iter(self) -> Self::IntoIter {
        self.transfer().into_iter()
    }
}

impl RuntimeOwners for RuntimeOwnerBatch {
    /// Visits outstanding slot fields so callback-driven collection sees every unretired owner.
    fn visit_owned_slots(&self, visit: &mut dyn FnMut(*const *mut RuntimeCell)) {
        self.first.visit_owned_slots(visit);
        self.rest.visit_owned_slots(visit);
    }
}

impl RuntimeOwners for RuntimeOwnerStack {
    /// Visits the actual operand slots while the VM stack shape is frozen.
    fn visit_owned_slots(&self, visit: &mut dyn FnMut(*const *mut RuntimeCell)) {
        self.cells.visit_owned_slots(visit);
    }
}

/// Whether a persistent record must retire its runtime cell or merely observes another owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuntimeCellOwnership {
    /// Another stable record owns the runtime reference.
    Borrowed,
    /// This record carries one cleanup obligation.
    Owned,
}

/// Wraps a runtime pointer and records whether an expression borrows an existing owner's cell.
#[derive(Clone, Copy, Debug)]
pub struct RuntimeCellHandle {
    ptr: *mut RuntimeCell,
    borrowed: bool,
}

impl RuntimeCellHandle {
    /// Accepts ownership transferred through a raw runtime-cell pointer.
    ///
    /// Storage lookup paths must explicitly mark their returned view as borrowed.
    #[inline]
    pub const fn from_raw(ptr: *mut RuntimeCell) -> Self {
        Self { ptr, borrowed: false }
    }

    /// Returns the raw runtime-cell pointer for ABI calls back into elephc.
    #[inline]
    pub const fn as_ptr(self) -> *mut RuntimeCell {
        self.ptr
    }

    /// Borrows the actual pointer field for a pure collector owner-slot callback.
    /// The enclosing owner must stay immobile and unchanged through the callback.
    #[inline]
    pub fn owner_slot(&self) -> *const *mut RuntimeCell {
        &self.ptr
    }

    /// Returns true when this handle does not reference a runtime cell.
    #[inline]
    pub const fn is_null(self) -> bool {
        self.ptr.is_null()
    }

    /// Marks a storage read as borrowed without changing the runtime reference count.
    #[inline]
    pub const fn borrowed(self) -> Self {
        Self { borrowed: true, ..self }
    }

    /// Normalizes one handle as an owning lease or a borrowed observation.
    ///
    /// Callers selecting `Owned` must already hold the cleanup obligation represented by the
    /// handle. This changes only publication metadata and never acquires a runtime reference.
    #[inline]
    pub const fn for_ownership(self, ownership: RuntimeCellOwnership) -> Self {
        match ownership {
            RuntimeCellOwnership::Borrowed => self.borrowed(),
            RuntimeCellOwnership::Owned => Self {
                borrowed: false,
                ..self
            },
        }
    }

    /// Returns whether the expression must retain this cell before consuming it.
    #[inline]
    pub const fn is_borrowed(self) -> bool {
        self.borrowed
    }
}

impl PartialEq for RuntimeCellHandle {
    /// Compares cell identity independently of how the current expression obtained its handle.
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        self.ptr == other.ptr
    }
}

impl Eq for RuntimeCellHandle {}

/// Send-safe storage for one owned runtime cell behind a process-global mutex.
///
/// The pointer is kept as an address so the container remains `Send` without claiming that
/// arbitrary runtime cells may be dereferenced from another thread. Consumers may borrow the
/// address for lookup or transfer the original cleanup obligation after removing the record.
#[derive(Debug, PartialEq, Eq)]
pub struct RuntimeAddressOwner {
    address: usize,
}

impl RuntimeAddressOwner {
    /// Erases one owned handle for storage in a Send-safe process registry.
    pub fn new(owner: RuntimeCellHandle) -> Self {
        debug_assert!(!owner.is_borrowed(), "a process registry requires an owned runtime cell");
        Self { address: owner.as_ptr() as usize }
    }

    /// Returns whether this record owns the same runtime-cell address.
    pub fn matches(&self, cell: RuntimeCellHandle) -> bool {
        self.address == cell.as_ptr() as usize
    }

    /// Lends the stored cell without transferring its cleanup obligation.
    pub fn borrowed(&self) -> RuntimeCellHandle {
        RuntimeCellHandle::from_raw(self.address as *mut RuntimeCell).borrowed()
    }

    /// Restores the owned handle after the enclosing registry detached this record.
    pub fn into_owned(self) -> RuntimeCellHandle {
        RuntimeCellHandle::from_raw(self.address as *mut RuntimeCell)
    }
}

/// One actual Rust owner whose address remains stable across the native call and cleanup.
pub struct RuntimeOwnerSlot(Cell<RuntimeCellHandle>);

/// One source cell that may be transferred unchanged or replaced by a transformed result.
///
/// Both slots stay address-stable while the caller publishes this record as a runtime owner
/// frame. Installing the replacement before retiring the original keeps the transformed result
/// visible if cleanup executes PHP or suspends the current worker.
pub struct RuntimeOwnerReplacement {
    original: RuntimeOwnerSlot,
    replacement: RuntimeOwnerSlot,
}

// Every mutation is one complete `Cell::replace`, so unwinding can observe only the old or
// new owner record, never a partially published cleanup obligation.
impl std::panic::RefUnwindSafe for RuntimeOwnerSlot {}
impl std::panic::UnwindSafe for RuntimeOwnerSlot {}

/// Borrows actual owning fields while a frozen activation cannot mutate its inventory.
pub trait RuntimeOwners {
    /// Reports each independent lease without acquiring a reference or executing PHP.
    fn visit_owned_slots(&self, visit: &mut dyn FnMut(*const *mut RuntimeCell));
}

impl RuntimeOwners for RuntimeCellHandle {
    /// Borrowed metadata contributes no owner beyond its original storage slot.
    fn visit_owned_slots(&self, visit: &mut dyn FnMut(*const *mut RuntimeCell)) {
        if !self.is_borrowed() && !self.is_null() { visit(self.owner_slot()); }
    }
}

impl<T: RuntimeOwners> RuntimeOwners for [T] {
    /// Walks the actual stable element fields rather than copying pointer values.
    fn visit_owned_slots(&self, visit: &mut dyn FnMut(*const *mut RuntimeCell)) {
        for owner in self { owner.visit_owned_slots(visit); }
    }
}

impl<T: RuntimeOwners> RuntimeOwners for Vec<T> {
    /// Borrows vector storage, whose shape remains immutable through the guarded operation.
    fn visit_owned_slots(&self, visit: &mut dyn FnMut(*const *mut RuntimeCell)) {
        self.as_slice().visit_owned_slots(visit);
    }
}

impl<T: RuntimeOwners> RuntimeOwners for VecDeque<T> {
    /// Walks the live slots in queue order while the consuming activation is suspended.
    fn visit_owned_slots(&self, visit: &mut dyn FnMut(*const *mut RuntimeCell)) {
        let (first, second) = self.as_slices();
        first.visit_owned_slots(visit);
        second.visit_owned_slots(visit);
    }
}

impl<T: RuntimeOwners + ?Sized> RuntimeOwners for &T {
    /// Forwards a borrowed inventory while preserving every original slot identity.
    fn visit_owned_slots(&self, visit: &mut dyn FnMut(*const *mut RuntimeCell)) {
        (**self).visit_owned_slots(visit);
    }
}

impl<A: RuntimeOwners, B: RuntimeOwners> RuntimeOwners for (A, B) {
    /// Combines separate owner inventories without introducing duplicate leases.
    fn visit_owned_slots(&self, visit: &mut dyn FnMut(*const *mut RuntimeCell)) {
        self.0.visit_owned_slots(visit);
        self.1.visit_owned_slots(visit);
    }
}

impl<T: RuntimeOwners> RuntimeOwners for Option<T> {
    /// An absent result or failed operation contributes no owning field.
    fn visit_owned_slots(&self, visit: &mut dyn FnMut(*const *mut RuntimeCell)) {
        if let Some(owner) = self { owner.visit_owned_slots(visit); }
    }
}

impl RuntimeOwnerSlot {
    /// Returns the borrowed null sentinel used for a slot without an owner.
    #[inline]
    fn vacant() -> RuntimeCellHandle {
        RuntimeCellHandle::from_raw(std::ptr::null_mut()).borrowed()
    }

    /// Creates an owner slot that currently publishes no cleanup obligation.
    #[inline]
    pub fn empty() -> Self {
        Self::new(Self::vacant())
    }

    /// Moves one cleanup obligation, preserving borrowed provenance when no lease exists.
    #[inline]
    pub fn new(value: RuntimeCellHandle) -> Self { Self(Cell::new(value)) }

    /// Classifies one persistent record as an owner or observer without exposing handle flags.
    #[inline]
    pub fn for_ownership(value: RuntimeCellHandle, ownership: RuntimeCellOwnership) -> Self {
        Self::new(value.for_ownership(ownership))
    }

    /// Lends the cell to a native consumer without transferring its owning lease.
    #[inline]
    pub fn borrowed(&self) -> RuntimeCellHandle { self.0.get().borrowed() }

    /// Reports the stored cleanup obligation without acquiring another runtime reference.
    #[inline]
    pub fn ownership(&self) -> RuntimeCellOwnership {
        if self.0.get().is_borrowed() {
            RuntimeCellOwnership::Borrowed
        } else {
            RuntimeCellOwnership::Owned
        }
    }

    /// Moves a lease to an existing observer of the same cell without changing its refcount.
    pub fn transfer_to_observer(&self, observer: &Self) -> bool {
        if self.ownership() != RuntimeCellOwnership::Owned
            || observer.ownership() != RuntimeCellOwnership::Borrowed
            || observer.borrowed() != self.borrowed()
        {
            return false;
        }
        observer.0.set(self.take());
        true
    }

    /// Detaches the owner before release can execute PHP or suspend again.
    #[inline]
    pub fn take(&self) -> RuntimeCellHandle {
        self.0.replace(Self::vacant())
    }

    /// Detaches the owner while representing an already-empty slot as `None`.
    #[inline]
    pub fn take_optional(&self) -> Option<RuntimeCellHandle> {
        let value = self.take();
        (!value.is_null()).then_some(value)
    }

    /// Publishes an optional replacement before returning the detached previous obligation.
    #[inline]
    pub fn replace(&self, value: Option<RuntimeCellHandle>) -> Option<RuntimeCellHandle> {
        let value = value.unwrap_or_else(Self::vacant);
        let previous = self.0.replace(value);
        (!previous.is_null()).then_some(previous)
    }

    /// Publishes a cell in a vacant slot before subsequent operations can reenter.
    #[inline]
    pub fn publish(&self, value: RuntimeCellHandle) {
        debug_assert!(self.is_empty(), "a live owner must be detached before publication");
        self.0.set(value);
    }

    /// Updates an existing owner after a mutation returned its receiver without a new lease.
    #[inline]
    pub fn update_receiver(&self, receiver: RuntimeCellHandle) {
        debug_assert!(!self.is_empty() && !self.0.get().is_borrowed());
        self.0.set(receiver.for_ownership(RuntimeCellOwnership::Owned));
    }

    /// Publishes a completed mutation before retiring each independently owned operand.
    pub fn complete_receiver_update<E>(
        &self,
        mutation: Result<RuntimeCellHandle, E>,
        operands: impl IntoIterator<Item = RuntimeCellHandle>,
        release: impl FnMut(RuntimeCellHandle) -> Result<(), E>,
    ) -> Result<(), E> {
        let operation = mutation.map(|receiver| self.update_receiver(receiver));
        release_staged_cells(operation, operands, release)
    }

    /// Transfers the result lease or discards it when construction or cleanup failed.
    pub fn finish<E>(
        &self,
        operation: Result<(), E>,
        release: impl FnOnce(RuntimeCellHandle) -> Result<(), E>,
    ) -> Result<RuntimeCellHandle, E> {
        let output = self.take();
        if operation.is_err() && !output.is_null() && !output.is_borrowed() {
            let _ = release(output);
        }
        operation.map(|()| output)
    }

    /// Completes an optional result without exposing the vacant-slot representation.
    pub fn finish_optional<E>(
        &self,
        operation: Result<(), E>,
        release: impl FnOnce(RuntimeCellHandle) -> Result<(), E>,
    ) -> Result<Option<RuntimeCellHandle>, E> {
        self.finish(operation, release).map(|output| (!output.is_null()).then_some(output))
    }

    /// Reports whether this slot has already relinquished its lease.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.0.get().is_null()
    }
}

impl RuntimeOwnerReplacement {
    /// Starts one replacement transaction while preserving the original handle's provenance.
    pub fn new(original: RuntimeCellHandle) -> Self {
        debug_assert!(!original.is_null());
        Self {
            original: RuntimeOwnerSlot::new(original),
            replacement: RuntimeOwnerSlot::empty(),
        }
    }

    /// Lends the original cell to the transformation without moving its cleanup obligation.
    pub fn borrowed(&self) -> RuntimeCellHandle {
        self.original.borrowed()
    }

    /// Transfers an unchanged result, or publishes and returns its distinct replacement.
    ///
    /// The operation error wins when no result was produced. A cleanup failure discards one
    /// already-published replacement before it escapes. Borrowed distinct results acquire their
    /// own lease before the original owner is retired.
    pub fn finish<E, S>(
        &self,
        result: Result<RuntimeCellHandle, E>,
        state: &mut S,
        acquire: impl FnOnce(&mut S, RuntimeCellHandle) -> Result<RuntimeCellHandle, E>,
        release: impl FnMut(&mut S, RuntimeCellHandle) -> Result<(), E>,
    ) -> Result<RuntimeCellHandle, E> {
        self.finish_optional(result.map(Some), state, acquire, release)
            .map(|output| output.expect("a successful transformation publishes one cell"))
    }

    /// Transfers a returned lease or retires the source when the operation returns no cell.
    /// A borrowed alias reuses the source owner. An independently acquired alias owns its own lease.
    pub fn finish_optional<E, S>(
        &self,
        result: Result<Option<RuntimeCellHandle>, E>,
        state: &mut S,
        acquire: impl FnOnce(&mut S, RuntimeCellHandle) -> Result<RuntimeCellHandle, E>,
        mut release: impl FnMut(&mut S, RuntimeCellHandle) -> Result<(), E>,
    ) -> Result<Option<RuntimeCellHandle>, E> {
        if matches!(result, Ok(Some(result)) if result.is_borrowed() && result == self.original.borrowed()) {
            let original = self.original.take();
            return if original.is_borrowed() {
                acquire(state, original).map(Some)
            } else {
                Ok(Some(original))
            };
        }
        let operation = result.and_then(|result| {
            if let Some(result) = result {
                let replacement = if result.is_borrowed() { acquire(state, result)? } else { result };
                debug_assert!(!replacement.is_null() && !replacement.is_borrowed());
                self.replacement.publish(replacement);
            }
            Ok(())
        });
        let cleanup = self
            .original
            .take_optional()
            .map_or(Ok(()), |original| {
                if original.is_borrowed() {
                    Ok(())
                } else {
                    release(state, original)
                }
            });

        self.replacement.finish_optional(operation.and(cleanup), |cell| release(state, cell))
    }
}

impl Default for RuntimeOwnerSlot {
    /// Starts with no owner so resource records can fill their slots transactionally.
    fn default() -> Self { Self::empty() }
}

impl RuntimeOwners for RuntimeOwnerSlot {
    /// Resolves the actual pointer field during a pure collector visit.
    #[allow(unsafe_code)]
    fn visit_owned_slots(&self, visit: &mut dyn FnMut(*const *mut RuntimeCell)) {
        let cell = self.0.get();
        if !cell.is_borrowed() && !cell.is_null() {
            // A raw field address does not borrow the Cell's contents. The consumer may
            // only read it while this slot stays immobile and unchanged.
            visit(unsafe { &raw const (*self.0.as_ptr()).ptr });
        }
    }
}

impl RuntimeOwners for RuntimeOwnerReplacement {
    /// Visits the original and any published replacement as two distinct owner fields.
    fn visit_owned_slots(&self, visit: &mut dyn FnMut(*const *mut RuntimeCell)) {
        self.original.visit_owned_slots(visit);
        self.replacement.visit_owned_slots(visit);
    }
}

/// Persistent keyed owners with centralized distinct replacement and teardown transfer.
#[derive(Default)]
pub struct RuntimeOwnerMap<K> {
    entries: HashMap<K, RuntimeCellHandle>,
}

impl<K: Eq + Hash> RuntimeOwnerMap<K> {
    /// Returns whether the persistent inventory owns no cells.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Returns whether an owner is stored under the exact key.
    pub fn contains_key(&self, key: &K) -> bool {
        self.entries.contains_key(key)
    }

    /// Borrows the stored owner record without acquiring another runtime reference.
    pub fn get(&self, key: &K) -> Option<&RuntimeCellHandle> {
        self.entries.get(key)
    }

    /// Iterates stable key and owner references while the map remains immutable.
    pub fn iter(&self) -> impl Iterator<Item = (&K, &RuntimeCellHandle)> {
        self.entries.iter()
    }

    /// Inserts a new owner when the caller has already proven the key is vacant.
    pub fn insert(&mut self, key: K, value: RuntimeCellHandle) {
        assert!(
            !self.entries.contains_key(&key),
            "RuntimeOwnerMap::insert requires a vacant key"
        );
        self.entries.insert(key, value);
    }

    /// Publishes a replacement and returns only a displaced distinct cleanup obligation.
    pub fn replace_distinct(
        &mut self,
        key: K,
        value: RuntimeCellHandle,
    ) -> Option<RuntimeCellHandle> {
        self.entries
            .insert(key, value)
            .filter(|previous| *previous != value)
    }

    /// Detaches every persistent owner before release callbacks can reenter its consumer.
    pub fn take_all(&mut self) -> RuntimeOwnerBatch {
        RuntimeOwnerBatch::new(self.entries.drain().map(|(_, cell)| cell))
    }
}

impl<K> RuntimeOwners for RuntimeOwnerMap<K> {
    /// Visits the actual map value slots while the inventory stays immutable.
    fn visit_owned_slots(&self, visit: &mut dyn FnMut(*const *mut RuntimeCell)) {
        for cell in self.entries.values() {
            cell.visit_owned_slots(visit);
        }
    }
}

/// Persistent keyed owners paired with consumer-defined lifetime metadata.
pub struct RuntimeOwnerRecordMap<K, M> {
    entries: HashMap<K, (RuntimeCellHandle, M)>,
}

impl<K: Eq + Hash, M> RuntimeOwnerRecordMap<K, M> {
    /// Returns whether no owner records remain published.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Returns whether an owner record exists under the exact key.
    pub fn contains_key(&self, key: &K) -> bool {
        self.entries.contains_key(key)
    }

    /// Borrows the consumer metadata while the map retains its paired cell owner.
    pub fn metadata(&self, key: &K) -> Option<&M> {
        self.entries.get(key).map(|(_, metadata)| metadata)
    }

    /// Publishes one owner and its inseparable consumer metadata under a vacant key.
    pub fn insert(&mut self, key: K, owner: RuntimeCellHandle, metadata: M) {
        assert!(
            !self.entries.contains_key(&key),
            "RuntimeOwnerRecordMap::insert requires a vacant key"
        );
        self.entries.insert(key, (owner, metadata));
    }

    /// Detaches every owner and metadata record before callback-sensitive teardown.
    pub fn take_all(&mut self) -> RuntimeOwnerRecords<M> {
        RuntimeOwnerRecords {
            entries: self.entries.drain().map(|(_, (cell, metadata))| {
                (RuntimeOwnerSlot::new(cell), Cell::new(Some(metadata)))
            }).collect(),
        }
    }
}

impl<K, M> Default for RuntimeOwnerRecordMap<K, M> {
    /// Starts with no published owner records.
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
        }
    }
}

impl<K, M> RuntimeOwners for RuntimeOwnerRecordMap<K, M> {
    /// Visits only the owned cell half of each record, never opaque metadata.
    fn visit_owned_slots(&self, visit: &mut dyn FnMut(*const *mut RuntimeCell)) {
        for (cell, _) in self.entries.values() {
            cell.visit_owned_slots(visit);
        }
    }
}

/// Detached owner records that keep outstanding cell leases visible during paired cleanup.
pub struct RuntimeOwnerRecords<M> {
    entries: Vec<(RuntimeOwnerSlot, Cell<Option<M>>)>,
}

impl<M> RuntimeOwnerRecords<M> {
    /// Reports whether the detached inventory has any slots to publish.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Transfers one lease and its metadata at a time through the caller's cleanup operation.
    pub fn retire<P>(
        &self,
        mut pending: P,
        mut release: impl FnMut(RuntimeCellHandle, M, P) -> P,
    ) -> P {
        for (cell, metadata) in &self.entries {
            if let Some(metadata) = metadata.take() {
                pending = release(cell.take(), metadata, pending);
            }
        }
        pending
    }
}

impl<M> RuntimeOwners for RuntimeOwnerRecords<M> {
    /// Publishes live cell slots while leaving the associated metadata opaque.
    fn visit_owned_slots(&self, visit: &mut dyn FnMut(*const *mut RuntimeCell)) {
        for (cell, _) in &self.entries {
            cell.visit_owned_slots(visit);
        }
    }
}

/// Keyed runtime owners whose lookup, traversal and teardown preserve insertion order.
pub struct RuntimeOrderedOwnerMap<K> {
    entries: Vec<(K, RuntimeOwnerSlot)>,
}

impl<K: Eq> RuntimeOrderedOwnerMap<K> {
    /// Publishes an owner under a vacant key or returns the incoming lease on collision.
    pub fn insert(&mut self, key: K, owner: RuntimeCellHandle) -> Option<RuntimeCellHandle> {
        if self.entries.iter().any(|(stored, _)| *stored == key) {
            return Some(owner);
        }
        self.entries.push((key, RuntimeOwnerSlot::new(owner)));
        None
    }

    /// Detaches one owner without reordering the surviving entries.
    pub fn remove(&mut self, key: &K) -> Option<RuntimeCellHandle> {
        let index = self.entries.iter().position(|(stored, _)| stored == key)?;
        self.entries.remove(index).1.take_optional()
    }
}

impl<K> RuntimeOrderedOwnerMap<K> {
    /// Reports whether the inventory has no registered keys.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Borrows one owner by its insertion position for collector child enumeration.
    pub fn get(&self, index: usize) -> Option<RuntimeCellHandle> {
        self.entries.get(index).map(|(_, owner)| owner.borrowed())
    }

    /// Exposes active keys in insertion order without exposing their owner fields.
    pub fn keys(&self) -> impl Iterator<Item = &K> {
        self.entries.iter().map(|(key, _)| key)
    }

    /// Transfers the complete inventory to a cleanup batch in insertion order.
    pub fn into_owned(self) -> RuntimeOwnerBatch {
        RuntimeOwnerBatch::from_slots(self.entries.into_iter()
            .map(|(_, owner)| owner)
            .filter(|owner| !owner.is_empty()))
    }
}

impl<K> Default for RuntimeOrderedOwnerMap<K> {
    /// Starts with no registered owner slots.
    fn default() -> Self {
        Self { entries: Vec::new() }
    }
}

/// Activation-owned cells whose clones are read-only snapshots, never duplicate owners.
#[derive(Debug)]
pub struct RuntimeOwnerList {
    cells: Vec<RuntimeCellHandle>,
    owns_cells: bool,
}

impl RuntimeOwnerList {
    /// Creates the one activation record responsible for retiring these cells.
    pub fn new(owners: RuntimeOwnerBatch) -> Self {
        Self {
            cells: owners.transfer(),
            owns_cells: true,
        }
    }

    /// Borrows one cell without transferring the activation's cleanup obligation.
    pub fn get(&self, index: usize) -> Option<RuntimeCellHandle> {
        self.cells.get(index).copied().map(RuntimeCellHandle::borrowed)
    }

    /// Transfers owned cells to activation cleanup and leaves snapshots empty-handed.
    pub fn into_owned(mut self) -> RuntimeOwnerBatch {
        if self.owns_cells {
            self.owns_cells = false;
            RuntimeOwnerBatch::from(std::mem::take(&mut self.cells))
        } else {
            RuntimeOwnerBatch::empty()
        }
    }
}

impl Clone for RuntimeOwnerList {
    /// Copies lookup metadata while keeping the cleanup obligation on the original record.
    fn clone(&self) -> Self {
        Self {
            cells: self.cells.clone(),
            owns_cells: false,
        }
    }
}

impl PartialEq for RuntimeOwnerList {
    /// Compares PHP-visible argument cells independently of snapshot ownership provenance.
    fn eq(&self, other: &Self) -> bool {
        self.cells == other.cells
    }
}

impl Eq for RuntimeOwnerList {}

impl RuntimeOwners for RuntimeOwnerList {
    /// Snapshot lists expose no owners; the original activation exposes every live cell slot.
    fn visit_owned_slots(&self, visit: &mut dyn FnMut(*const *mut RuntimeCell)) {
        if self.owns_cells {
            self.cells.visit_owned_slots(visit);
        }
    }
}

/// Active persistent owner metadata plus the exact restoration history beneath it.
pub struct RuntimeOwnerHistory<T> {
    active: Option<T>,
    stack: Vec<Option<T>>,
}

impl<T: Copy> RuntimeOwnerHistory<T> {
    /// Reports whether neither the active record nor any saved predecessor owns a value.
    pub fn is_empty(&self) -> bool {
        self.active.is_none() && self.stack.iter().all(Option::is_none)
    }

    /// Installs a replacement and saves the prior active record for restoration.
    pub fn push(&mut self, replacement: Option<T>) -> Option<T> {
        let previous = self.active;
        self.stack.push(previous);
        self.active = replacement;
        previous
    }

    /// Restores the preceding record and returns the discarded active record.
    pub fn restore(&mut self) -> Option<T> {
        let discarded = self.active.take();
        self.active = self.stack.pop().flatten();
        discarded
    }

    /// Returns the active record without transferring its cleanup obligation.
    pub const fn current(&self) -> Option<T> {
        self.active
    }

    /// Temporarily detaches the active record without altering restoration history.
    pub fn suspend(&mut self) -> Option<T> {
        self.active.take()
    }

    /// Restores a suspended record unless a nested callback already installed another.
    pub fn resume(&mut self, suspended: T) -> Option<T> {
        if self.active.is_none() {
            self.active = Some(suspended);
            None
        } else {
            Some(suspended)
        }
    }

    /// Detaches the active record and every saved predecessor before cleanup can reenter.
    pub fn take_all(&mut self) -> Vec<T> {
        self.active
            .take()
            .into_iter()
            .chain(self.stack.drain(..).flatten())
            .collect()
    }
}

impl<T> Default for RuntimeOwnerHistory<T> {
    /// Starts with neither an active owner record nor saved predecessors.
    fn default() -> Self {
        Self {
            active: None,
            stack: Vec::new(),
        }
    }
}

/// Releases every argument in caller order while preserving an invocation's rooted result.
///
/// The caller keeps the result and argument slots visible to any collector invoked by
/// `release`. An invocation error wins over cleanup errors. Otherwise the first cleanup
/// error wins and the unpublished result is detached and discarded.
pub fn finish_argument_cleanup<'a, T: 'a, E: Copy, S>(
    result: &Result<RuntimeOwnerSlot, E>,
    owners: impl IntoIterator<Item = &'a T>,
    state: &mut S,
    mut release: impl FnMut(&mut S, &T) -> Result<(), E>,
    discard: impl FnOnce(&mut S, RuntimeCellHandle),
) -> Result<RuntimeCellHandle, E> {
    finish_owner_cleanup(
        result.as_ref().map_err(|status| *status),
        owners,
        CleanupErrorPolicy::First,
        state,
        &mut release,
        |state, result| discard(state, result.take()),
    )
    .map(RuntimeOwnerSlot::take)
}

/// Retires owners in iterator order while the caller keeps its result rooted.
/// The operation error takes precedence. A successful result is discarded on cleanup failure.
pub fn finish_owner_cleanup<R, T, E, S>(
    result: Result<R, E>,
    owners: impl IntoIterator<Item = T>,
    errors: CleanupErrorPolicy,
    state: &mut S,
    mut release: impl FnMut(&mut S, T) -> Result<(), E>,
    discard: impl FnOnce(&mut S, R),
) -> Result<R, E> {
    let cleanup = release_in_order(owners, errors, |owner| release(state, owner));
    finish_rooted_cleanup(result, cleanup, |value| discard(state, value))
}

/// Keeps the operation error primary and discards a successful result if retirement failed.
pub fn finish_rooted_cleanup<R, E>(
    result: Result<R, E>,
    cleanup: Result<(), E>,
    discard: impl FnOnce(R),
) -> Result<R, E> {
    match (result, cleanup) {
        (Err(status), _) => Err(status),
        (Ok(result), Err(status)) => {
            discard(result);
            Err(status)
        }
        (Ok(result), Ok(())) => Ok(result),
    }
}

/// Temporary leases accumulated as a construction performs fallible native calls.
/// A collector may inspect the live slots between stages and during retirement.
#[derive(Default)]
pub struct StagedRuntimeOwners(RefCell<Vec<RuntimeOwnerSlot>>);

impl StagedRuntimeOwners {
    /// Returns the number of stable capture slots, including slots already detached for cleanup.
    #[inline]
    pub fn len(&self) -> usize {
        self.0.borrow().len()
    }

    /// Reports whether every allocated capture slot is currently vacant.
    pub fn is_empty(&self) -> bool {
        self.0.borrow().iter().all(RuntimeOwnerSlot::is_empty)
    }

    /// Records an owned temporary for later cleanup and returns the cell for borrowing.
    #[inline]
    pub fn stage(&self, cell: RuntimeCellHandle) -> RuntimeCellHandle {
        if !cell.is_borrowed() && !cell.is_null() {
            self.0.borrow_mut().push(RuntimeOwnerSlot::new(cell));
        }
        cell
    }

    /// Borrows one staged cell without transferring its cleanup obligation.
    #[inline]
    pub fn get(&self, index: usize) -> Option<RuntimeCellHandle> {
        self.0.borrow().get(index).and_then(|slot| {
            let cell = slot.borrowed();
            (!cell.is_null()).then_some(cell)
        })
    }

    /// Copies every live capture as a borrowed value list for a native consumer.
    pub fn borrowed_values(&self) -> Vec<RuntimeCellHandle> {
        self.0
            .borrow()
            .iter()
            .filter_map(|slot| {
                let cell = slot.borrowed();
                (!cell.is_null()).then_some(cell)
            })
            .collect()
    }

    /// Finds the last live capture with the same runtime-cell identity.
    pub fn rposition(&self, cell: RuntimeCellHandle) -> Option<usize> {
        self.0.borrow().iter().rposition(|slot| {
            let candidate = slot.borrowed();
            !candidate.is_null() && candidate == cell
        })
    }

    /// Detaches the first live capture with the same runtime-cell identity.
    pub fn take_first(&self, cell: RuntimeCellHandle) -> Option<RuntimeCellHandle> {
        self.0.borrow().iter().find(|slot| {
            let candidate = slot.borrowed();
            !candidate.is_null() && candidate == cell
        }).and_then(RuntimeOwnerSlot::take_optional)
    }

    /// Detaches one indexed capture while preserving every other capture index.
    #[inline]
    pub fn take_at(&self, index: usize) -> Option<RuntimeCellHandle> {
        self.0.borrow().get(index).and_then(RuntimeOwnerSlot::take_optional)
    }

    /// Detaches the last allocated capture while preserving its now-vacant slot.
    #[inline]
    pub fn take_last(&self) -> Option<RuntimeCellHandle> {
        self.0.borrow().last().and_then(RuntimeOwnerSlot::take_optional)
    }

    /// Publishes a replacement in one indexed slot before returning its previous owner.
    pub fn replace_at(
        &self,
        index: usize,
        replacement: RuntimeCellHandle,
    ) -> Option<RuntimeCellHandle> {
        self.0
            .borrow()
            .get(index)
            .and_then(|slot| slot.replace(Some(replacement)))
    }

    /// Transfers every outstanding lease in acquisition order without releasing it.
    /// Batch construction invokes no guest code, so one borrow can cover all slot detaches.
    pub fn take_all(&self) -> RuntimeOwnerBatch {
        let slots = self.0.borrow();
        RuntimeOwnerBatch::new(slots.iter().filter_map(RuntimeOwnerSlot::take_optional))
    }

    /// Detaches one lease per requested identity, then the remaining leases in acquisition order.
    pub fn take_ordered_then_remaining(
        &self, identities: impl IntoIterator<Item = RuntimeCellHandle>,
    ) -> RuntimeOwnerBatch {
        let mut batch = RuntimeOwnerBatch::new(
            identities.into_iter().filter_map(|cell| self.take_first(cell)),
        );
        batch.append(self.take_all());
        batch
    }

    /// Consumes every staged lease in acquisition order, retaining the first cleanup failure.
    pub fn release<E>(
        &self,
        operation: Result<(), E>,
        release: impl FnMut(RuntimeCellHandle) -> Result<(), E>,
    ) -> Result<(), E> {
        operation.and(self.release_with_policy(ReleaseOrder::Forward, CleanupErrorPolicy::First, release))
    }

    /// Runs cleanup before returning a caller-rooted or non-cell result.
    pub fn complete<R, E>(
        &self,
        operation: Result<R, E>,
        release: impl FnMut(RuntimeCellHandle) -> Result<(), E>,
    ) -> Result<R, E> {
        let cleanup = self.release(Ok(()), release);
        operation.and_then(|result| cleanup.map(|()| result))
    }

    /// Detaches only the current temporary, keeping all other owners visible during release.
    pub fn release_with_policy<E>(
        &self,
        order: ReleaseOrder,
        errors: CleanupErrorPolicy,
        release: impl FnMut(RuntimeCellHandle) -> Result<(), E>,
    ) -> Result<(), E> {
        let cells = (0..self.len()).filter_map(|index| self.take_at(index))
            .filter(|cell| !cell.is_borrowed());
        match order {
            ReleaseOrder::Forward => release_in_order(cells, errors, release),
            ReleaseOrder::Reverse => release_in_order(cells.rev(), errors, release),
        }
    }

    /// Drains the temporaries, transferring the result only if construction and cleanup succeed.
    pub fn finish<E>(
        &self,
        operation: Result<(), E>,
        result: &RuntimeOwnerSlot,
        mut release: impl FnMut(RuntimeCellHandle) -> Result<(), E>,
    ) -> Result<RuntimeCellHandle, E> {
        let operation = self.release(operation, &mut release);
        result.finish(operation, release)
    }
}

impl RuntimeOwners for StagedRuntimeOwners {
    /// Makes only the outstanding leases visible to a pure collector visitor.
    fn visit_owned_slots(&self, visit: &mut dyn FnMut(*const *mut RuntimeCell)) {
        self.0.borrow().visit_owned_slots(visit);
    }
}

/// Retires detached temporaries in the supplied order, retaining the original failure.
pub fn release_staged_cells<E>(
    mut operation: Result<(), E>,
    cells: impl IntoIterator<Item = RuntimeCellHandle>,
    mut release: impl FnMut(RuntimeCellHandle) -> Result<(), E>,
) -> Result<(), E> {
    for cell in cells {
        if !cell.is_null() && !cell.is_borrowed() {
            operation = operation.and(release(cell));
        }
    }
    operation
}

/// Drains detached owner batches until release callbacks leave the source empty.
pub fn drain_owned_cell_batches<S, P>(
    source: &mut S,
    mut pending: P,
    mut take: impl FnMut(&mut S) -> RuntimeOwnerBatch,
    mut release: impl FnMut(RuntimeOwnerBatch, P) -> P,
) -> P {
    loop {
        let owners = take(source);
        if owners.is_empty() {
            return pending;
        }
        pending = release(owners, pending);
    }
}

/// Direction in which a batch or staging inventory retires its independent owners.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReleaseOrder {
    /// Retires owners in the order supplied by the caller.
    Forward,
    /// Retires the most recently supplied owner first.
    Reverse,
}

/// Selects which cleanup error survives after every owner has been retired.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CleanupErrorPolicy {
    /// Preserves the first cleanup error while continuing through the batch.
    First,
    /// Preserves the last cleanup error while continuing through the batch.
    Last,
    /// Discards cleanup errors after attempting every release.
    Ignore,
}

/// Releases a detached owner batch under an explicit ordering and error policy.
pub fn release_all<T, E>(
    owners: impl IntoIterator<Item = T>,
    order: ReleaseOrder,
    errors: CleanupErrorPolicy,
    release: impl FnMut(T) -> Result<(), E>,
) -> Result<(), E> {
    let mut owners: Vec<_> = owners.into_iter().collect();
    if order == ReleaseOrder::Reverse {
        owners.reverse();
    }
    release_in_order(owners, errors, release)
}

/// Retires owners in their supplied order, acquiring each immediately before release.
pub fn release_in_order<T, E>(
    owners: impl IntoIterator<Item = T>,
    errors: CleanupErrorPolicy,
    mut release: impl FnMut(T) -> Result<(), E>,
) -> Result<(), E> {
    let mut retained_error = None;
    for owner in owners {
        if let Err(error) = release(owner) {
            match errors {
                CleanupErrorPolicy::First if retained_error.is_none() => retained_error = Some(error),
                CleanupErrorPolicy::Last => retained_error = Some(error),
                CleanupErrorPolicy::Ignore | CleanupErrorPolicy::First => {}
            }
        }
    }
    retained_error.map_or(Ok(()), Err)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ordered storage rejects duplicates without taking their lease and retires in add order.
    #[test]
    fn ordered_owner_map_preserves_add_order_after_detachment() {
        let [first, second, third] = [8, 16, 24].map(|address| {
            RuntimeCellHandle::from_raw(address as *mut RuntimeCell)
        });
        let mut owners = RuntimeOrderedOwnerMap::default();
        assert_eq!(owners.insert(9, first), None);
        assert_eq!(owners.insert(2, second), None);
        assert_eq!(owners.insert(2, third), Some(third));
        assert_eq!(owners.insert(5, third), None);
        assert_eq!(owners.remove(&2), Some(second));
        assert_eq!(owners.keys().copied().collect::<Vec<_>>(), [9, 5]);
        assert!(owners.get(1).unwrap().is_borrowed());
        assert_eq!(owners.into_owned().transfer(), [first, third]);
    }

    /// A mutation's relocated receiver is published before any operand release can reenter.
    #[test]
    fn receiver_update_publishes_replacement_before_retiring_operands() {
        let [first, next, key, value] = [8, 16, 24, 32].map(|address| {
            RuntimeCellHandle::from_raw(address as *mut RuntimeCell)
        });
        let receiver = RuntimeOwnerSlot::new(first);
        let operands = [RuntimeOwnerSlot::new(key), RuntimeOwnerSlot::new(value)];
        let result = receiver.complete_receiver_update(
            Ok(next),
            operands.iter().map(RuntimeOwnerSlot::take),
            |cell| {
                assert_eq!(receiver.borrowed(), next);
                assert!(operands[0].is_empty());
                assert_eq!(operands[1].is_empty(), cell == value);
                Err(cell)
            },
        );
        assert_eq!(result, Err(key));
        assert_eq!(receiver.take(), next);
    }

    /// Inline, exact-size overflow and unknown-size overflow publish the same owner sequence.
    #[test]
    fn operand_storage_preserves_every_live_owner_on_spill() {
        for count in [0, INLINE_OPERAND_CAPACITY, INLINE_OPERAND_CAPACITY + 2] {
            let cells: Vec<_> = (1..=count).map(|index| {
                RuntimeCellHandle::from_raw((8 * index) as *mut RuntimeCell)
            }).collect();
            with_runtime_abi_operands(&cells, |raw| {
                assert!(raw.iter().copied().eq(cells.iter().map(|cell| cell.as_ptr())));
            });
            with_runtime_operand_slots(count, |slots| {
                assert!(slots.iter().all(|slot| slot.is_null()));
                slots.copy_from_slice(&cells);
                for exact_size in [true, false] {
                    let verify = |owners: &[RuntimeOwnerSlot]| {
                        assert_eq!(owners.len(), count);
                        let mut visible = 0;
                        owners.visit_owned_slots(&mut |_| visible += 1);
                        assert_eq!(visible, count);
                        assert!(owners.iter().map(RuntimeOwnerSlot::take).eq(cells.iter().copied()));
                    };
                    if exact_size {
                        with_runtime_operand_owners(slots.iter().copied(), verify);
                    } else {
                        with_runtime_operand_owners(slots.iter().copied().filter(|_| true), verify);
                    }
                }
            });
        }
    }

    /// Process-global storage lends borrowed views and transfers its original cleanup obligation.
    #[test]
    fn runtime_address_owner_separates_borrow_from_transfer() {
        let cell = RuntimeCellHandle::from_raw(8usize as *mut RuntimeCell);
        let owner = RuntimeAddressOwner::new(cell);
        let borrowed = owner.borrowed();
        assert_eq!(borrowed, cell);
        assert!(borrowed.is_borrowed());
        let transferred = owner.into_owned();
        assert_eq!(transferred, cell);
        assert!(!transferred.is_borrowed());
    }

    /// Persistent slot classification keeps the cleanup obligation inside Memoir.
    #[test]
    fn runtime_owner_slot_classifies_persistent_ownership() {
        let cell = RuntimeCellHandle::from_raw(8usize as *mut RuntimeCell).borrowed();
        assert!(!cell.for_ownership(RuntimeCellOwnership::Owned).is_borrowed());
        assert!(cell.for_ownership(RuntimeCellOwnership::Borrowed).is_borrowed());
        let owner = RuntimeOwnerSlot::for_ownership(cell, RuntimeCellOwnership::Owned);
        let observer = RuntimeOwnerSlot::for_ownership(cell, RuntimeCellOwnership::Borrowed);
        assert!(!owner.take().is_borrowed());
        assert!(observer.take().is_borrowed());
    }

    /// Same-cell replacement transfers the original owner without a retain or release pair.
    #[test]
    fn runtime_owner_replacement_transfers_same_identity() {
        let cell = RuntimeCellHandle::from_raw(8usize as *mut RuntimeCell);
        let owner = RuntimeOwnerReplacement::new(cell);
        let mut events = Vec::new();

        let result: Result<RuntimeCellHandle, ()> = owner.finish(
            Ok(owner.borrowed()),
            &mut events,
            |events, _| {
                events.push("acquire");
                Ok(cell)
            },
            |events, _| {
                events.push("release");
                Ok(())
            },
        );

        assert_eq!(result, Ok(cell));
        assert!(events.is_empty());
    }

    /// Same-cell borrowed replacement acquires one result owner without releasing its observer.
    #[test]
    fn runtime_owner_replacement_acquires_borrowed_identity() {
        let cell = RuntimeCellHandle::from_raw(8usize as *mut RuntimeCell);
        let owner = RuntimeOwnerReplacement::new(cell.borrowed());
        let mut events = Vec::new();

        let result: Result<RuntimeCellHandle, ()> = owner.finish(
            Ok(owner.borrowed()),
            &mut events,
            |events, borrowed| {
                events.push("acquire");
                Ok(RuntimeCellHandle::from_raw(borrowed.as_ptr()))
            },
            |events, _| {
                events.push("release");
                Ok(())
            },
        );

        assert_eq!(result, Ok(cell));
        assert_eq!(events, ["acquire"]);
    }

    /// Two independent leases of the same pointer still retire the source on replacement.
    #[test]
    fn runtime_owner_replacement_retires_independent_same_cell_lease() {
        let cell = RuntimeCellHandle::from_raw(8usize as *mut RuntimeCell);
        let owner = RuntimeOwnerReplacement::new(cell);
        let mut released = Vec::new();

        let result = owner.finish_optional(
            Ok(Some(cell)),
            &mut released,
            |_, _| -> Result<RuntimeCellHandle, ()> { unreachable!() },
            |released, cell| { released.push(cell); Ok(()) },
        );

        assert_eq!(result, Ok(Some(cell)));
        assert_eq!(released, [cell]);
    }

    /// A short circuit still retires its receiver and reports a failing destructor.
    #[test]
    fn runtime_owner_replacement_retires_receiver_without_successor() {
        let cell = RuntimeCellHandle::from_raw(8usize as *mut RuntimeCell);
        for cleanup in [Ok(()), Err("destructor")] {
            let owner = RuntimeOwnerReplacement::new(cell);
            let mut released = Vec::new();
            let result = owner.finish_optional(
                Ok(None),
                &mut released,
                |_, _| -> Result<RuntimeCellHandle, &str> { unreachable!() },
                |released, cell| { released.push(cell); cleanup },
            );
            assert_eq!(result, cleanup.map(|()| None));
            assert_eq!(released, [cell]);
        }
    }

    /// Distinct borrowed replacement is acquired before the original owner is retired.
    #[test]
    fn runtime_owner_replacement_publishes_before_cleanup() {
        let original = RuntimeCellHandle::from_raw(8usize as *mut RuntimeCell);
        let replacement = RuntimeCellHandle::from_raw(16usize as *mut RuntimeCell);
        let owner = RuntimeOwnerReplacement::new(original);
        let mut events = Vec::new();

        let result: Result<RuntimeCellHandle, ()> = owner.finish(
            Ok(replacement.borrowed()),
            &mut events,
            |events, borrowed| {
                events.push(("acquire", borrowed));
                Ok(RuntimeCellHandle::from_raw(borrowed.as_ptr()))
            },
            |events, released| {
                events.push(("release", released));
                Ok(())
            },
        );

        assert_eq!(result, Ok(replacement));
        assert_eq!(events, [("acquire", replacement), ("release", original)]);
    }

    /// Cleanup failure discards a distinct replacement exactly once.
    #[test]
    fn runtime_owner_replacement_discards_after_cleanup_failure() {
        let original = RuntimeCellHandle::from_raw(8usize as *mut RuntimeCell);
        let replacement = RuntimeCellHandle::from_raw(16usize as *mut RuntimeCell);
        let owner = RuntimeOwnerReplacement::new(original);
        let mut released = Vec::new();

        let result = owner.finish(
            Ok(replacement),
            &mut released,
            |_, _| -> Result<RuntimeCellHandle, u8> { unreachable!() },
            |released, cell| {
                released.push(cell);
                if cell == original { Err(7) } else { Ok(()) }
            },
        );

        assert_eq!(result, Err(7));
        assert_eq!(released, [original, replacement]);
    }

    /// Persistent maps detach only distinct displaced owners and drain exactly once.
    #[test]
    fn memoir_transfer_owner_map_centralizes_replacement_and_teardown() {
        let first = RuntimeCellHandle::from_raw(8usize as *mut RuntimeCell);
        let second = RuntimeCellHandle::from_raw(16usize as *mut RuntimeCell);
        let mut owners = RuntimeOwnerMap::default();
        owners.insert("key", first);
        assert_eq!(owners.replace_distinct("key", first), None);
        assert_eq!(owners.replace_distinct("key", second), Some(first));
        assert_eq!(owners.get(&"key"), Some(&second));
        assert_eq!(owners.take_all().iter().collect::<Vec<_>>(), vec![second]);
        assert!(owners.take_all().is_empty());
    }

    /// Batch composition keeps every outstanding slot rooted and honors reverse retirement.
    #[test]
    fn runtime_owner_batch_append_keeps_unretired_slots_visible() {
        let first = RuntimeCellHandle::from_raw(8usize as *mut RuntimeCell);
        let second = RuntimeCellHandle::from_raw(16usize as *mut RuntimeCell);
        let third = RuntimeCellHandle::from_raw(24usize as *mut RuntimeCell);
        let mut owners = RuntimeOwnerBatch::new([first]);
        owners.push(second);
        owners.append(RuntimeOwnerBatch::new([third]));
        assert_eq!(owners.iter().collect::<Vec<_>>(), [first, second, third]);
        assert!(owners.contains(&second.borrowed()));
        assert!(!owners.contains(&RuntimeCellHandle::from_raw(32usize as *mut RuntimeCell)));

        let mut released = Vec::new();
        let result: Result<(), std::convert::Infallible> = owners.release(
            ReleaseOrder::Reverse,
            CleanupErrorPolicy::Ignore,
            |cell| {
                released.push(cell);
                let mut visible = 0;
                owners.visit_owned_slots(&mut |_| visible += 1);
                assert_eq!(visible, 3 - released.len());
                Ok(())
            },
        );
        assert_eq!(result, Ok(()));
        assert_eq!(released, [third, second, first]);
    }

    /// A persistent owner stack transfers suffixes without exposing raw VM storage.
    #[test]
    fn runtime_owner_stack_centralizes_lifo_and_suffix_transfer() {
        let first = RuntimeCellHandle::from_raw(8usize as *mut RuntimeCell);
        let second = RuntimeCellHandle::from_raw(16usize as *mut RuntimeCell);
        let third = RuntimeCellHandle::from_raw(24usize as *mut RuntimeCell);
        let mut stack = RuntimeOwnerStack::empty();
        stack.push(first);
        stack.push(second);
        stack.push(third);

        assert_eq!(stack.len(), 3);
        assert_eq!(stack.last().map(|cell| cell.as_ptr()), Some(third.as_ptr()));
        let suffix = stack.split_off(1);
        assert_eq!(suffix.iter().collect::<Vec<_>>(), [second, third]);
        assert_eq!(stack.pop(), Some(first));
        assert!(stack.is_empty());
        assert_eq!(suffix.take_at(0), Some(second));
        assert_eq!(suffix.iter().collect::<Vec<_>>(), [third]);
    }

    /// Batch completion retains the last cleanup error and discards its rooted result.
    #[test]
    fn runtime_owner_batch_finish_discards_result_after_cleanup_failure() {
        let first = RuntimeCellHandle::from_raw(8usize as *mut RuntimeCell);
        let second = RuntimeCellHandle::from_raw(16usize as *mut RuntimeCell);
        let output = RuntimeCellHandle::from_raw(24usize as *mut RuntimeCell);
        let owners = RuntimeOwnerBatch::new([first, second]);
        let result = RuntimeOwnerSlot::new(output);
        let mut released = Vec::new();

        let outcome = owners.finish(
            Ok(()),
            &result,
            ReleaseOrder::Forward,
            CleanupErrorPolicy::Last,
            |cell| {
                released.push(cell);
                Err(cell)
            },
        );
        assert_eq!(outcome, Err(second));
        assert_eq!(released, [first, second, output]);
        assert!(result.is_empty());
    }

    /// Paired teardown consumes only the current cell while the remaining cells stay visible.
    #[test]
    fn memoir_transfer_owner_record_map_keeps_metadata_paired() {
        let first = RuntimeCellHandle::from_raw(8usize as *mut RuntimeCell);
        let second = RuntimeCellHandle::from_raw(16usize as *mut RuntimeCell);
        let mut owners = RuntimeOwnerRecordMap::default();
        owners.insert("callback", first, 41);
        owners.insert("other", second, 42);
        assert!(owners.contains_key(&"callback"));
        assert_eq!(owners.metadata(&"callback"), Some(&41));
        let detached = owners.take_all();
        assert!(owners.is_empty());
        let count = detached.retire(0, |cell, metadata, retired| {
            let mut live = 0;
            detached.visit_owned_slots(&mut |_| live += 1);
            assert_eq!(live, 1 - retired);
            assert_eq!(metadata, if cell == first { 41 } else { 42 });
            retired + 1
        });
        assert_eq!(count, 2);
        detached.retire((), |_, _, ()| panic!("the record was already consumed"));
    }

    /// Activation snapshots borrow cells while only the original transfers teardown owners.
    #[test]
    fn memoir_transfer_owner_list_clones_do_not_duplicate_cleanup() {
        let first = RuntimeCellHandle::from_raw(8usize as *mut RuntimeCell);
        let second = RuntimeCellHandle::from_raw(16usize as *mut RuntimeCell);
        let owners = RuntimeOwnerList::new(RuntimeOwnerBatch::new([first, second]));
        let snapshot = owners.clone();
        assert_eq!(snapshot.get(0), Some(first.borrowed()));
        assert!(snapshot.into_owned().is_empty());
        assert_eq!(
            owners.into_owned().iter().collect::<Vec<_>>(),
            vec![first, second],
        );
    }

    /// Handler history restores predecessors and transfers all remaining owners once.
    #[test]
    fn memoir_transfer_owner_history_preserves_restore_and_suspend() {
        let mut history = RuntimeOwnerHistory::default();
        assert!(history.is_empty());
        assert_eq!(history.push(Some(1)), None);
        assert!(!history.is_empty());
        assert_eq!(history.push(Some(2)), Some(1));
        assert_eq!(history.restore(), Some(2));
        assert_eq!(history.current(), Some(1));
        assert_eq!(history.suspend(), Some(1));
        assert_eq!(history.resume(1), None);
        assert_eq!(history.take_all(), vec![1]);
        assert!(history.take_all().is_empty());
        assert!(history.is_empty());
    }

    /// Keeps a result rooted through every release and preserves the first failure.
    #[test]
    fn argument_cleanup_keeps_the_result_live_and_preserves_error_order() {
        let value = RuntimeCellHandle::from_raw(8usize as *mut RuntimeCell);
        let result = Ok(RuntimeOwnerSlot::new(value));
        let slot = result.as_ref().unwrap();
        let mut released = Vec::new();

        let outcome = finish_argument_cleanup(
            &result,
            &[1, 2, 3],
            &mut released,
            |released, &owner| {
                assert!(!slot.is_empty());
                released.push(owner);
                Err(owner)
            },
            |released, discarded| {
                assert_eq!(discarded, value);
                assert!(slot.is_empty());
                released.push(4);
            },
        );
        assert_eq!(outcome, Err(1));
        assert_eq!(released, [1, 2, 3, 4]);

        let outcome = finish_argument_cleanup(
            &Err(5),
            &[1],
            &mut released,
            |released, &owner| { released.push(owner); Err(owner) },
            |_, _| panic!("a failed invocation has no result to discard"),
        );
        assert_eq!(outcome, Err(5));
        assert_eq!(released, [1, 2, 3, 4, 1]);

        released.clear();
        let slot = RuntimeOwnerSlot::new(value);
        let outcome = finish_owner_cleanup(
            Ok(&slot),
            [1, 2, 3].into_iter().rev(),
            CleanupErrorPolicy::Last,
            &mut released,
            |released, owner| {
                assert!(!slot.is_empty());
                released.push(owner);
                Err(owner)
            },
            |released, result| {
                assert_eq!(result.take(), value);
                released.push(4);
            },
        );
        assert_eq!(outcome.err(), Some(1));
        assert_eq!(released, [3, 2, 1, 4]);
    }

    /// Retires every staged lease and drops an unpublished result even when cleanup fails.
    #[test]
    fn staged_cleanup_preserves_operation_error_and_releases_partial_result() {
        let cell = |address| RuntimeCellHandle::from_raw(address as *mut RuntimeCell);
        let first = cell(8usize);
        let second = cell(16usize);
        let output = RuntimeOwnerSlot::new(cell(24usize));
        let owners = StagedRuntimeOwners::default();
        owners.stage(first);
        owners.stage(cell(32usize).borrowed());
        owners.stage(second);
        let mut released = Vec::new();

        let outcome = owners.finish(Err("construction"), &output, |retired| {
            let mut visible = 0;
            owners.visit_owned_slots(&mut |_| visible += 1);
            if retired == first {
                assert_eq!(visible, 1);
                assert!(!output.is_empty());
            }
            released.push(retired);
            Err("cleanup")
        });
        assert_eq!(outcome, Err("construction"));
        assert_eq!(released, [first, second, cell(24usize)]);
        assert!(output.is_empty());
    }

    /// Reverse cleanup keeps the remaining owner visible and retains the last failure.
    #[test]
    fn staged_reverse_release_keeps_unretired_owners_visible() {
        let first = RuntimeCellHandle::from_raw(8usize as *mut RuntimeCell);
        let second = RuntimeCellHandle::from_raw(16usize as *mut RuntimeCell);
        let owners = StagedRuntimeOwners::default();
        owners.stage(first);
        owners.stage(second);
        let mut order = Vec::new();
        let mut published = Vec::new();
        owners.visit_owned_slots(&mut |field| published.push(field));

        let cleanup = owners.release_with_policy(
            ReleaseOrder::Reverse,
            CleanupErrorPolicy::Last,
            |cell| {
                order.push(cell);
                let mut live = Vec::new();
                owners.visit_owned_slots(&mut |field| live.push(field));
                if cell == second {
                    assert_eq!(live, [published[0]]);
                } else {
                    assert!(live.is_empty());
                }
                Err(cell)
            },
        );
        assert_eq!(cleanup, Err(first));
        assert_eq!(order, [second, first]);
    }

    /// Indexed captures leave vacant slots so plans keep stable positions through retirement.
    #[test]
    fn staged_indexed_captures_preserve_positions() {
        let first = RuntimeCellHandle::from_raw(8usize as *mut RuntimeCell);
        let second = RuntimeCellHandle::from_raw(16usize as *mut RuntimeCell);
        let replacement = RuntimeCellHandle::from_raw(24usize as *mut RuntimeCell);
        let owners = StagedRuntimeOwners::default();
        assert!(owners.is_empty());
        owners.stage(first);
        owners.stage(second);
        assert_eq!(owners.len(), 2);
        assert_eq!(owners.rposition(first), Some(0));
        assert_eq!(owners.get(1), Some(second.borrowed()));
        assert_eq!(owners.replace_at(0, replacement), Some(first));
        assert_eq!(owners.take_first(replacement), Some(replacement));
        assert_eq!(owners.take_last(), Some(second));
        assert_eq!(owners.len(), 2);
        assert_eq!(owners.get(0), None);
        assert_eq!(owners.get(1), None);
        assert!(owners.is_empty());
        assert!(owners.take_all().is_empty());
    }

    /// Ordered argument cleanup consumes distinct alias leases and preserves the remaining order.
    #[test]
    fn staged_ordered_argument_cleanup_transfers_each_lease_once() {
        let cell = |address| RuntimeCellHandle::from_raw(address as *mut RuntimeCell);
        let alias = cell(8usize);
        let first_extra = cell(16usize);
        let named = cell(24usize);
        let last_extra = cell(32usize);
        let missing = cell(40usize);
        let owners = StagedRuntimeOwners::default();
        for value in [alias, first_extra, named, alias, last_extra] {
            owners.stage(value);
        }

        let batch = owners.take_ordered_then_remaining([
            named.borrowed(), alias.borrowed(), alias.borrowed(), missing.borrowed(),
        ]);
        assert!(owners.is_empty());
        let transferred = batch.into_iter().collect::<Vec<_>>();
        assert!(transferred.iter().all(|cell| !cell.is_borrowed()));
        assert_eq!(transferred, [named, alias, alias, first_extra, last_extra]);
    }

    /// Reentrant release callbacks can publish a second batch without leaking it.
    #[test]
    fn detached_cell_batches_drain_to_quiescence() {
        use std::collections::VecDeque;
        let first = RuntimeCellHandle::from_raw(8usize as *mut RuntimeCell);
        let second = RuntimeCellHandle::from_raw(16usize as *mut RuntimeCell);
        let pending = RefCell::new(VecDeque::from([RuntimeOwnerBatch::new([first])]));
        let mut released = Vec::new();

        drain_owned_cell_batches(
            &mut &pending,
            (),
            |pending| pending.borrow_mut().pop_front().unwrap_or_default(),
            |batch, ()| {
                if batch.iter().eq([first]) {
                    pending.borrow_mut().push_back(RuntimeOwnerBatch::new([second]));
                }
                let result: Result<(), std::convert::Infallible> = batch.release(
                    ReleaseOrder::Forward,
                    CleanupErrorPolicy::Ignore,
                    |cell| {
                        released.push(cell);
                        Ok(())
                    },
                );
                assert_eq!(result, Ok(()));
            },
        );
        assert_eq!(released, [first, second]);
    }

    /// A mutable work stack keeps older owners published while transferring its newest item.
    #[test]
    fn runtime_owner_batch_pops_in_reverse_order() {
        let first = RuntimeCellHandle::from_raw(8usize as *mut RuntimeCell);
        let second = RuntimeCellHandle::from_raw(16usize as *mut RuntimeCell);
        let mut owners = RuntimeOwnerBatch::new([first, second]);
        let current = RuntimeOwnerSlot::empty();
        assert!(owners.pop_into(&current));
        assert_eq!(current.take(), second);
        assert_eq!(owners.iter().collect::<Vec<_>>(), vec![first]);
        assert_eq!(owners.pop(), Some(first));
        assert!(!owners.pop_into(&current));
        assert!(current.is_empty());
        assert!(owners.is_empty());
    }

    /// Releases every owner while honoring direction and retained-error selection.
    #[test]
    fn release_all_applies_explicit_order_and_error_policy() {
        let mut released = Vec::new();
        let outcome = release_all(
            [1, 2, 3], ReleaseOrder::Reverse, CleanupErrorPolicy::First,
            |owner| { released.push(owner); Err(owner) },
        );
        assert_eq!(released, [3, 2, 1]);
        assert_eq!(outcome, Err(3));

        released.clear();
        let outcome = release_all(
            [1, 2, 3], ReleaseOrder::Forward, CleanupErrorPolicy::Last,
            |owner| { released.push(owner); Err(owner) },
        );
        assert_eq!(released, [1, 2, 3]);
        assert_eq!(outcome, Err(3));

        released.clear();
        let outcome = release_all(
            [1, 2, 3],
            ReleaseOrder::Forward,
            CleanupErrorPolicy::Ignore,
            |owner| {
                released.push(owner);
                Err(owner)
            },
        );
        assert_eq!(released, [1, 2, 3]);
        assert_eq!(outcome, Ok(()));
    }

    /// Publishes a replacement owner before handing the preceding lease to cleanup.
    #[test]
    fn owner_slot_replacement_detaches_the_previous_owner() {
        let first = RuntimeCellHandle::from_raw(8usize as *mut RuntimeCell);
        let second = RuntimeCellHandle::from_raw(16usize as *mut RuntimeCell);
        let slot = RuntimeOwnerSlot::new(first);
        assert_eq!(slot.replace(Some(second)), Some(first));
        assert_eq!(slot.borrowed(), second.borrowed());
        assert_eq!(slot.take_optional(), Some(second));
        assert_eq!(slot.take_optional(), None);
        assert!(slot.is_empty());
    }
}
