//! Purpose:
//! Shares frozen storage across native eval activations and bounds cached generations.
//!
//! Called from:
//! - Magician native metadata registration, publication and context attachment.
//!
//! Key details:
//! - Empty activation state does not allocate an Rc.
//! - Explicit metadata writes detach with copy-on-write; ordinary lookup never clones it.

use std::collections::VecDeque;
use std::ops::{Deref, DerefMut};
use std::rc::Rc;

/// Native metadata that is mutable until frozen or explicitly detached by its context.
#[derive(Clone)]
pub enum SharedStorage<T> {
    /// Storage still exclusive to the active registration.
    Local(T),
    /// Published storage that detaches on the first write.
    Shared(Rc<T>),
}

impl<T: Default> Default for SharedStorage<T> {
    /// Creates empty local storage without a reference-count allocation.
    fn default() -> Self { Self::Local(T::default()) }
}

impl<T> SharedStorage<T> {
    /// Attaches one already frozen metadata allocation.
    pub fn from_shared(value: Rc<T>) -> Self { Self::Shared(value) }
}

impl<T: Default> SharedStorage<T> {
    /// Freezes local metadata by moving it, without cloning its entries.
    pub fn share(&mut self) -> Rc<T> {
        let value = match std::mem::take(self) {
            Self::Local(value) => Rc::new(value),
            Self::Shared(value) => value,
        };
        *self = Self::Shared(Rc::clone(&value));
        value
    }
}

impl<T> Deref for SharedStorage<T> {
    type Target = T;

    /// Borrows native metadata without materialization.
    fn deref(&self) -> &T {
        match self { Self::Local(value) => value, Self::Shared(value) => value }
    }
}

impl<T: Clone> DerefMut for SharedStorage<T> {
    /// Gives an explicit writer private storage while preserving the cached catalog.
    fn deref_mut(&mut self) -> &mut T {
        match self { Self::Local(value) => value, Self::Shared(value) => Rc::make_mut(value) }
    }
}

impl<'a, T> IntoIterator for &'a SharedStorage<T> where &'a T: IntoIterator {
    type Item = <&'a T as IntoIterator>::Item;
    type IntoIter = <&'a T as IntoIterator>::IntoIter;

    /// Iterates the borrowed collection without copying entries.
    fn into_iter(self) -> Self::IntoIter { self.deref().into_iter() }
}

impl<'a, T: Clone> IntoIterator for &'a mut SharedStorage<T> where &'a mut T: IntoIterator {
    type Item = <&'a mut T as IntoIterator>::Item;
    type IntoIter = <&'a mut T as IntoIterator>::IntoIter;

    /// Detaches before exposing mutable elements.
    fn into_iter(self) -> Self::IntoIter { self.deref_mut().into_iter() }
}

/// Owns the cached generation snapshots in order of last use, oldest first.
pub struct GenerationCache<T, const CAPACITY: usize>(VecDeque<(u64, T)>);

impl<T, const CAPACITY: usize> GenerationCache<T, CAPACITY> {
    /// Starts with no retained generations and no allocation.
    pub const fn new() -> Self {
        assert!(CAPACITY > 0, "a generation cache needs at least one entry");
        Self(VecDeque::new())
    }

    /// Retains a lookup hit as the most recently used generation.
    pub fn get(&mut self, generation: u64) -> Option<&T> {
        let index = self.0.iter().position(|(key, _)| *key == generation)?;
        let entry = self.0.remove(index)?;
        self.0.push_back(entry);
        self.0.back().map(|(_, value)| value)
    }

    /// Publishes a snapshot and drops the stale or least recently used snapshot.
    pub fn insert(&mut self, generation: u64, value: T) {
        self.0.retain(|(key, _)| *key != generation);
        if self.0.len() == CAPACITY {
            self.0.pop_front();
        }
        self.0.push_back((generation, value));
    }
}

impl<T, const CAPACITY: usize> Default for GenerationCache<T, CAPACITY> {
    /// Starts with an empty cache at the declared capacity.
    fn default() -> Self {
        Self::new()
    }
}
