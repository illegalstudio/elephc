//! Purpose:
//! Tracks weak observers of native cell lifetime independently of PHP metadata.
//!
//! Called from:
//! - Magician's reference registrations and the native heap retirement callback.
//!
//! Key details:
//! - The registry retains neither native cells nor the observer queues.
//! - Retiring a cell invalidates its token before the allocator can reuse its address.
//! - Shard occupancy counts map entries, including expired tokens, until exact-address removal.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};

static CELL_OBSERVERS: OnceLock<CellRegistry> = OnceLock::new();
const RETIREMENT_SHARDS: usize = 256;

/// Counts observed addresses per shard so unrelated frees need no registry lock.
struct CellRegistry {
    cells: Mutex<HashMap<usize, CellObservers>>,
    occupied: [AtomicUsize; RETIREMENT_SHARDS],
}

impl Default for CellRegistry {
    /// Creates an empty registry with no observable address in any shard.
    fn default() -> Self {
        Self { cells: Mutex::default(), occupied: std::array::from_fn(|_| AtomicUsize::new(0)) }
    }
}

/// Shares a cheap occupancy test without interpreting the native cell's storage.
fn retirement_shard(cell: usize) -> usize { (cell >> 4) & (RETIREMENT_SHARDS - 1) }

/// Weak observers for one allocation; neither the runtime cell nor an eval context is retained.
struct CellObservers {
    lifetime: Weak<AtomicBool>,
    retirements: Vec<Weak<RetirementQueue>>,
}

/// Publishes queued work under its mutex before exposing the nonempty fast-path flag.
#[derive(Default)]
struct RetirementQueue {
    cells: Mutex<Vec<usize>>,
    pending: AtomicBool,
}

/// Deferred metadata removals drained by the owning context outside native release callbacks.
#[derive(Default)]
pub struct CellRetirements(Arc<RetirementQueue>);

impl CellRetirements {
    /// Takes the retired addresses without scanning unrelated live metadata.
    #[inline]
    pub fn take(&self) -> Vec<usize> {
        if !self.0.pending.load(Ordering::Acquire) { return Vec::new(); }
        let mut cells = self.0.cells.lock().unwrap_or_else(|error| error.into_inner());
        let retired = std::mem::take(&mut *cells);
        self.0.pending.store(false, Ordering::Release);
        retired
    }
}

/// Shared validity for one exact native cell allocation.
#[derive(Clone)]
pub struct CellLifetime(Arc<AtomicBool>);

