//! Purpose:
//! Lets a Rust bridge crate charge an allocation that lives outside the PHP heap against
//! the compiled program's `memory_limit`, so a request- or peer-driven size is bounded by
//! the limit PHP itself would enforce instead of an arbitrary fixed cap.
//!
//! Called from:
//! - `elephc-ffi`, `elephc-ftp`, `elephc-pgsql`, `elephc-crypto`, `elephc-tokenizer`, `elephc-web` and
//!   `elephc-magician` around every allocation whose size comes from PHP code or from a peer.
//!
//! Key details:
//! - The compiled runtime exports `elephc_memory_charge` / `elephc_memory_release`
//!   (`src/codegen_support/runtime/arrays/bridge_memory.rs`). Charging past
//!   `memory_limit` never returns in an ordinary program: the process dies with PHP's
//!   "Allowed memory size ... exhausted" fatal, exactly like a heap allocation. Where the
//!   host can return (a library boundary) `charge` reports a refusal and the bridge keeps
//!   its own failure path.
//! - Those symbols exist only in a linked compiled program. Every crate that uses this one
//!   invokes [`test_host!`] under `#[cfg(test)]` so its own test binary resolves them to the
//!   [`fake`] host; production staticlibs never define them.
//! - A [`Charge`] releases its bytes on drop. Transient buffers whose content is then
//!   copied into a PHP string release their charge, because the heap charges that string.

use std::alloc::{alloc_zeroed, Layout};
use std::ops::{Deref, DerefMut};

extern "C" {
    /// Charges `bytes`; returns 1 when accepted and 0 when the host refused and returned.
    fn elephc_memory_charge(bytes: u64) -> i64;
    /// Gives back `bytes` previously charged, saturating at zero.
    fn elephc_memory_release(bytes: u64);
}

/// Bytes charged against the program's `memory_limit`, released when dropped.
#[derive(Debug)]
pub struct Charge {
    bytes: u64,
}

impl Charge {
    /// Charges `bytes`. Returns `None` when the host refused and returned; over the limit
    /// in an ordinary program this call does not return at all (PHP's memory fatal).
    pub fn new(bytes: usize) -> Option<Charge> {
        let bytes = bytes as u64;
        if bytes == 0 {
            return Some(Charge { bytes });
        }
        // SAFETY: the host routine only reads its argument and updates its own counter.
        if unsafe { elephc_memory_charge(bytes) } == 0 {
            return None;
        }
        Some(Charge { bytes })
    }

    /// Charges `extra` more bytes on top of this charge, for a buffer that keeps growing.
    /// Returns false when the host refused and returned; this charge is then unchanged.
    pub fn grow(&mut self, extra: usize) -> bool {
        match Charge::new(extra) {
            Some(mut more) => {
                self.bytes += std::mem::take(&mut more.bytes);
                true
            }
            None => false,
        }
    }

    /// Returns how many bytes this charge currently holds.
    pub fn bytes(&self) -> usize {
        self.bytes as usize
    }
}

impl Drop for Charge {
    /// Releases every byte this charge holds.
    fn drop(&mut self) {
        if self.bytes != 0 {
            // SAFETY: the host routine only updates its own counter.
            unsafe { elephc_memory_release(self.bytes) };
        }
    }
}

/// A value together with the charge that accounts for its storage; both go away together.
#[derive(Debug)]
pub struct Charged<T> {
    value: T,
    charge: Charge,
}

impl<T> Charged<T> {
    /// Splits the value from its charge so the caller can drop them at different times.
    pub fn into_parts(self) -> (T, Charge) {
        (self.value, self.charge)
    }

    /// Returns the charge accounting for the value's storage.
    pub fn charge(&self) -> &Charge {
        &self.charge
    }
}

impl<T> Deref for Charged<T> {
    type Target = T;

    /// Borrows the charged value.
    fn deref(&self) -> &T {
        &self.value
    }
}

impl<T> DerefMut for Charged<T> {
    /// Mutably borrows the charged value.
    fn deref_mut(&mut self) -> &mut T {
        &mut self.value
    }
}

/// Allocates `len` zeroed bytes without aborting on failure. Returns `None` when the
/// allocator refuses; the memory comes straight from `alloc_zeroed`, so a large untouched
/// buffer stays lazily committed.
pub fn try_zeroed(len: usize) -> Option<Vec<u8>> {
    if len == 0 {
        return Some(Vec::new());
    }
    let layout = Layout::array::<u8>(len).ok()?;
    // SAFETY: the layout has a non-zero size; a non-null result is a live allocation of
    // exactly `len` zero bytes with the alignment `Vec<u8>` requires.
    unsafe {
        let ptr = alloc_zeroed(layout);
        if ptr.is_null() {
            return None;
        }
        Some(Vec::from_raw_parts(ptr, len, len))
    }
}

/// Charges `len` bytes, then allocates them zeroed. `None` means the host refused or the
/// allocator did; the charge is released in the second case.
pub fn charged_zeroed(len: usize) -> Option<Charged<Vec<u8>>> {
    let charge = Charge::new(len)?;
    let value = try_zeroed(len)?;
    Some(Charged { value, charge })
}

/// Charges `capacity` bytes, then reserves them in an empty vector. `None` means the host
/// refused or the allocator did.
pub fn charged_with_capacity(capacity: usize) -> Option<Charged<Vec<u8>>> {
    let charge = Charge::new(capacity)?;
    let mut value = Vec::new();
    value.try_reserve_exact(capacity).ok()?;
    Some(Charged { value, charge })
}

/// A host that counts charged bytes against a settable limit, for tests of this crate and
/// of every bridge that uses it. State is per thread, so parallel tests do not interfere.
#[doc(hidden)]
pub mod fake {
    use std::cell::Cell;

