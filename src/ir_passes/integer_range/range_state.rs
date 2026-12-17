//! Purpose:
//! The path-local fact map of the integer range analysis: a persistent hash trie from SSA values
//! to inclusive ranges whose clone is a pointer copy.
//!
//! Called from:
//! - `crate::ir_passes::integer_range`, as its `RangeState`.
//!
//! Key details:
//! - The analysis keeps one entry state per block and clones the running state on every CFG
//!   edge. With a flat `HashMap` that is O(facts) per edge, so a function with thousands of
//!   blocks each adding a fact copied O(blocks x facts) words. Here an edge's state shares every
//!   untouched node with the block's state, and an insert or removal copies one root-to-leaf
//!   path (at most seven small nodes).
//! - The trie is keyed by the raw value index, five bits per level, so it is deterministic and
//!   needs no hashing. Iteration order is never observed: every consumer applies a pure
//!   per-entry function (`retain`) or asks for one key (`get`).
//! - `retain` first collects the entries to change, then applies them, so a pass that changes
//!   nothing leaves every node shared.

use std::rc::Rc;

use crate::ir::ValueId;

use super::IntRange;

#[cfg(test)]
thread_local! {
    /// Words copied or visited by this thread's states, for the complexity tests.
    pub(super) static WORK: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Charges `amount` words of work to the test counter.
#[cfg(test)]
fn charge(amount: usize) {
    WORK.with(|work| work.set(work.get() + amount as u64));
}

/// Bits of the key consumed per trie level.
const BITS: u32 = 5;
/// Mask of one level's index.
const MASK: u32 = (1 << BITS) - 1;

/// One slot of a node: a stored fact or a deeper node.
#[derive(Clone)]
enum Entry {
    Leaf(u32, IntRange),
    Node(Rc<Branch>),
}

/// A sparse 32-way node: `bitmap` marks the occupied indices, `entries` holds them in order.
#[derive(Clone, Default)]
struct Branch {
    bitmap: u32,
    entries: Vec<Entry>,
}

impl Branch {
    /// Position of `bit` among the occupied entries.
    fn position(&self, bit: u32) -> usize {
        (self.bitmap & (bit - 1)).count_ones() as usize
    }
}

/// Builds the node that holds two distinct keys below `shift`.
fn join_leaves(first: (u32, IntRange), second: (u32, IntRange), shift: u32) -> Rc<Branch> {
    let first_index = (first.0 >> shift) & MASK;
    let second_index = (second.0 >> shift) & MASK;
    let mut branch = Branch::default();
    if first_index == second_index {
        branch.bitmap = 1 << first_index;
        branch.entries.push(Entry::Node(join_leaves(first, second, shift + BITS)));
    } else {
        branch.bitmap = (1 << first_index) | (1 << second_index);
        let (low, high) = if first_index < second_index { (first, second) } else { (second, first) };
        branch.entries.push(Entry::Leaf(low.0, low.1));
        branch.entries.push(Entry::Leaf(high.0, high.1));
    }
    Rc::new(branch)
}

/// Persistent map from SSA values to their proven ranges.
#[derive(Clone, Default)]
pub(super) struct RangeState {
    root: Option<Rc<Branch>>,
    len: usize,
}

impl RangeState {
    /// Number of facts held.
    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.len
    }

    /// Whether no fact is held.
    #[cfg(test)]
    pub(super) fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The range recorded for `value`, if any.
    pub(super) fn get(&self, value: &ValueId) -> Option<&IntRange> {
        let key = value.as_raw();
        let mut node = self.root.as_deref()?;
        let mut shift = 0;
        loop {
            let bit = 1u32 << ((key >> shift) & MASK);
            if node.bitmap & bit == 0 {
                return None;
            }
            match &node.entries[node.position(bit)] {
                Entry::Leaf(found, range) => return (*found == key).then_some(range),
                Entry::Node(child) => {
                    node = child;
                    shift += BITS;
                }
            }
        }
    }

    /// Records `range` for `value`, replacing any earlier fact.
    pub(super) fn insert(&mut self, value: ValueId, range: IntRange) {
        let root = self.root.get_or_insert_with(|| Rc::new(Branch::default()));
        if insert_into(root, value.as_raw(), range, 0) {
            self.len += 1;
        }
    }

    /// Forgets the fact about `value`.
    pub(super) fn remove(&mut self, value: &ValueId) {
        if self.get(value).is_none() {
            return;
        }
        if let Some(root) = self.root.as_mut() {
            remove_from(root, value.as_raw(), 0);
        }
        self.len -= 1;
    }

    /// Keeps the facts for which `keep` answers true, letting it rewrite a kept range.
    ///
    /// Only the changed entries are written back, so an unchanged map stays fully shared.
    pub(super) fn retain(&mut self, mut keep: impl FnMut(&ValueId, &mut IntRange) -> bool) {
        let mut changes: Vec<(u32, Option<IntRange>)> = Vec::new();
        if let Some(root) = self.root.as_deref() {
            visit(root, &mut |key, range| {
                let mut updated = *range;
                if !keep(&ValueId::from_raw(key), &mut updated) {
                    changes.push((key, None));
                } else if updated != *range {
                    changes.push((key, Some(updated)));
                }
            });
        }
        for (key, change) in changes {
            match change {
                Some(range) => self.insert(ValueId::from_raw(key), range),
                None => self.remove(&ValueId::from_raw(key)),
            }
        }
    }
}