impl CellLifetime {
    /// Reports whether the exact registered allocation still exists at its original address.
    #[inline]
    pub fn is_live(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

/// One metadata value bound to an exact native-cell allocation rather than its address alone.
struct WeakCellMetadataEntry<T> {
    value: T,
    lifetime: CellLifetime,
}

/// Non-owning metadata whose entries disappear when their exact cell allocation retires.
pub struct WeakCellMetadata<T> {
    entries: HashMap<usize, WeakCellMetadataEntry<T>>,
    retirements: CellRetirements,
}

impl<T> Default for WeakCellMetadata<T> {
    /// Creates an empty metadata table with its own deferred retirement queue.
    fn default() -> Self {
        Self { entries: HashMap::new(), retirements: CellRetirements::default() }
    }
}

impl<T> WeakCellMetadata<T> {
    /// Removes metadata invalidated before native storage reuse.
    fn prune(&mut self) {
        for address in self.retirements.take() {
            let _ = self.entries.remove(&address);
        }
    }

    /// Publishes metadata for the exact allocation currently occupying `address`.
    pub fn insert(&mut self, address: usize, value: T) -> Option<T> {
        self.prune();
        let lifetime = observe(address, &self.retirements);
        self.entries
            .insert(address, WeakCellMetadataEntry { value, lifetime })
            .map(|entry| entry.value)
    }

    /// Removes one address-bound value without retaining or retiring the native cell.
    pub fn remove(&mut self, address: usize) -> Option<T> {
        self.prune();
        self.entries.remove(&address).map(|entry| entry.value)
    }

    /// Removes every non-owning value while leaving native-cell lifetimes untouched.
    pub fn clear(&mut self) {
        self.entries.clear();
        let _ = self.retirements.take();
    }
}

impl<T: Copy> WeakCellMetadata<T> {
    /// Returns metadata only while the exact observed allocation remains live.
    #[inline]
    pub fn get(&self, address: usize) -> Option<T> {
        self.entries.get(&address)
            .filter(|entry| entry.lifetime.is_live())
            .map(|entry| entry.value)
    }

    /// Copies live metadata to another exact allocation, replacing its previous value.
    pub fn copy(&mut self, source: usize, target: usize) -> Option<T> {
        let value = self.get(source);
        let _ = self.remove(target);
        if let Some(value) = value {
            let _ = self.insert(target, value);
        }
        value
    }
}

/// Returns the weak registry without retaining runtime allocations or their eval contexts.
fn cell_observers() -> &'static CellRegistry {
    CELL_OBSERVERS.get_or_init(CellRegistry::default)
}

/// Shares the live allocation token, creating a distinct token after a freed address is reused.
pub fn observe(
    cell: usize,
    retirements: &CellRetirements,
) -> CellLifetime {
    cell_observers().observe(cell, retirements)
}

impl CellRegistry {
    /// Registers under the map lock and publishes occupancy before returning the token.
    fn observe(&self, cell: usize, retirements: &CellRetirements) -> CellLifetime {
        let mut cells = self.cells.lock().unwrap_or_else(|error| error.into_inner());
        let existing = cells.get(&cell).and_then(|entry| entry.lifetime.upgrade())
            .filter(|lifetime| lifetime.load(Ordering::Acquire));
        let lifetime = existing.unwrap_or_else(|| {
            let lifetime = Arc::new(AtomicBool::new(true));
            let replaced = cells.insert(cell, CellObservers {
                lifetime: Arc::downgrade(&lifetime), retirements: Vec::new(),
            });
            if replaced.is_none() {
                self.occupied[retirement_shard(cell)].fetch_add(1, Ordering::Release);
            }
            lifetime
        });
        let observers = &mut cells.get_mut(&cell).unwrap().retirements;
        let observer = Arc::downgrade(&retirements.0);
        if !observers.iter().any(|existing| existing.ptr_eq(&observer)) {
            observers.retain(|observer| observer.strong_count() != 0);
            observers.push(observer);
        }
        CellLifetime(lifetime)
    }

    /// Removes an observed address under the same lock used to publish its occupancy.
    fn retire_observed(&self, cell: usize) {
        let entry = {
            let mut cells = self.cells.lock().unwrap_or_else(|error| error.into_inner());
            let entry = cells.remove(&cell);
            if entry.is_some() {
                self.occupied[retirement_shard(cell)].fetch_sub(1, Ordering::Release);
            }
            entry
        };
        if let Some(entry) = entry {
            let Some(lifetime) = entry.lifetime.upgrade() else { return; };
            lifetime.store(false, Ordering::Release);
            for retirements in entry.retirements.into_iter().filter_map(|queue| queue.upgrade()) {
                let mut cells = retirements.cells.lock().unwrap_or_else(|error| error.into_inner());
                cells.push(cell);
                retirements.pending.store(true, Ordering::Release);
            }
        }
    }

