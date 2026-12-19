//! Purpose:
//! Aggregate decoded-size budget for one archive parse, charged against `memory_limit`.
//!
//! Called from:
//! - The native, ZIP, and tar full-archive parsers before they decode each entry.
//!
//! Key details:
//! - Per-entry ceilings alone do not bound an archive: many central records may point at one
//!   local ZIP entry, so each record would decode up to the ratio ceiling again. The budget
//!   sums every entry's declared output size and refuses past the archive-wide ceiling.
//! - The same bytes are charged through `elephc-memory-contract`, so a parse that would
//!   exceed `memory_limit` dies with PHP's memory fatal instead of aborting the allocator.

use super::*;

/// Running total of the bytes one archive parse has agreed to decode.
pub(super) struct ExpansionBudget {
    spent: usize,
    charge: elephc_memory_contract::Charge,
}

impl ExpansionBudget {
    /// Starts an empty budget that holds no charge yet.
    pub(super) fn new() -> Option<ExpansionBudget> {
        Some(ExpansionBudget {
            spent: 0,
            charge: elephc_memory_contract::Charge::new(0)?,
        })
    }

    /// Reserves `bytes` of decoded output. Returns `None` when the archive-wide ceiling
    /// would be crossed or the host refused the memory charge; nothing is reserved then.
    pub(super) fn spend(&mut self, bytes: usize) -> Option<()> {
        let total = self.spent.checked_add(bytes)?;
        if total > MAX_PHAR_ARCHIVE_DECOMPRESSED_BYTES {
            return None;
        }
        if !self.charge.grow(bytes) {
            return None;
        }
        self.spent = total;
        Some(())
    }

    /// Bytes reserved so far.
    #[cfg(test)]
    pub(super) fn spent(&self) -> usize {
        self.spent
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Entries that each fit the per-entry ceiling still fail once their sum crosses the
    /// archive-wide ceiling, and a refused spend reserves nothing.
    #[test]
    fn budget_refuses_the_sum_not_just_each_entry() {
        elephc_memory_contract::fake::reset();
        let mut budget = ExpansionBudget::new().unwrap();
        let half = MAX_PHAR_ARCHIVE_DECOMPRESSED_BYTES / 2;
        assert!(budget.spend(half).is_some());
        assert!(budget.spend(half).is_some());
        assert!(budget.spend(1).is_none());
        assert_eq!(budget.spent(), MAX_PHAR_ARCHIVE_DECOMPRESSED_BYTES);
        drop(budget);
        assert_eq!(elephc_memory_contract::fake::live(), 0);
    }

    /// The reservation is charged against the memory limit and a refusal is surfaced.
    #[test]
    fn budget_charges_the_memory_limit() {
        elephc_memory_contract::fake::reset();
        elephc_memory_contract::fake::set_limit(100);
        let mut budget = ExpansionBudget::new().unwrap();
        assert!(budget.spend(60).is_some());
        assert_eq!(elephc_memory_contract::fake::live(), 60);
        assert!(budget.spend(41).is_none());
        assert_eq!(budget.spent(), 60);
        elephc_memory_contract::fake::reset();
    }
}
