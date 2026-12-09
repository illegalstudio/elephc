//! Purpose:
//! An interned PHP type: one pointer instead of a 32-byte `PhpType` stored in every instruction.
//!
//! Called from:
//! - `crate::ir::instr` (`Instruction::result_php_type`).
//!
//! Key details:
//! - A program has a few thousand distinct result types and millions of instructions, so each
//!   distinct type is allocated once, leaked, and shared by reference. The leak is bounded by the
//!   number of distinct types, not by the number of instructions.
//! - The interner is per thread: no lock on the lowering path, and a type interned on two threads
//!   is two allocations that still compare equal (equality is structural, the pointer is only the
//!   fast path).
//! - `Deref<Target = PhpType>` keeps reads source-compatible. `clone()` is inherited from the
//!   trait and returns another `TypeRef`; use [`TypeRef::to_php`] for an owned `PhpType`.

use crate::types::PhpType;
use std::cell::RefCell;
use std::collections::HashSet;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::ops::Deref;

thread_local! {
    /// Every type this thread interned; the entries live for the rest of the process.
    static INTERNED: RefCell<HashSet<&'static PhpType>> = RefCell::new(HashSet::new());
}

/// A shared, immutable PHP type.
#[derive(Clone, Copy)]
pub struct TypeRef(&'static PhpType);

impl TypeRef {
    /// Interns `ty`, reusing the allocation of an equal type this thread saw before.
    pub fn new(ty: PhpType) -> Self {
        INTERNED.with(|set| {
            let mut set = set.borrow_mut();
            if let Some(found) = set.get(&ty) {
                return Self(found);
            }
            let leaked: &'static PhpType = Box::leak(Box::new(ty));
            set.insert(leaked);
            Self(leaked)
        })
    }

    /// An owned copy of the type.
    pub fn to_php(self) -> PhpType {
        self.0.clone()
    }
}

impl Deref for TypeRef {
    type Target = PhpType;

    /// Reads the interned type.
    fn deref(&self) -> &PhpType {
        self.0
    }
}

impl From<PhpType> for TypeRef {
    /// Interns an owned type.
    fn from(ty: PhpType) -> Self {
        Self::new(ty)
    }
}

impl From<&PhpType> for TypeRef {
    /// Interns a borrowed type.
    fn from(ty: &PhpType) -> Self {
        Self::new(ty.clone())
    }
}

impl PartialEq for TypeRef {
    /// Same allocation, or structurally equal.
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self.0, other.0) || self.0 == other.0
    }
}

impl Eq for TypeRef {}

impl PartialEq<PhpType> for TypeRef {
    /// Compares with an owned-type spelling.
    fn eq(&self, other: &PhpType) -> bool {
        self.0 == other
    }
}

impl PartialEq<TypeRef> for PhpType {
    /// Compares an owned type with an interned one.
    fn eq(&self, other: &TypeRef) -> bool {
        self == other.0
    }
}

impl Hash for TypeRef {
    /// Hashes the type itself, so a `TypeRef` and its `PhpType` agree.
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.hash(state);
    }
}

impl fmt::Debug for TypeRef {
    /// Prints the type.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl Default for TypeRef {
    /// The `Void` type.
    fn default() -> Self {
        Self::new(PhpType::Void)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A counter, not a size: equal types share one allocation, and an instruction carries one
    /// pointer instead of a 32-byte type.
    #[test]
    fn equal_types_share_one_allocation_and_the_handle_is_one_pointer() {
        let a = TypeRef::new(PhpType::Array(Box::new(PhpType::Int)));
        let b = TypeRef::new(PhpType::Array(Box::new(PhpType::Int)));
        assert!(std::ptr::eq(a.0, b.0), "equal types are interned once per thread");
        assert!(a == b && a == PhpType::Array(Box::new(PhpType::Int)));
        assert_eq!(std::mem::size_of::<TypeRef>(), std::mem::size_of::<usize>());
        assert!(std::mem::size_of::<PhpType>() > std::mem::size_of::<TypeRef>());
    }
}
