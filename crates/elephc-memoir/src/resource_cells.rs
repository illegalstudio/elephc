//! Purpose:
//! Tracks eval-owned native cells and their canonical handle identity.
//!
//! Called from:
//! - Magician's native resource boxing and retirement adapter.
//!
//! Key details:
//! - Both indexes borrow addresses. They never add a PHP reference.
//! - Retirement unlinks the indexes before releasing an owner or reentering PHP.

use std::collections::{HashMap, HashSet};

struct ResourceOwner {
    context: usize,
    payload: i64,
}

/// Weak records belonging to eval resource cells in the native heap.
#[derive(Default)]
pub struct WeakResourceCells {
    owners: HashMap<u64, ResourceOwner>,
    payloads: HashMap<i64, u64>,
}

impl WeakResourceCells {
    /// Associates an existing cell with its context and its unique runtime payload.
    pub fn register(&mut self, cell: u64, context: usize, payload: i64) {
        self.take(cell);
        self.owners.insert(cell, ResourceOwner { context, payload });
        self.payloads.insert(payload, cell);
    }

    /// Borrows a canonical id-less cell only within the context that published it.
    pub fn canonical_cell(&self, payload: i64, context: usize) -> Option<u64> {
        let cell = *self.payloads.get(&payload)?;
        (self.owners.get(&cell)?.context == context).then_some(cell)
    }

    /// Borrows a resource cell's context and payload for collector traversal.
    pub fn owner(&self, cell: u64) -> Option<(usize, i64)> {
        let owner = self.owners.get(&cell)?;
        Some((owner.context, owner.payload))
    }

    /// Finds the origin of a payload while its canonical cell is live.
    pub fn origin(&self, payload: i64) -> Option<usize> {
        let cell = *self.payloads.get(&payload)?;
        self.owner(cell).map(|(context, _)| context)
    }

    /// Lists the live cell-owned records which context teardown must preserve.
    pub fn live_payloads(&self, context: usize) -> HashSet<i64> {
        self.owners.values().filter(|owner| owner.context == context)
            .map(|owner| owner.payload).collect()
    }

    /// Returns whether any canonical cell still needs this context's resource state.
    pub fn has_context(&self, context: usize) -> bool {
        self.owners.values().any(|owner| owner.context == context)
    }

    /// Takes a cell's owner record and clears its exact reverse lookup.
    pub fn take(&mut self, cell: u64) -> Option<usize> {
        let owner = self.owners.remove(&cell)?;
        if self.payloads.get(&owner.payload) == Some(&cell) {
            self.payloads.remove(&owner.payload);
        }
        Some(owner.context)
    }

    /// Drops a registration when an explicit close came from its owning context.
    pub fn clear_if_owned(&mut self, cell: u64, context: usize) {
        if self.owners.get(&cell).is_some_and(|owner| owner.context == context) {
            self.take(cell);
        }
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    /// Alias lookup respects context ownership and disappears before the cell can be reused.
    #[test]
    fn disposal_unlinks_canonical_cells_before_reuse() {
        let mut cells = WeakResourceCells::default();
        cells.register(8, 24, 40);
        cells.register(16, 32, 48);
        assert_eq!(cells.canonical_cell(40, 24), Some(8));
        assert_eq!(cells.owner(8), Some((24, 40)));
        assert_eq!(cells.canonical_cell(40, 32), None);
        cells.clear_if_owned(8, 32);
        assert_eq!(cells.origin(40), Some(24));
        assert_eq!(cells.live_payloads(24), HashSet::from([40]));
        assert_eq!(cells.take(8), Some(24));
        assert_eq!(cells.canonical_cell(40, 24), None);
        assert_eq!(cells.owner(8), None);
        assert!(!cells.has_context(24));
        cells.register(8, 32, 40);
        assert!(cells.has_context(32));
        cells.clear_if_owned(8, 32);
        assert!(cells.has_context(32));
        cells.clear_if_owned(16, 32);
        assert!(!cells.has_context(32));
        assert_eq!(cells.canonical_cell(40, 32), None);
        assert_eq!(cells.canonical_cell(48, 32), None);
        assert_eq!(cells.take(8), None);
        assert_eq!(cells.take(16), None);
    }
}