    /// A fast miss may precede an overlapping registration; completed registrations publish occupancy.
    #[inline]
    fn retire(&self, cell: usize) {
        if self.occupied[retirement_shard(cell)].load(Ordering::Acquire) != 0 {
            self.retire_observed(cell);
        }
    }
}

/// Invalidates every observer's metadata for a cell before the native allocator can reuse it.
#[inline]
pub fn retire(cell: usize) {
    let Some(cells) = CELL_OBSERVERS.get() else { return; };
    cells.retire(cell);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Colliding shards preserve both registrations and become empty after retirement and reuse.
    #[test]
    fn retirement_shards_preserve_collisions_and_reused_addresses() {
        let registry = CellRegistry::default();
        let queue = CellRetirements::default();
        let first = 0x1000;
        let second = first + (RETIREMENT_SHARDS << 4);
        let unobserved = second + (RETIREMENT_SHARDS << 4);
        let shard = retirement_shard(first);
        assert_eq!(shard, retirement_shard(second));
        let left = registry.observe(first, &queue);
        let right = registry.observe(second, &queue);
        let alias_queue = CellRetirements::default();
        let alias = registry.observe(first, &alias_queue);
        assert_eq!(registry.occupied[shard].load(Ordering::Acquire), 2);
        registry.retire(unobserved);
        assert!(queue.take().is_empty());
        assert!(left.is_live() && right.is_live());
        registry.retire(first);
        assert_eq!(queue.take(), vec![first]);
        assert_eq!(alias_queue.take(), vec![first]);
        assert!(!alias.is_live());
        assert!(!left.is_live() && right.is_live());
        assert_eq!(registry.occupied[shard].load(Ordering::Acquire), 1);
        registry.retire(second);
        assert_eq!(queue.take(), vec![second]);
        assert_eq!(registry.occupied[shard].load(Ordering::Acquire), 0);
        let reused = registry.observe(first, &queue);
        assert!(reused.is_live() && !left.is_live());
        registry.retire(first);
        assert_eq!(queue.take(), vec![first]);
        assert!(!reused.is_live());
        assert!(!queue.0.pending.load(Ordering::Acquire));
    }

    /// Replacing an expired token at a still-registered address must not increment occupancy twice.
    #[test]
    fn expired_observer_replacement_preserves_exact_shard_occupancy() {
        let registry = CellRegistry::default();
        let queue = CellRetirements::default();
        let address = 0x4320;
        drop(registry.observe(address, &queue));
        let replacement = registry.observe(address, &queue);
        assert_eq!(registry.occupied[retirement_shard(address)].load(Ordering::Acquire), 1);
        registry.retire(address);
        assert!(!replacement.is_live());
        assert_eq!(queue.take(), vec![address]);
        assert_eq!(registry.occupied[retirement_shard(address)].load(Ordering::Acquire), 0);
    }

    /// Concurrent publishers and drains cannot lose a retirement or leave stale shard occupancy.
    #[test]
    fn retirement_queue_fast_paths_preserve_concurrent_notifications() {
        let registry = CellRegistry::default();
        let queue = CellRetirements::default();
        let done = AtomicUsize::new(0);
        let mut retired = std::collections::HashSet::new();
        std::thread::scope(|threads| {
            for worker in 0..4 {
                let (registry, queue, done) = (&registry, &queue, &done);
                threads.spawn(move || {
                    for index in 0..1000 {
                        let address = 0x10000 + worker * 0x10000 + index * 16;
                        let lifetime = registry.observe(address, queue);
                        registry.retire(address);
                        assert!(!lifetime.is_live());
                    }
                    done.fetch_add(1, Ordering::Release);
                });
            }
            while done.load(Ordering::Acquire) != 4 {
                retired.extend(queue.take());
                std::thread::yield_now();
            }
        });
        retired.extend(queue.take());
        assert_eq!(retired.len(), 4000);
        assert!(queue.take().is_empty());
        assert!(registry.occupied.iter().all(|count| count.load(Ordering::Acquire) == 0));
    }

    /// Address reuse receives a fresh lifetime and cannot inherit retired metadata.
    #[test]
    fn weak_metadata_rejects_values_from_a_retired_allocation() {
        let address = usize::MAX - 91;
        let mut metadata = WeakCellMetadata::default();
        assert_eq!(metadata.insert(address, 7), None);
        assert_eq!(metadata.get(address), Some(7));

        retire(address);
        assert_eq!(metadata.get(address), None);
        assert_eq!(metadata.insert(address, 9), None);
        assert_eq!(metadata.get(address), Some(9));
        retire(address);
    }

    /// Copying metadata observes the target allocation independently of its source.
    #[test]
    fn weak_metadata_copy_tracks_the_target_lifetime() {
        let source = usize::MAX - 101;
        let target = usize::MAX - 102;
        let mut metadata = WeakCellMetadata::default();
        let _ = metadata.insert(source, 3);
        assert_eq!(metadata.copy(source, target), Some(3));
        retire(source);
        assert_eq!(metadata.get(source), None);
        assert_eq!(metadata.get(target), Some(3));
        retire(target);
    }
}
