//! Purpose:
//! Defines the packed v4 value handle and the generation-checked table that owns it.
//!
//! Called from:
//! - `elephc-host-abi` consumers that need the public handle encoding.
//! - The future `elephc-host-abi` runtime bridge that will back `elephc_value_*`.
//!
//! Key details:
//! - A handle packs a 16-bit context id, a 24-bit slot index and a 24-bit generation.
//! - Context 0 and generation 0 are invalid, so a zeroed handle never resolves.
//! - Slot reuse bumps the generation, so a stale handle is rejected instead of reading
//!   a new value that happens to occupy the same slot.
//! - The table is fixed-capacity and allocation-free; it is safe to place in a context
//!   core and it never calls the PHP heap.

/// Number of bits in the context field.
pub const HANDLE_CONTEXT_BITS: u32 = 16;

/// Number of bits in the slot-index field.
pub const HANDLE_INDEX_BITS: u32 = 24;

/// Number of bits in the generation field.
pub const HANDLE_GENERATION_BITS: u32 = 24;

/// Mask of the context field.
pub const HANDLE_CONTEXT_MASK: u64 = (1 << HANDLE_CONTEXT_BITS) - 1;

/// Mask of the slot-index field.
pub const HANDLE_INDEX_MASK: u64 = (1 << HANDLE_INDEX_BITS) - 1;

/// Mask of the generation field.
pub const HANDLE_GENERATION_MASK: u64 = (1 << HANDLE_GENERATION_BITS) - 1;

/// Reserved invalid context id.
pub const INVALID_CONTEXT: u16 = 0;

/// Number of slots in the default table.
pub const DEFAULT_HANDLE_CAPACITY: usize = 4096;

/// A packed value handle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Handle(u64);

impl Handle {
    /// Packs a context id, slot index and generation, rejecting structural zeros.
    pub const fn new(context: u16, index: u32, generation: u32) -> Option<Self> {
        if context == INVALID_CONTEXT
            || index > HANDLE_INDEX_MASK as u32
            || generation == 0
            || generation > HANDLE_GENERATION_MASK as u32
        {
            return None;
        }
        Some(Self(
            ((context as u64) << (HANDLE_INDEX_BITS + HANDLE_GENERATION_BITS))
                | ((index as u64) << HANDLE_GENERATION_BITS)
                | generation as u64,
        ))
    }

    /// Validates and wraps a raw 64-bit handle.
    pub const fn from_raw(raw: u64) -> Option<Self> {
        let handle = Self(raw);
        if handle.context() == INVALID_CONTEXT
            || handle.generation() == 0
            || handle.index() > HANDLE_INDEX_MASK as u32
        {
            return None;
        }
        Some(handle)
    }

    /// Returns the raw 64-bit representation.
    pub const fn raw(self) -> u64 {
        self.0
    }

    /// Returns the owning context id.
    pub const fn context(self) -> u16 {
        ((self.0 >> (HANDLE_INDEX_BITS + HANDLE_GENERATION_BITS)) & HANDLE_CONTEXT_MASK) as u16
    }

    /// Returns the slot index.
    pub const fn index(self) -> u32 {
        ((self.0 >> HANDLE_GENERATION_BITS) & HANDLE_INDEX_MASK) as u32
    }

    /// Returns the slot generation.
    pub const fn generation(self) -> u32 {
        (self.0 & HANDLE_GENERATION_MASK) as u32
    }
}

/// One table slot. `next_free` threads the free list while the slot is inactive.
#[derive(Clone, Copy)]
struct Slot {
    payload: u64,
    generation: u32,
    retained: u32,
    next_free: u32,
    active: bool,
}

/// The empty slot template used to initialize a table.
const EMPTY_SLOT: Slot = Slot {
    payload: 0,
    generation: 0,
    retained: 0,
    next_free: 0,
    active: false,
};

/// A fixed-capacity, generation-checked handle table.
pub struct HandleTable {
    context: u16,
    slots: [Slot; DEFAULT_HANDLE_CAPACITY],
    free_head: u32,
    active: u32,
}

impl HandleTable {
    /// Creates an empty table for `context`, rejecting the reserved id 0.
    pub fn new(context: u16) -> Option<Self> {
        if context == INVALID_CONTEXT {
            return None;
        }
        let mut slots = [EMPTY_SLOT; DEFAULT_HANDLE_CAPACITY];
        for (index, slot) in slots.iter_mut().enumerate() {
            slot.next_free = if index + 1 < DEFAULT_HANDLE_CAPACITY {
                (index + 1) as u32
            } else {
                u32::MAX
            };
        }
        Some(Self {
            context,
            slots,
            free_head: 0,
            active: 0,
        })
    }

    /// Inserts a payload and returns its owned handle.
    pub fn insert(&mut self, payload: u64) -> Result<Handle, i32> {
        if self.free_head == u32::MAX {
            return Err(crate::status::ALLOCATION_FAILURE);
        }
        let index = self.free_head;
        let slot = &mut self.slots[index as usize];
        self.free_head = slot.next_free;
        if slot.generation == 0 {
            slot.generation = 1;
        }
        slot.payload = payload;
        slot.retained = 1;
        slot.active = true;
        slot.next_free = u32::MAX;
        self.active += 1;
        Handle::new(self.context, index, slot.generation)
            .ok_or(crate::status::RUNTIME_FAILURE)
    }

    /// Resolves a handle to its payload without changing the retain count.
    pub fn resolve(&self, handle: Handle) -> Result<u64, i32> {
        if handle.context() != self.context {
            return Err(crate::status::WRONG_CONTEXT);
        }
        let slot = self
            .slots
            .get(handle.index() as usize)
            .ok_or(crate::status::INVALID_HANDLE)?;
        if !slot.active || slot.generation != handle.generation() {
            return Err(crate::status::INVALID_HANDLE);
        }
        Ok(slot.payload)
    }

