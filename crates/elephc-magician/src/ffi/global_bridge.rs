//! Purpose:
//! Keeps compiled `global` accesses and the running `eval()`'s global scope on the same values.
//!
//! Called from:
//! - Compiled functions that eval'd code calls back into, around each `global` read and write.
//! - `ffi::execute`, which records the context whose global scope is live.
//!
//! Key details:
//! - A program-global symbol holds one owned boxed Mixed cell, as an owned scope entry does.
//! - Both calls do nothing when no `eval()` is running on this thread.

use std::cell::RefCell;

use crate::context::ElephcEvalContext;
#[cfg(not(test))]
use super::util::{abi_name_to_string, release_scope_cell};
#[cfg(not(test))]
use crate::abi::ElephcEvalScope;
#[cfg(not(test))]
use crate::interpreter::RuntimeValueOps;
#[cfg(not(test))]
use crate::runtime_hooks::ElephcRuntimeOps;
#[cfg(not(test))]
use crate::scope::ScopeCellOwnership;
#[cfg(not(test))]
use crate::value::{RuntimeCell, RuntimeCellHandle};

thread_local! {
    static ACTIVE: RefCell<Vec<*const ElephcEvalContext>> = const { RefCell::new(Vec::new()) };
}

/// Marks one context as running eval'd code until the guard drops.
pub(crate) struct ActiveEval;

impl ActiveEval {
    /// Records `context` as the innermost running eval.
    pub(crate) fn enter(context: *const ElephcEvalContext) -> Self {
        ACTIVE.with(|active| active.borrow_mut().push(context));
        Self
    }
}

impl Drop for ActiveEval {
    /// Restores the caller's eval, if any.
    fn drop(&mut self) {
        ACTIVE.with(|active| active.borrow_mut().pop());
    }
}

/// Returns the running eval's global scope, its name and the context, when there is one.
#[cfg(not(test))]
unsafe fn live_global<'a>(
    name_ptr: *const u8,
    name_len: u64,
) -> Option<(*const ElephcEvalContext, &'a mut ElephcEvalScope, String)> {
    let context = ACTIVE.with(|active| active.borrow().last().copied())?;
    let scope = context.as_ref()?.global_scope_ptr()?.as_mut()?;
    let name = abi_name_to_string(name_ptr, name_len).ok()?;
    Some((context, scope, name))
}

/// Copies a value the running eval wrote to the global `name` into its native symbol.
///
/// # Safety
/// `name_ptr` must be readable for `name_len` bytes, and `symbol` must be the global's boxed slot.
#[cfg(not(test))]
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_global_refresh(
    name_ptr: *const u8,
    name_len: u64,
    symbol: *mut *mut RuntimeCell,
) {
    let _ = std::panic::catch_unwind(|| unsafe {
        let Some((context, scope, name)) = live_global(name_ptr, name_len) else { return };
        let Some(entry) = scope.entry(&name).filter(|entry| entry.flags().dirty) else { return };
        let mut values = ElephcRuntimeOps::with_context(context);
        let current = *symbol;
        let written = if entry.flags().is_visible() {
            if entry.cell().as_ptr() == current {
                scope.mark_name_clean(&name);
                return;
            }
            let Ok(cell) = values.retain(entry.cell()) else { return };
            cell.as_ptr()
        } else {
            std::ptr::null_mut()
        };
        *symbol = written;
        scope.mark_name_clean(&name);
        if !current.is_null() {
            let _ = release_scope_cell(RuntimeCellHandle::from_raw(current));
        }
    });
}

/// Shows a native write of the global `name` to the running eval.
///
/// # Safety
/// `name_ptr` must be readable for `name_len` bytes, and `symbol` must be the global's boxed slot.
#[cfg(not(test))]
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_global_publish(
    name_ptr: *const u8,
    name_len: u64,
    symbol: *mut *mut RuntimeCell,
) {
    let _ = std::panic::catch_unwind(|| unsafe {
        let Some((context, scope, name)) = live_global(name_ptr, name_len) else { return };
        if (*symbol).is_null() {
            return;
        }
        let mut values = ElephcRuntimeOps::with_context(context);
        let Ok(cell) = values.retain(RuntimeCellHandle::from_raw(*symbol)) else { return };
        let replaced = scope.set_from_aot(name.clone(), cell, ScopeCellOwnership::Owned);
        scope.mark_name_clean(&name);
        if let Some(replaced) = replaced {
            let _ = release_scope_cell(replaced);
        }
    });
}