impl FromIterator<(ValueId, IntRange)> for RangeState {
    /// Builds a state from facts; a later fact for the same value replaces an earlier one.
    fn from_iter<I: IntoIterator<Item = (ValueId, IntRange)>>(facts: I) -> Self {
        let mut state = RangeState::default();
        for (value, range) in facts {
            state.insert(value, range);
        }
        state
    }
}

/// Calls `visit_leaf` for every fact below `branch`.
fn visit(branch: &Branch, visit_leaf: &mut dyn FnMut(u32, &IntRange)) {
    for entry in &branch.entries {
        #[cfg(test)]
        charge(1);
        match entry {
            Entry::Leaf(key, range) => visit_leaf(*key, range),
            Entry::Node(child) => visit(child, visit_leaf),
        }
    }
}

/// Inserts below `node`, copying only the shared nodes on the path. Returns whether a fact was added.
fn insert_into(node: &mut Rc<Branch>, key: u32, range: IntRange, shift: u32) -> bool {
    #[cfg(test)]
    charge(if Rc::strong_count(node) > 1 { node.entries.len() + 1 } else { 1 });
    let branch = Rc::make_mut(node);
    let bit = 1u32 << ((key >> shift) & MASK);
    let position = branch.position(bit);
    if branch.bitmap & bit == 0 {
        branch.bitmap |= bit;
        branch.entries.insert(position, Entry::Leaf(key, range));
        return true;
    }
    match &mut branch.entries[position] {
        Entry::Leaf(found, existing) => {
            if *found == key {
                *existing = range;
                false
            } else {
                let joined = join_leaves((*found, *existing), (key, range), shift + BITS);
                branch.entries[position] = Entry::Node(joined);
                true
            }
        }
        Entry::Node(child) => insert_into(child, key, range, shift + BITS),
    }
}

/// Removes `key` below `node`, which holds it, copying the shared nodes on the path.
fn remove_from(node: &mut Rc<Branch>, key: u32, shift: u32) {
    let branch = Rc::make_mut(node);
    let bit = 1u32 << ((key >> shift) & MASK);
    let position = branch.position(bit);
    let emptied = match &mut branch.entries[position] {
        Entry::Leaf(..) => true,
        Entry::Node(child) => {
            remove_from(child, key, shift + BITS);
            child.bitmap == 0
        }
    };
    if emptied {
        branch.entries.remove(position);
        branch.bitmap &= !bit;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn range(low: i64) -> IntRange {
        IntRange { lo: low, hi: low + 1 }
    }

    /// A model check against `HashMap` over colliding and spread keys, with clones diverging.
    #[test]
    fn matches_a_hash_map_and_clones_are_independent() {
        let mut state = RangeState::default();
        let mut model = std::collections::HashMap::new();
        let keys: Vec<u32> = (0..2000).map(|index| index * 7919 % 100_003).chain([0, 1, 31, 32, 1023, 1024, u32::MAX >> 1]).collect();
        for (round, &key) in keys.iter().enumerate() {
            state.insert(ValueId::from_raw(key), range(round as i64));
            model.insert(key, range(round as i64));
        }
        let snapshot = state.clone();
        let snapshot_model = model.clone();
        for &key in keys.iter().step_by(3) {
            state.remove(&ValueId::from_raw(key));
            model.remove(&key);
        }
        state.retain(|value, range| {
            range.lo += 1;
            range.hi += 1;
            value.as_raw() % 5 != 0
        });
        model.retain(|key, range| {
            range.lo += 1;
            range.hi += 1;
            key % 5 != 0
        });
        assert_eq!(state.len(), model.len());
        for key in 0..100_100u32 {
            assert_eq!(state.get(&ValueId::from_raw(key)), model.get(&key), "key {key}");
        }
        assert_eq!(snapshot.len(), snapshot_model.len());
        for (key, expected) in &snapshot_model {
            assert_eq!(snapshot.get(&ValueId::from_raw(*key)), Some(expected));
        }
    }

    /// An empty map answers nothing and an absent removal is a no-op.
    #[test]
    fn empty_and_absent_keys() {
        let mut state = RangeState::default();
        assert!(state.is_empty());
        assert_eq!(state.get(&ValueId::from_raw(3)), None);
        state.remove(&ValueId::from_raw(3));
        state.insert(ValueId::from_raw(3), range(1));
        state.remove(&ValueId::from_raw(4));
        assert_eq!(state.len(), 1);
        state.remove(&ValueId::from_raw(3));
        assert!(state.is_empty());
    }
}
