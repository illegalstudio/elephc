//! Purpose:
//! Owns the physical unaligned reads and writes used by Magician's raw-pointer builtins.
//!
//! Called from:
//! - Magician's `ptr_get`, `ptr_set`, `ptr_read_*`, and `ptr_write_*` eval implementations.
//!
//! Key details:
//! - Magician validates PHP values and reports diagnostics.
//! - Memoir alone dereferences the validated native address.

use core::sync::atomic::{AtomicPtr, AtomicU64, Ordering};

pub use crate::RawIntegerWidth;

/// Borrows an aligned native range after checking its length and address.
///
/// # Safety
/// A nonempty accepted range must hold initialized values within one allocation. The borrow
/// must not outlive that allocation or overlap any mutation of its contents.
#[inline]
pub unsafe fn borrow_slice<'a, T>(pointer: *const T, length: usize) -> Option<&'a [T]> {
    if length == 0 {
        return Some(&[]);
    }
    let bytes = core::mem::size_of::<T>().checked_mul(length)?;
    if pointer.is_null() || !pointer.is_aligned() || bytes > isize::MAX as usize {
        return None;
    }
    Some(unsafe { core::slice::from_raw_parts(pointer, length) })
}

/// One atomic slot that publishes borrowed native storage without acquiring its allocation.
pub struct AtomicBorrowedPointer<T> {
    pointer: AtomicPtr<T>,
}

impl<T> AtomicBorrowedPointer<T> {
    /// Creates an empty pointer slot.
    pub const fn new() -> Self {
        Self { pointer: AtomicPtr::new(core::ptr::null_mut()) }
    }

    /// Publishes one process-lifetime borrow with release ordering.
    pub fn store(&self, pointer: *mut T) {
        self.pointer.store(pointer, Ordering::Release);
    }

    /// Loads the current borrowed pointer with acquire ordering.
    pub fn load(&self) -> *mut T {
        self.pointer.load(Ordering::Acquire)
    }

    /// Publishes one stack-scoped borrow and restores its predecessor when the guard drops.
    ///
    /// # Safety
    /// `pointer` must remain live and immobile until the returned guard is dropped. All readers
    /// must obey the same thread and reentrancy contract as the foreign callback surface.
    pub unsafe fn publish_scoped(&self, pointer: *mut T) -> AtomicBorrowedPointerGuard<'_, T> {
        let previous = self.pointer.swap(pointer, Ordering::SeqCst);
        AtomicBorrowedPointerGuard { slot: self, previous }
    }
}

impl<T> Default for AtomicBorrowedPointer<T> {
    /// Creates an empty pointer slot.
    fn default() -> Self {
        Self::new()
    }
}

/// Restores a scoped atomic pointer publication on every exit path.
pub struct AtomicBorrowedPointerGuard<'a, T> {
    slot: &'a AtomicBorrowedPointer<T>,
    previous: *mut T,
}

impl<T> Drop for AtomicBorrowedPointerGuard<'_, T> {
    /// Restores the pointer that was visible before this scoped publication.
    fn drop(&mut self) {
        self.slot.pointer.store(self.previous, Ordering::SeqCst);
    }
}

/// Reads one integer from a validated, possibly unaligned native address.
///
/// # Safety
/// `address` must be readable for the selected width. Its allocation must remain live for the
/// complete read.
#[inline]
pub unsafe fn read_integer(address: *const u8, width: RawIntegerWidth) -> i64 {
    unsafe {
        match width {
            RawIntegerWidth::Byte => i64::from(address.cast::<u8>().read_unaligned()),
            RawIntegerWidth::Half => i64::from(address.cast::<u16>().read_unaligned()),
            RawIntegerWidth::Word32 => i64::from(address.cast::<u32>().read_unaligned()),
            RawIntegerWidth::Word64 => {
                let word = address.cast::<u64>().read_unaligned();
                i64::from_ne_bytes(word.to_ne_bytes())
            }
        }
    }
}

