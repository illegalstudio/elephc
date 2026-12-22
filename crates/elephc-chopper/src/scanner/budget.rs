//! Purpose:
//! Lets a host charge the scanner's growing lists against its own memory limit before they
//! grow, so a source of many short tokens cannot allocate past the limit the host enforces.
//!
//! Called from:
//! - `super::lex::Lexer`, whose token, error and warning lists are [`ScanList`]s.
//! - `crate::syntax::php_tokenizer::highlight`, which charges the snapshot it keeps.
//!
//! Key details:
//! - This crate links no host: the caller passes a [`ChargeFn`] that charges and answers an
//!   owner giving the bytes back when dropped (the tokenizer bridge and Magician wrap
//!   `elephc-memory-contract`'s `Charge`).
//! - Charges are taken in chunks of at least [`CHUNK`] bytes, so the host is called a few
//!   times per scan rather than once per token; a budget over-charges by less than one chunk.
//! - A refused charge refuses the whole budget: lists stop growing, and the caller discards
//!   the scan. In an ordinary compiled program the host does not refuse; it raises PHP's
//!   memory fatal instead.
//! - Without a budget, lists grow as plain vectors: the compiler and `token_get_all()` pay
//!   one branch per growth.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::ops::Deref;

/// Charges a byte count against the host's memory limit before it is allocated. Answers an
/// owner that gives the bytes back when dropped, or `None` when the host refused.
pub type ChargeFn = fn(usize) -> Option<Box<dyn Any>>;

/// The smallest charge a budget asks the host for.
pub const CHUNK: usize = 64 * 1024;

/// Bytes charged against a host's memory limit, given back when dropped.
pub struct ScanBudget {
    /// The host's charge function.
    charge: ChargeFn,
    /// The owners of every chunk charged so far.
    chunks: RefCell<Vec<Box<dyn Any>>>,
    /// Charged bytes not yet taken.
    credit: Cell<usize>,
    /// The charge the host refused, or zero while it has refused none.
    refused: Cell<usize>,
}

impl ScanBudget {
    /// Creates an empty budget over the host's charge function.
    pub fn new(charge: ChargeFn) -> Self {
        Self { charge, chunks: RefCell::new(Vec::new()), credit: Cell::new(0), refused: Cell::new(0) }
    }

    /// Takes `bytes` from the charged credit, charging at least one more chunk first when the
    /// credit is short. Answers false, and keeps answering false, once the host refused.
    pub fn take(&self, bytes: usize) -> bool {
        if self.refused() {
            return false;
        }
        if bytes > self.credit.get() {
            let chunk = bytes.max(CHUNK);
            let Some(owner) = (self.charge)(chunk) else {
                self.refused.set(chunk);
                return false;
            };
            self.chunks.borrow_mut().push(owner);
            self.credit.set(self.credit.get() + chunk);
        }
        self.credit.set(self.credit.get() - bytes);
        true
    }

    /// Reports whether the host refused a charge.
    pub fn refused(&self) -> bool {
        self.refused.get() != 0
    }

    /// Returns the byte count of the charge the host refused, or zero while it has refused none.
    pub fn refused_bytes(&self) -> usize {
        self.refused.get()
    }
}

/// The heap bytes one list entry owns besides its slot in the list.
pub(crate) trait ScanEntry {
    /// Returns the bytes this entry owns outside the list's own storage.
    fn heap_bytes(&self) -> usize;
}

/// One of the scanner's growing lists; under a budget, its growth and its entries' text are
/// charged before the list keeps them.
pub(crate) struct ScanList<'b, T> {
    /// The entries in scan order.
    items: Vec<T>,
    /// The budget charged before the list grows, if any.
    budget: Option<&'b ScanBudget>,
}

impl<'b, T: ScanEntry> ScanList<'b, T> {
    /// Creates an empty list, charged against `budget` when one is given.
    pub(crate) fn new(budget: Option<&'b ScanBudget>) -> Self {
        Self { items: Vec::new(), budget }
    }

