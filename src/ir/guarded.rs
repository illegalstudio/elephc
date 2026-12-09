//! Purpose:
//! A function-body table that fails loudly once codegen has released it.
//!
//! Called from:
//! - `crate::ir::function` (the instruction, block, value and local tables of a `Function`).
//!
//! Key details:
//! - Derefs to the plain `Vec`, so every reader and writer is unchanged while the table is live.
//! - [`GuardedVec::strip`] frees the allocation and raises a flag; from then on any access panics
//!   (in release builds too), so a pass that reads a body codegen already emitted and freed is a
//!   crash with a message, never a silently empty answer.

/// A `Vec` that can be released and then refuses every access.
#[derive(Debug, Clone)]
pub struct GuardedVec<T> {
    items: Vec<T>,
    stripped: bool,
}

impl<T> Default for GuardedVec<T> {
    fn default() -> Self {
        Self { items: Vec::new(), stripped: false }
    }
}

impl<T> GuardedVec<T> {
    /// Frees the table's memory; every later access panics.
    pub fn strip(&mut self) {
        self.items = Vec::new();
        self.stripped = true;
    }

    /// A table that was never filled and already refuses access (the body of a shell).
    pub fn stripped() -> Self {
        Self { items: Vec::new(), stripped: true }
    }

    /// Whether [`Self::strip`] released this table.
    pub fn is_stripped(&self) -> bool {
        self.stripped
    }

    #[cold]
    #[inline(never)]
    fn refuse() -> ! {
        panic!("an EIR function body was read after codegen released it; the fact must be computed before emission")
    }
}

impl<T> std::ops::Deref for GuardedVec<T> {
    type Target = Vec<T>;

    #[inline]
    fn deref(&self) -> &Vec<T> {
        if self.stripped {
            Self::refuse();
        }
        &self.items
    }
}

impl<T> std::ops::DerefMut for GuardedVec<T> {
    #[inline]
    fn deref_mut(&mut self) -> &mut Vec<T> {
        if self.stripped {
            Self::refuse();
        }
        &mut self.items
    }
}

impl<T> From<Vec<T>> for GuardedVec<T> {
    fn from(items: Vec<T>) -> Self {
        Self { items, stripped: false }
    }
}

impl<T> FromIterator<T> for GuardedVec<T> {
    fn from_iter<I: IntoIterator<Item = T>>(iter: I) -> Self {
        Self::from(iter.into_iter().collect::<Vec<T>>())
    }
}

impl<T> IntoIterator for GuardedVec<T> {
    type Item = T;
    type IntoIter = std::vec::IntoIter<T>;

    fn into_iter(self) -> Self::IntoIter {
        if self.stripped {
            Self::refuse();
        }
        self.items.into_iter()
    }
}

impl<'a, T> IntoIterator for &'a GuardedVec<T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<'a, T> IntoIterator for &'a mut GuardedVec<T> {
    type Item = &'a mut T;
    type IntoIter = std::slice::IterMut<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}

impl<T: PartialEq> PartialEq for GuardedVec<T> {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

#[cfg(test)]
mod tests {
    use super::GuardedVec;

    /// A live table behaves as a `Vec`; a stripped one frees its memory and refuses access.
    #[test]
    fn a_stripped_table_refuses_every_access() {
        let mut table: GuardedVec<u32> = vec![1, 2, 3].into();
        table.push(4);
        assert_eq!(table.len(), 4);
        table.strip();
        assert!(table.is_stripped());
        let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| table.len()));
        assert!(refused.is_err());
    }
}