/// Writes one integer to a validated, possibly unaligned native address.
///
/// # Safety
/// `address` must be writable for the selected width. Its allocation must remain live for the
/// complete write.
#[inline]
pub unsafe fn write_integer(address: *mut u8, width: RawIntegerWidth, value: i64) {
    unsafe {
        match width {
            RawIntegerWidth::Byte => address.cast::<u8>().write_unaligned(value as u8),
            RawIntegerWidth::Half => address.cast::<u16>().write_unaligned(value as u16),
            RawIntegerWidth::Word32 => address.cast::<u32>().write_unaligned(value as u32),
            RawIntegerWidth::Word64 => address
                .cast::<u64>()
                .write_unaligned(u64::from_ne_bytes(value.to_ne_bytes())),
        }
    }
}

/// Reads one IEEE 754 single from a validated, possibly unaligned native address.
///
/// # Safety
/// `address` must be readable for one `f32`, and its allocation must remain live for the read.
pub unsafe fn read_f32(address: *const u8) -> f32 {
    unsafe { address.cast::<f32>().read_unaligned() }
}

/// Reads one IEEE 754 double from a validated, possibly unaligned native address.
///
/// # Safety
/// `address` must be readable for one `f64`, and its allocation must remain live for the read.
pub unsafe fn read_f64(address: *const u8) -> f64 {
    unsafe { address.cast::<f64>().read_unaligned() }
}

/// Writes one IEEE 754 single to a validated, possibly unaligned native address.
///
/// # Safety
/// `address` must be writable for one `f32`, and its allocation must remain live for the write.
pub unsafe fn write_f32(address: *mut u8, value: f32) {
    unsafe { address.cast::<f32>().write_unaligned(value) }
}

/// Writes one IEEE 754 double to a validated, possibly unaligned native address.
///
/// # Safety
/// `address` must be writable for one `f64`, and its allocation must remain live for the write.
pub unsafe fn write_f64(address: *mut u8, value: f64) {
    unsafe { address.cast::<f64>().write_unaligned(value) }
}

/// Reads one volatile signed word from a validated process-lifetime native slot.
///
/// # Safety
/// `address` must point to a live, aligned `i64` slot that remains readable for the operation.
pub unsafe fn read_volatile_i64(address: *const i64) -> i64 {
    unsafe { address.read_volatile() }
}

/// Writes one volatile signed word to a validated process-lifetime native slot.
///
/// # Safety
/// `address` must point to a live, aligned `i64` slot that remains writable for the operation.
pub unsafe fn write_volatile_i64(address: *mut i64, value: i64) {
    unsafe { address.write_volatile(value) }
}