    /// Adds one retention to a live handle.
    pub fn retain(&mut self, handle: Handle) -> Result<(), i32> {
        let slot = self.slot_mut(handle)?;
        slot.retained = slot
            .retained
            .checked_add(1)
            .ok_or(crate::status::ALLOCATION_FAILURE)?;
        Ok(())
    }

    /// Releases one retention, freeing the slot when the count reaches zero.
    pub fn release(&mut self, handle: Handle) -> Result<(), i32> {
        let free_head = self.free_head;
        let slot = self.slot_mut(handle)?;
        if slot.retained > 1 {
            slot.retained -= 1;
            return Ok(());
        }
        slot.active = false;
        slot.retained = 0;
        slot.payload = 0;
        slot.generation = next_generation(slot.generation);
        slot.next_free = free_head;
        self.free_head = handle.index();
        self.active -= 1;
        Ok(())
    }

    /// Returns the number of live slots.
    pub fn len(&self) -> usize {
        self.active as usize
    }

    /// Returns whether the table owns no live handle.
    pub fn is_empty(&self) -> bool {
        self.active == 0
    }

    /// Returns the owning context id.
    pub fn context(&self) -> u16 {
        self.context
    }

    /// Returns the mutable slot for a live, same-context handle.
    fn slot_mut(&mut self, handle: Handle) -> Result<&mut Slot, i32> {
        if handle.context() != self.context {
            return Err(crate::status::WRONG_CONTEXT);
        }
        let slot = self
            .slots
            .get_mut(handle.index() as usize)
            .ok_or(crate::status::INVALID_HANDLE)?;
        if !slot.active || slot.generation != handle.generation() {
            return Err(crate::status::INVALID_HANDLE);
        }
        Ok(slot)
    }
}

/// Advances a generation, skipping the reserved zero on wraparound.
const fn next_generation(generation: u32) -> u32 {
    let next = (generation + 1) & HANDLE_GENERATION_MASK as u32;
    if next == 0 {
        1
    } else {
        next
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A handle round-trips every packed field.
    #[test]
    fn handle_round_trips() {
        let handle = Handle::new(7, 42, 9).expect("valid handle");
        assert_eq!(handle.context(), 7);
        assert_eq!(handle.index(), 42);
        assert_eq!(handle.generation(), 9);
        assert_eq!(Handle::from_raw(handle.raw()), Some(handle));
    }

    /// Zeroed context or generation fields are rejected before a table sees them.
    #[test]
    fn handle_rejects_structural_zeros() {
        assert_eq!(Handle::new(0, 1, 1), None);
        assert_eq!(Handle::new(1, 0, 0), None);
        assert_eq!(
            Handle::new(1, 0, 1),
            Handle::from_raw((1u64 << 48) | 1)
        );
        assert_eq!(Handle::new(1, 1 << 24, 1), None);
        assert_eq!(Handle::from_raw(0), None);
    }

    /// Insert, retain and release follow one ownership count.
    #[test]
    fn insert_retain_and_release() {
        let mut table = HandleTable::new(1).expect("context 1");
        let handle = table.insert(0xdead).expect("insert");
        assert_eq!(table.resolve(handle), Ok(0xdead));
        assert_eq!(table.len(), 1);

        table.retain(handle).expect("retain");
        table.release(handle).expect("first release");
        assert_eq!(table.resolve(handle), Ok(0xdead));
        table.release(handle).expect("second release");
        assert_eq!(table.resolve(handle), Err(crate::status::INVALID_HANDLE));
        assert!(table.is_empty());
    }

    /// Reusing a slot invalidates the old handle instead of exposing the new payload.
    #[test]
    fn slot_reuse_invalidates_the_stale_handle() {
        let mut table = HandleTable::new(1).expect("context 1");
        let old = table.insert(0xaaaa).expect("insert old");
        table.release(old).expect("release old");
        let new = table.insert(0xbbbb).expect("insert new");

        assert_eq!(old.index(), new.index(), "the free list reuses the released slot");
        assert_ne!(old.generation(), new.generation());
        assert_eq!(table.resolve(old), Err(crate::status::INVALID_HANDLE));
        assert_eq!(table.resolve(new), Ok(0xbbbb));
    }

    /// A handle from another context is rejected before its slot index is trusted.
    #[test]
    fn wrong_context_is_rejected() {
        let mut first = HandleTable::new(1).expect("context 1");
        let handle = first.insert(1).expect("insert");
        let mut second = HandleTable::new(2).expect("context 2");

        assert_eq!(
            second.resolve(handle),
            Err(crate::status::WRONG_CONTEXT)
        );
        assert_eq!(
            second.release(handle),
            Err(crate::status::WRONG_CONTEXT)
        );
    }

    /// The table refuses a new value once every slot is live, then recovers on release.
    #[test]
    fn exhaustion_is_recoverable() {
        let mut table = HandleTable::new(1).expect("context 1");
        let mut handles = [Handle::new(1, 0, 1).expect("template handle"); DEFAULT_HANDLE_CAPACITY];
        for (index, handle) in handles.iter_mut().enumerate() {
            *handle = table.insert(index as u64).expect("slot must fit");
        }
        assert_eq!(
            table.insert(0),
            Err(crate::status::ALLOCATION_FAILURE)
        );

        table.release(handles[100]).expect("release one");
        let reused = table.insert(0xfeed).expect("the freed slot is reusable");
        assert_eq!(table.resolve(reused), Ok(0xfeed));
    }

    /// Context 0 is the reserved invalid id.
    #[test]
    fn context_zero_is_rejected() {
        assert!(HandleTable::new(0).is_none());
    }
}