    thread_local! {
        /// Bytes currently charged on this thread.
        static LIVE: Cell<u64> = const { Cell::new(0) };
        /// The limit charges are checked against; `u64::MAX` is unlimited.
        static LIMIT: Cell<u64> = const { Cell::new(u64::MAX) };
        /// How many charges this thread's host refused.
        static REFUSED: Cell<u64> = const { Cell::new(0) };
    }

    /// Makes every later charge on this thread fail once `live + bytes` exceeds `limit`.
    pub fn set_limit(limit: u64) {
        LIMIT.with(|cell| cell.set(limit));
    }

    /// Clears the counters and lifts the limit for this thread.
    pub fn reset() {
        LIVE.with(|cell| cell.set(0));
        LIMIT.with(|cell| cell.set(u64::MAX));
        REFUSED.with(|cell| cell.set(0));
    }

    /// Bytes currently charged on this thread.
    pub fn live() -> u64 {
        LIVE.with(Cell::get)
    }

    /// How many charges this thread's host refused.
    pub fn refused() -> u64 {
        REFUSED.with(Cell::get)
    }

    /// Mirrors the runtime's `elephc_memory_charge`, but refuses by returning 0.
    pub fn charge(bytes: u64) -> i64 {
        let live = LIVE.with(Cell::get);
        let fits = live
            .checked_add(bytes)
            .is_some_and(|total| total <= LIMIT.with(Cell::get));
        if !fits {
            REFUSED.with(|cell| cell.set(cell.get() + 1));
            return 0;
        }
        LIVE.with(|cell| cell.set(live + bytes));
        1
    }

    /// Mirrors the runtime's `elephc_memory_release`, saturating at zero.
    pub fn release(bytes: u64) {
        LIVE.with(|cell| cell.set(cell.get().saturating_sub(bytes)));
    }
}

/// Defines the host symbols for a crate's own test binary, backed by [`fake`]. Invoke it
/// once, under `#[cfg(test)]`, in every crate that charges through this one.
#[macro_export]
macro_rules! test_host {
    () => {
        #[no_mangle]
        extern "C" fn elephc_memory_charge(bytes: u64) -> i64 {
            $crate::fake::charge(bytes)
        }

        #[no_mangle]
        extern "C" fn elephc_memory_release(bytes: u64) {
            $crate::fake::release(bytes)
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    test_host!();

    /// A charge counts against the host and gives its bytes back when dropped.
    #[test]
    fn charge_is_released_on_drop() {
        fake::reset();
        let charge = Charge::new(100).unwrap();
        assert_eq!(fake::live(), 100);
        assert_eq!(charge.bytes(), 100);
        drop(charge);
        assert_eq!(fake::live(), 0);
    }

    /// A charge past the limit is refused and leaves the counter untouched.
    #[test]
    fn refused_charge_changes_nothing() {
        fake::reset();
        fake::set_limit(50);
        assert!(Charge::new(51).is_none());
        assert_eq!(fake::live(), 0);
        assert_eq!(fake::refused(), 1);
        assert!(Charge::new(50).is_some());
    }

    /// A request whose sum with the live bytes overflows is refused, not wrapped.
    #[test]
    fn overflowing_charge_is_refused() {
        fake::reset();
        let _held = Charge::new(10).unwrap();
        assert!(Charge::new(usize::MAX).is_none());
        assert_eq!(fake::live(), 10);
    }

    /// Growing adds to the same charge, a refused grow keeps what was held, and one drop
    /// releases the total.
    #[test]
    fn grow_accumulates_and_a_refused_grow_keeps_the_charge() {
        fake::reset();
        fake::set_limit(100);
        let mut charge = Charge::new(40).unwrap();
        assert!(charge.grow(40));
        assert_eq!((charge.bytes(), fake::live()), (80, 80));
        assert!(!charge.grow(21));
        assert_eq!((charge.bytes(), fake::live()), (80, 80));
        drop(charge);
        assert_eq!(fake::live(), 0);
    }

    /// A zero-byte charge never reaches the host.
    #[test]
    fn zero_byte_charge_skips_the_host() {
        fake::reset();
        fake::set_limit(0);
        assert!(Charge::new(0).is_some());
        assert_eq!(fake::refused(), 0);
    }

    /// Release saturates at zero when more is released than was charged.
    #[test]
    fn release_saturates_at_zero() {
        fake::reset();
        let _held = Charge::new(5).unwrap();
        fake::release(50);
        assert_eq!(fake::live(), 0);
    }

    /// The zeroed helper charges its length, returns zeroed bytes, and releases on drop.
    #[test]
    fn charged_zeroed_holds_the_charge_with_the_buffer() {
        fake::reset();
        fake::set_limit(64);
        let buffer = charged_zeroed(32).unwrap();
        assert_eq!(buffer.len(), 32);
        assert!(buffer.iter().all(|byte| *byte == 0));
        assert_eq!(fake::live(), 32);
        assert!(charged_zeroed(33).is_none());
        drop(buffer);
        assert_eq!(fake::live(), 0);
    }

    /// The capacity helper reserves its capacity under a charge and refuses over the limit.
    #[test]
    fn charged_with_capacity_reserves_under_a_charge() {
        fake::reset();
        fake::set_limit(16);
        let buffer = charged_with_capacity(16).unwrap();
        assert!(buffer.capacity() >= 16);
        assert_eq!(buffer.len(), 0);
        assert!(charged_with_capacity(1).is_none());
    }

    /// An impossible allocation fails without aborting and releases its charge.
    #[test]
    fn impossible_allocation_releases_its_charge() {
        fake::reset();
        assert!(charged_zeroed(usize::MAX / 2).is_none());
        assert_eq!(fake::live(), 0);
        assert!(try_zeroed(usize::MAX).is_none());
    }
}