/// Loads a nonzero borrowed atomic word or initializes its zero sentinel exactly once.
///
/// The proposal is evaluated only when the slot is currently zero. A concurrent initializer
/// wins through compare-and-exchange and its published value is returned instead.
///
/// # Safety
/// `address` must be null or point to live, aligned, module-lifetime `u64` storage that every
/// participant accesses atomically for the complete operation.
pub unsafe fn load_or_initialize_atomic_u64(
    address: *mut u64,
    proposal: impl FnOnce() -> Option<u64>,
) -> Option<u64> {
    if address.is_null() || (address as usize) % core::mem::align_of::<AtomicU64>() != 0 {
        return None;
    }
    let slot = unsafe { &*address.cast::<AtomicU64>() };
    let current = slot.load(Ordering::Acquire);
    if current != 0 {
        return Some(current);
    }
    let proposed = proposal().filter(|value| *value != 0)?;
    Some(match slot.compare_exchange(0, proposed, Ordering::AcqRel, Ordering::Acquire) {
        Ok(_) => proposed,
        Err(existing) => existing,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Native ranges distinguish an empty vector from invalid nonempty storage.
    #[test]
    fn borrowed_native_slice_checks_geometry() {
        let rows = [[1_i64, 2, 3], [4, 5, 6]];
        let pointer = rows.as_ptr();
        assert_eq!(unsafe { borrow_slice(pointer, rows.len()) }, Some(rows.as_slice()));
        assert_eq!(unsafe { borrow_slice::<i64>(core::ptr::null(), 0) }, Some(&[][..]));
        assert!(unsafe { borrow_slice::<i64>(core::ptr::null(), 1) }.is_none());
        assert!(unsafe { borrow_slice(pointer, usize::MAX) }.is_none());
        let misaligned = pointer.cast::<u8>().wrapping_add(1).cast::<i64>();
        assert!(unsafe { borrow_slice(misaligned, 1) }.is_none());
    }

    /// Integer access preserves width, native byte order and signed 64-bit payloads.
    #[test]
    fn unaligned_integer_access_round_trips_every_width() {
        let mut bytes = [0_u8; 16];
        let address = unsafe { bytes.as_mut_ptr().add(1) };
        for (width, value) in [
            (RawIntegerWidth::Byte, 0xab),
            (RawIntegerWidth::Half, 0xabcd),
            (RawIntegerWidth::Word32, 0x7abc_def0),
            (RawIntegerWidth::Word64, -0x1234_5678_7654_321),
        ] {
            unsafe { write_integer(address, width, value) };
            assert_eq!(unsafe { read_integer(address, width) }, value);
        }
    }

    /// Floating-point access keeps the exact IEEE 754 payload at an unaligned address.
    #[test]
    fn unaligned_float_access_preserves_payload_bits() {
        let mut bytes = [0_u8; 16];
        let address = unsafe { bytes.as_mut_ptr().add(1) };
        let single = f32::from_bits(0x7fc0_1234);
        unsafe { write_f32(address, single) };
        assert_eq!(unsafe { read_f32(address) }.to_bits(), single.to_bits());
        let double = f64::from_bits(0x7ff8_1234_5678_9abc);
        unsafe { write_f64(address, double) };
        assert_eq!(unsafe { read_f64(address) }.to_bits(), double.to_bits());
    }

    /// Volatile access round-trips the process-global scalar used by optional providers.
    #[test]
    fn volatile_i64_access_round_trips_one_slot() {
        let mut slot = 0_i64;
        unsafe { write_volatile_i64(&mut slot, -37) };
        assert_eq!(unsafe { read_volatile_i64(&slot) }, -37);
    }

    /// Nested scoped publications restore each preceding borrowed pointer in order.
    #[test]
    fn atomic_borrowed_pointer_restores_nested_publications() {
        let slot = AtomicBorrowedPointer::new();
        let mut first = 1_u8;
        let mut second = 2_u8;
        {
            let _first = unsafe { slot.publish_scoped(&mut first) };
            assert_eq!(slot.load(), &raw mut first);
            {
                let _second = unsafe { slot.publish_scoped(&mut second) };
                assert_eq!(slot.load(), &raw mut second);
            }
            assert_eq!(slot.load(), &raw mut first);
        }
        assert!(slot.load().is_null());
    }

    /// Atomic module storage rejects invalid addresses and publishes only the first proposal.
    #[test]
    fn borrowed_atomic_u64_initializes_a_zero_slot_once() {
        let mut slot = 0_u64;
        assert_eq!(unsafe { load_or_initialize_atomic_u64(&mut slot, || Some(41)) }, Some(41));
        assert_eq!(unsafe { load_or_initialize_atomic_u64(&mut slot, || panic!("already set")) }, Some(41));
        assert_eq!(slot, 41);
        assert_eq!(unsafe {
            load_or_initialize_atomic_u64(core::ptr::null_mut(), || panic!("invalid slot"))
        }, None);

        let mut bytes = [0_u8; 16];
        let misaligned = unsafe { bytes.as_mut_ptr().add(1).cast::<u64>() };
        assert_eq!(unsafe {
            load_or_initialize_atomic_u64(misaligned, || panic!("misaligned slot"))
        }, None);
    }
}
