//! Purpose:
//! Shared helpers for the eval C ABI layer.
//! Converts ABI byte slices, scope flags, and owned runtime cells between C
//! handles and the Rust bridge data structures.
//!
//! Called from:
//! - `crate::ffi::*` exported ABI modules.
//!
//! Key details:
//! - Pointer validation happens before any slice construction.
//! - Runtime cell release is delegated to generated wrappers outside tests.

use crate::abi::{
    ElephcEvalResult, ElephcEvalScope, SCOPE_FLAG_BY_REF, SCOPE_FLAG_DIRTY, SCOPE_FLAG_OWNED,
    SCOPE_FLAG_PRESENT, SCOPE_FLAG_UNSET,
};
use crate::errors::EvalStatus;
use crate::interpreter::EvalOutcome;
use elephc_memoir::owner_layout::EvalResultOwner;
use crate::scope::{ScopeCellOwnership, ScopeEntry};
use crate::value::RuntimeCellHandle;

/// Converts an ABI name byte slice into an owned Rust string.
pub(crate) fn abi_name_to_string(name_ptr: *const u8, name_len: u64) -> Result<String, EvalStatus> {
    unsafe { borrow_abi_name(name_ptr, name_len) }.map(str::to_owned)
}

/// Validates a native name for a lookup that needs only a borrowed UTF-8 view.
/// # Safety
/// The byte span must be readable and unmodified for the lifetime of the returned view.
pub(crate) unsafe fn borrow_abi_name<'a>(
    name_ptr: *const u8, name_len: u64,
) -> Result<&'a str, EvalStatus> {
    let bytes = unsafe { elephc_memoir::runtime_bytes::borrow(name_ptr, name_len) }
        .ok_or(EvalStatus::RuntimeFatal)?;
    std::str::from_utf8(bytes).map_err(|_| EvalStatus::RuntimeFatal)
}

/// Converts internal scope-entry flags into stable ABI bit flags.
pub(crate) fn scope_entry_abi_flags(entry: ScopeEntry) -> u32 {
    let flags = entry.flags();
    let mut abi_flags = 0;
    if flags.present {
        abi_flags |= SCOPE_FLAG_PRESENT;
    }
    if flags.unset {
        abi_flags |= SCOPE_FLAG_UNSET;
    }
    if flags.dirty {
        abi_flags |= SCOPE_FLAG_DIRTY;
    }
    if flags.by_ref {
        abi_flags |= SCOPE_FLAG_BY_REF;
    }
    if flags.ownership == ScopeCellOwnership::Owned {
        abi_flags |= SCOPE_FLAG_OWNED;
    }
    abi_flags
}

/// Releases every scope-owned cell and returns an accumulated owned destructor exception.
pub(crate) fn release_owned_scope_cells(scope: &mut ElephcEvalScope) -> Option<RuntimeCellHandle> {
    let cells = scope.drain_owned_cells();
    #[cfg(not(test))]
    {
        crate::runtime_hooks::release::release_native_owner_batch(cells, None)
    }
    #[cfg(test)]
    {
        let _ = cells;
        None
    }
}

/// Releases one scope-owned cell without propagating a native exception through Rust.
pub(crate) fn release_scope_cell(cell: RuntimeCellHandle) -> Option<RuntimeCellHandle> {
    #[cfg(not(test))]
    {
        crate::runtime_hooks::release::release_native_cells([cell], None)
    }
    #[cfg(test)]
    {
        let _ = cell;
        None
    }
}

/// Clears optional result storage before an ABI call writes a result.
pub(crate) unsafe fn clear_result(out: *mut ElephcEvalResult) {
    unsafe { ElephcEvalResult::clear_output(out); }
}

/// Writes an eval execution outcome into optional ABI result storage.
#[cfg(not(test))]
pub(crate) unsafe fn write_outcome(outcome: EvalOutcome, out: *mut ElephcEvalResult) -> EvalStatus {
    unsafe { publish_outcome(outcome, out, release_scope_cell) }
}

/// Transfers an outcome or drains the discarded owner and subsequent cleanup throws.
unsafe fn publish_outcome(
    outcome: EvalOutcome, out: *mut ElephcEvalResult,
    mut retire: impl FnMut(RuntimeCellHandle) -> Option<RuntimeCellHandle>,
) -> EvalStatus {
    let (owner, kind, status) = match outcome {
        EvalOutcome::Value(owner) => (owner, EvalResultOwner::Value, EvalStatus::Ok),
        EvalOutcome::Throwable(owner) => (owner, EvalResultOwner::Throwable, EvalStatus::UncaughtThrowable),
    };
    if let Err(mut owner) = unsafe { ElephcEvalResult::publish_owned(out, kind, owner) } {
        // With no consumer for the result, also retire any throwable raised by its cleanup.
        while let Some(thrown) = retire(owner) {
            owner = thrown;
        }
    }
    status
}

/// Copies a PHP data payload from the ABI without requiring symbol-name UTF-8 validity.
///
/// # Safety
/// A non-null pointer must be readable for `data_len` bytes; null is accepted only for length zero.
pub(crate) unsafe fn abi_data_bytes(data_ptr: *const u8, data_len: u64) -> Result<Vec<u8>, EvalStatus> {
    unsafe { elephc_memoir::runtime_bytes::copy_borrowed(data_ptr, data_len) }
        .ok_or(EvalStatus::RuntimeFatal)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{mem::MaybeUninit, ptr::null_mut};

    /// Omitted output retires both outcome kinds, including any secondary destructor throw.
    #[test]
    fn discarded_eval_outcome_retires_the_owner_and_cleanup_throw() {
        let mut cells = [0u64; 2];
        let first = RuntimeCellHandle::from_raw(std::ptr::from_mut(&mut cells[0]).cast());
        let cleanup = RuntimeCellHandle::from_raw(std::ptr::from_mut(&mut cells[1]).cast());
        for (outcome, expected) in [
            (EvalOutcome::Value(first), EvalStatus::Ok),
            (EvalOutcome::Throwable(first), EvalStatus::UncaughtThrowable),
        ] {
            let mut retired = Vec::new();
            let status = unsafe {
                publish_outcome(outcome, null_mut(), |owner| {
                    retired.push(owner);
                    (owner == first).then_some(cleanup)
                })
            };
            assert_eq!(retired, [first, cleanup]);
            assert_eq!(status, expected);
        }
    }

    /// The caller receives the owner in exactly one slot and no retirement runs.
    #[test]
    fn eval_outcome_transfers_ownership_to_initialized_result_words() {
        let mut cell = 0u64;
        let first = RuntimeCellHandle::from_raw(std::ptr::from_mut(&mut cell).cast());
        let mut storage = MaybeUninit::uninit();
        unsafe { clear_result(storage.as_mut_ptr()); }
        let empty = unsafe { storage.assume_init() };
        assert_eq!(empty.kind, 0);
        assert!(empty.value_cell.is_null() && empty.error.is_null());

        for (outcome, kind) in [(EvalOutcome::Value(first), 0), (EvalOutcome::Throwable(first), 3)] {
            let mut storage = MaybeUninit::uninit();
            unsafe { publish_outcome(outcome, storage.as_mut_ptr(), |_| panic!("unexpected retirement")); }
            let storage = unsafe { storage.assume_init() };
            assert_eq!(storage.kind, kind);
            let slots = if kind == 0 { [first.as_ptr(), null_mut()] } else { [null_mut(), first.as_ptr()] };
            assert_eq!([storage.value_cell, storage.error], slots);
        }
    }
}
