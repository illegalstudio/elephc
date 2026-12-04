//! Purpose:
//! Tracks eval-owned native cells and their optional canonical handle identity.
//!
//! Called from:
//! - Magician's native resource boxing and retirement adapter.
//!
//! Key details:
//! - Both indexes borrow addresses. They never add a PHP reference.
//! - Retirement unlinks the indexes before releasing an owner or reentering PHP.

use std::collections::HashMap;

struct ResourceOwner {
    context: usize,
    payload: Option<i64>,
}

/// Weak records belonging to eval resource cells in the native heap.
#[derive(Default)]
pub struct WeakResourceCells {
    owners: HashMap<u64, ResourceOwner>,
    canonical: HashMap<i64, u64>,
}

impl WeakResourceCells {
    /// Associates an existing cell with its context and, for an id-less handle, its canonical key.
    pub fn register(&mut self, cell: u64, context: usize, payload: Option<i64>) {
        self.take(cell);
        self.owners.insert(cell, ResourceOwner { context, payload });
        if let Some(payload) = payload {
            self.canonical.insert(payload, cell);
        }
    }

    /// Borrows a canonical id-less cell only within the context that published it.
    pub fn canonical_cell(&self, payload: i64, context: usize) -> Option<u64> {
        let cell = *self.canonical.get(&payload)?;
        (self.owners.get(&cell)?.context == context).then_some(cell)
    }

    /// Borrows an id-less cell's context and payload for collector traversal.
    pub fn inert_owner(&self, cell: u64) -> Option<(usize, i64)> {
        let owner = self.owners.get(&cell)?;
        Some((owner.context, owner.payload?))
    }

    /// Takes a cell's owner record and clears its exact reverse lookup.
    pub fn take(&mut self, cell: u64) -> Option<usize> {
        let owner = self.owners.remove(&cell)?;
        Self::unlink(&mut self.canonical, owner.payload, cell);
        Some(owner.context)
    }

    /// Drops a registration when an explicit close came from its owning context.
    pub fn clear_if_owned(&mut self, cell: u64, context: usize) {
        if self.owners.get(&cell).is_some_and(|owner| owner.context == context) {
            self.take(cell);
        }
    }

    /// Removes weak addresses before their context can be reclaimed.
    pub fn untrack_context(&mut self, context: usize) {
        let canonical = &mut self.canonical;
        self.owners.retain(|&cell, owner| {
            if owner.context != context {
                return true;
            }
            Self::unlink(canonical, owner.payload, cell);
            false
        });
    }

    /// Clears the reverse entry only if it still names the retired cell.
    fn unlink(canonical: &mut HashMap<i64, u64>, payload: Option<i64>, cell: u64) {
        let Some(payload) = payload else { return; };
        if canonical.get(&payload) == Some(&cell) {
            canonical.remove(&payload);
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
        cells.register(8, 24, Some(40));
        cells.register(16, 32, Some(48));
        assert_eq!(cells.canonical_cell(40, 24), Some(8));
        assert_eq!(cells.inert_owner(8), Some((24, 40)));
        assert_eq!(cells.canonical_cell(40, 32), None);
        cells.clear_if_owned(8, 32);
        assert_eq!(cells.take(8), Some(24));
        assert_eq!(cells.canonical_cell(40, 24), None);
        assert_eq!(cells.inert_owner(8), None);
        cells.register(8, 32, Some(40));
        cells.untrack_context(32);
        assert_eq!(cells.canonical_cell(40, 32), None);
        assert_eq!(cells.canonical_cell(48, 32), None);
        assert_eq!(cells.take(8), None);
        assert_eq!(cells.take(16), None);
    }
}