    /// Appends one entry. Under a budget, the entry's text and any growth of the list are
    /// charged first; once the budget is refused the entry is dropped and the list stays put.
    pub(crate) fn push(&mut self, item: T) {
        if let Some(budget) = self.budget {
            let mut bytes = item.heap_bytes();
            let grow = self.items.len() == self.items.capacity();
            let more = self.items.capacity().max(4);
            if grow {
                bytes += more * std::mem::size_of::<T>();
            }
            if !budget.take(bytes) {
                return;
            }
            if grow {
                self.items.reserve_exact(more);
            }
        }
        self.items.push(item);
    }

    /// Hands over the entries.
    pub(crate) fn into_vec(self) -> Vec<T> {
        self.items
    }
}

impl<T> Deref for ScanList<'_, T> {
    type Target = [T];

    /// Reads the entries in scan order.
    fn deref(&self) -> &[T] {
        &self.items
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local! {
        /// Bytes the test host has charged and not yet been given back.
        static LIVE: Cell<usize> = const { Cell::new(0) };
        /// The test host's limit.
        static LIMIT: Cell<usize> = const { Cell::new(usize::MAX) };
    }

    /// Gives a test charge back when dropped.
    struct Owner(usize);

    impl Drop for Owner {
        /// Returns the owned bytes to the test host.
        fn drop(&mut self) {
            LIVE.with(|live| live.set(live.get() - self.0));
        }
    }

    /// Charges `bytes` against the test host's limit.
    fn charge(bytes: usize) -> Option<Box<dyn Any>> {
        let live = LIVE.with(Cell::get);
        if live + bytes > LIMIT.with(Cell::get) {
            return None;
        }
        LIVE.with(|cell| cell.set(live + bytes));
        Some(Box::new(Owner(bytes)))
    }

    /// An entry owning `0` heap bytes.
    impl ScanEntry for u64 {
        /// Owns nothing outside the list.
        fn heap_bytes(&self) -> usize {
            0
        }
    }

    /// Verifies a list charges its growth in chunks, keeps every entry while the host accepts,
    /// and gives every byte back when the budget is dropped.
    #[test]
    fn list_growth_is_charged_in_chunks_and_given_back() {
        LIMIT.with(|limit| limit.set(usize::MAX));
        {
            let budget = ScanBudget::new(charge);
            let mut list = ScanList::new(Some(&budget));
            for value in 0..20_000u64 {
                list.push(value);
            }
            assert_eq!(list.len(), 20_000);
            let charged = LIVE.with(Cell::get);
            assert!(charged >= list.into_vec().capacity() * 8);
            assert!(!budget.refused());
        }
        assert_eq!(LIVE.with(Cell::get), 0);
    }

    /// Verifies the highlight scan skips the TOKEN_PARSE validation passes, whose errors it
    /// discards and whose heredoc index would be a token-sized allocation outside the budget,
    /// while the plain scan still runs them.
    #[test]
    fn the_highlight_scan_skips_token_parse_validation() {
        for source in [&b"<?php __halt_compiler x;"[..], b"<?php $a = <<<EOT\n  a\n b\n  EOT;\n"] {
            let (_, errors, _) = crate::scanner::lex::scan(source);
            assert!(!errors.is_empty(), "{}", String::from_utf8_lossy(source));
            let (_, errors, _) = crate::scanner::lex::scan_highlight(source, None);
            assert!(errors.is_empty(), "{}: {errors:?}", String::from_utf8_lossy(source));
        }
    }

    /// Verifies a refused charge stops the list, keeps refusing, and gives back what it took.
    #[test]
    fn a_refused_charge_stops_the_list() {
        LIMIT.with(|limit| limit.set(CHUNK));
        {
            let budget = ScanBudget::new(charge);
            let mut list = ScanList::new(Some(&budget));
            for value in 0..20_000u64 {
                list.push(value);
            }
            assert!(budget.refused());
            assert!(budget.refused_bytes() >= CHUNK);
            assert!(list.len() * 8 <= CHUNK);
            assert!(!budget.take(1));
        }
        assert_eq!(LIVE.with(Cell::get), 0);
        LIMIT.with(|limit| limit.set(usize::MAX));
    }
}
