//! Purpose:
//! Accounts CData storage against the program's `memory_limit` for as long as it lives.
//!
//! Called from:
//! - `crate::context::alloc_aligned`, which records a charge per allocation.
//! - Every site that frees CData storage, through [`free_storage`].
//!
//! Key details:
//! - php-src allocates `FFI::new()` storage with the Zend allocator, so it counts against
//!   `memory_limit`; this bridge uses `calloc`/`posix_memalign` and charges the same bytes
//!   through `elephc-memory-contract` instead of a fixed cap.
//! - The charge for an address is dropped (released) when that address is freed through
//!   [`free_storage`]. A block freed by C code directly keeps its charge until the address is
//!   reused or freed here, which only ever over-counts.
//! - The registry is a process-wide map keyed by address, never a return buffer.

use elephc_memory_contract::Charge;
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::sync::Mutex;

/// Charges held by live CData allocations, by storage address.
static CHARGES: Mutex<BTreeMap<usize, Charge>> = Mutex::new(BTreeMap::new());

/// Remembers the charge that accounts for the allocation at `address`.
///
/// A stale entry for a reused address is replaced; dropping it releases its bytes.
pub(crate) fn record(address: usize, charge: Charge) {
    let stale = CHARGES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(address, charge);
    drop(stale);
}

/// Releases the charge held for `address`, if any, and returns how many bytes it held.
pub(crate) fn forget(address: usize) -> usize {
    let charge = CHARGES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&address);
    charge.map_or(0, |charge| charge.bytes())
}

/// Frees `pointer` with `libc::free` and releases the charge recorded for it.
///
/// Pointers the bridge did not allocate (C-owned memory) have no record and are simply freed.
///
/// # Safety
/// `pointer` must be null or a live allocation from `malloc`, `calloc` or `posix_memalign`.
pub(crate) unsafe fn free_storage(pointer: *mut c_void) {
    if !pointer.is_null() {
        forget(pointer as usize);
    }
    libc::free(pointer);
}
