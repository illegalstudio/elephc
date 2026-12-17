//! Purpose:
//! The operand list of an EIR instruction: up to three value ids stored inline, a heap list past
//! that.
//!
//! Called from:
//! - `crate::ir::instr` (`Instruction::operands`).
//!
//! Key details:
//! - Most instructions take at most three operands (the Symfony skeleton averages 1.6 per
//!   instruction), so a `Vec<ValueId>` cost an allocation, an 8-byte-aligned 16-byte block and a
//!   24-byte header per instruction. This type is 16 bytes and allocates only when a fourth
//!   operand arrives.
//! - It dereferences to `[ValueId]`, so reading (`len`, `first`, `get`, `iter`, indexing,
//!   `contains`) is unchanged. Edits that change the length (`push`, `insert`, `remove`,
//!   `truncate`, `clear`, `retain`, `extend`) are methods here.

use crate::ir::ValueId;
use std::ops::{Deref, DerefMut};

/// How many operands live inline.
const INLINE: usize = 3;

/// An instruction's operand ids.
#[derive(Clone)]
pub enum Operands {
    /// Up to [`INLINE`] ids in place; only `items[..len]` is meaningful.
    Inline { len: u8, items: [ValueId; INLINE] },
    /// More than [`INLINE`] ids.
    Heap(Box<Vec<ValueId>>),
}

/// Filler for the unused inline slots.
fn filler() -> ValueId {
    ValueId::from_raw(0)
}

impl Operands {
    /// An empty list.
    pub fn new() -> Self {
        Self::Inline { len: 0, items: [filler(); INLINE] }
    }

    /// The ids as a slice.
    pub fn as_slice(&self) -> &[ValueId] {
        self
    }

    /// The capacity of the spilled list, 0 while the ids are inline (for the memory report).
    pub fn heap_capacity(&self) -> usize {
        match self {
            Self::Inline { .. } => 0,
            Self::Heap(list) => list.capacity(),
        }
    }

    /// Appends one id.
    pub fn push(&mut self, value: ValueId) {
        match self {
            Self::Inline { len, items } if usize::from(*len) < INLINE => {
                items[usize::from(*len)] = value;
                *len += 1;
            }
            Self::Inline { len, items } => {
                let mut spilled = Vec::with_capacity(INLINE + 1);
                spilled.extend_from_slice(&items[..usize::from(*len)]);
                spilled.push(value);
                *self = Self::Heap(Box::new(spilled));
            }
            Self::Heap(list) => list.push(value),
        }
    }

    /// Edits the list as a `Vec`, then stores it back in its canonical shape.
    fn edit<R>(&mut self, edit: impl FnOnce(&mut Vec<ValueId>) -> R) -> R {
        let mut list = self.to_vec();
        let result = edit(&mut list);
        *self = Self::from(list);
        result
    }

    /// Inserts `value` at `index`.
    pub fn insert(&mut self, index: usize, value: ValueId) {
        self.edit(|list| list.insert(index, value));
    }

    /// Removes and returns the id at `index`.
    pub fn remove(&mut self, index: usize) -> ValueId {
        self.edit(|list| list.remove(index))
    }

    /// Keeps the first `len` ids.
    pub fn truncate(&mut self, len: usize) {
        if let Self::Inline { len: current, .. } = self {
            if len < usize::from(*current) {
                *current = len as u8;
            }
            return;
        }
        self.edit(|list| list.truncate(len));
    }

    /// Removes every id.
    pub fn clear(&mut self) {
        *self = Self::new();
    }

    /// Keeps the ids the predicate accepts.
    pub fn retain(&mut self, keep: impl FnMut(&ValueId) -> bool) {
        self.edit(|list| list.retain(keep));
    }

    /// Removes and returns the last id.
    pub fn pop(&mut self) -> Option<ValueId> {
        self.edit(|list| list.pop())
    }
}

impl Default for Operands {
    /// An empty list.
    fn default() -> Self {
        Self::new()
    }
}

impl Deref for Operands {
    type Target = [ValueId];

    /// Reads the ids.
    fn deref(&self) -> &[ValueId] {
        match self {
            Self::Inline { len, items } => &items[..usize::from(*len)],
            Self::Heap(list) => list,
        }
    }
}

impl DerefMut for Operands {
    /// Rewrites ids in place (the length does not change).
    fn deref_mut(&mut self) -> &mut [ValueId] {
        match self {
            Self::Inline { len, items } => &mut items[..usize::from(*len)],
            Self::Heap(list) => list,
        }
    }
}

impl From<Vec<ValueId>> for Operands {
    /// Inline when it fits, otherwise keeps the vector.
    fn from(list: Vec<ValueId>) -> Self {
        if list.len() <= INLINE {
            Self::from(list.as_slice())
        } else {
            Self::Heap(Box::new(list))
        }
    }
}

impl From<&[ValueId]> for Operands {
    /// Copies the ids.
    fn from(list: &[ValueId]) -> Self {
        if list.len() <= INLINE {
            let mut items = [filler(); INLINE];
            items[..list.len()].copy_from_slice(list);
            Self::Inline { len: list.len() as u8, items }
        } else {
            Self::Heap(Box::new(list.to_vec()))
        }
    }
}

impl<const N: usize> From<[ValueId; N]> for Operands {
    /// Copies a fixed-size list.
    fn from(list: [ValueId; N]) -> Self {
        Self::from(list.as_slice())
    }
}

impl FromIterator<ValueId> for Operands {
    /// Collects ids.
    fn from_iter<I: IntoIterator<Item = ValueId>>(iter: I) -> Self {
        Self::from(iter.into_iter().collect::<Vec<_>>())
    }
}

impl Extend<ValueId> for Operands {
    /// Appends ids.
    fn extend<I: IntoIterator<Item = ValueId>>(&mut self, iter: I) {
        for value in iter {
            self.push(value);
        }
    }
}

impl<'a> IntoIterator for &'a Operands {
    type Item = &'a ValueId;
    type IntoIter = std::slice::Iter<'a, ValueId>;

    /// Iterates by reference.
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<'a> IntoIterator for &'a mut Operands {
    type Item = &'a mut ValueId;
    type IntoIter = std::slice::IterMut<'a, ValueId>;

    /// Iterates by mutable reference.
    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}

impl<const N: usize> PartialEq<[ValueId; N]> for Operands {
    /// Compares with a fixed-size list.
    fn eq(&self, other: &[ValueId; N]) -> bool {
        **self == *other.as_slice()
    }
}

impl<const N: usize> PartialEq<&[ValueId; N]> for Operands {
    /// Compares with a borrowed fixed-size list.
    fn eq(&self, other: &&[ValueId; N]) -> bool {
        **self == *other.as_slice()
    }
}

impl PartialEq<&[ValueId]> for Operands {
    /// Compares with a borrowed slice.
    fn eq(&self, other: &&[ValueId]) -> bool {
        **self == **other
    }
}

impl IntoIterator for Operands {
    type Item = ValueId;
    type IntoIter = std::vec::IntoIter<ValueId>;

    /// Iterates by value.
    fn into_iter(self) -> Self::IntoIter {
        self.to_vec().into_iter()
    }
}

impl PartialEq for Operands {
    /// Same ids in the same order.
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

impl Eq for Operands {}

impl PartialEq<Vec<ValueId>> for Operands {
    /// Compares with a vector.
    fn eq(&self, other: &Vec<ValueId>) -> bool {
        **self == **other
    }
}

impl PartialEq<[ValueId]> for Operands {
    /// Compares with a slice.
    fn eq(&self, other: &[ValueId]) -> bool {
        **self == *other
    }
}

impl std::hash::Hash for Operands {
    /// Hashes the ids.
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        (**self).hash(state);
    }
}

impl std::fmt::Debug for Operands {
    /// Prints the ids like a list.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        (**self).fmt(f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A counter, not a size: operand lists up to three ids never allocate, a fourth spills, and
    /// the handle stays 16 bytes.
    #[test]
    fn up_to_three_operands_stay_inline_and_the_fourth_spills() {
        let id = ValueId::from_raw;
        let mut list = Operands::new();
        for raw in 1..=3 {
            list.push(id(raw));
            assert!(matches!(list, Operands::Inline { .. }), "{raw} operands stay inline");
        }
        list.push(id(4));
        assert!(matches!(list, Operands::Heap(_)), "the fourth operand spills");
        assert_eq!(&*list, &[id(1), id(2), id(3), id(4)]);
        list.truncate(2);
        assert_eq!(&*list, &[id(1), id(2)]);
        assert_eq!(std::mem::size_of::<Operands>(), 16);
        assert_eq!(Operands::from(vec![id(7)]), vec![id(7)]);
    }
}
