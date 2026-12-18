//! Purpose:
//! Exports materialized eval activation-scope handle operations.
//! Scope entries carry runtime cell pointers plus dirty, ownership, unset, and
//! by-reference metadata used by generated code around eval barriers.
//!
//! Called from:
//! - Generated EIR backend assembly through `__elephc_eval_scope_*` symbols.
//!
//! Key details:
//! - Owned runtime cells are released when a scope is freed or overwritten.
//! - Global aliases store source-target names rather than copying values.

use super::util::{
    abi_name_to_string, borrow_abi_name, release_owned_scope_cells, release_scope_cell,
    scope_entry_abi_flags,
};
use crate::abi::{ElephcEvalScope, SCOPE_FLAG_NATIVE_DETACHED, SCOPE_FLAG_NATIVE_SNAPSHOT, SCOPE_FLAG_OWNED};
use crate::errors::EvalStatus;
use crate::scope::ScopeCellOwnership;
use crate::value::{RuntimeCell, RuntimeCellHandle};
use elephc_memoir::EvalScopeFlags;
use elephc_memoir::runtime_owner_out::RuntimeOwnerOut;
use elephc_memoir::runtime_opaque_owner;

/// Releases native scope copies and chains destructor exceptions after compiled writeback.
/// # Safety
/// The scope must be live. Pending points to an exclusive slot holding an optional owned Throwable.
#[cfg(not(test))]
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_scope_release_native_snapshots_v1(
    scope: *mut ElephcEvalScope,
    pending: *mut *mut RuntimeCell,
) {
    let (Some(scope), Some(slot)) = (unsafe { scope.as_mut() }, unsafe { pending.as_mut() }) else {
        return;
    };
    let owners = scope.take_reloaded_native_snapshots();
    if owners.is_empty() {
        return;
    }
    let earlier = (!slot.is_null()).then(|| RuntimeCellHandle::from_raw(*slot));
    let output = unsafe { RuntimeOwnerOut::prepare(slot) }.expect("pending slot is live");
    output.publish_optional(crate::runtime_hooks::release::release_native_owner_batch(owners, earlier));
}

/// Installs or clears the type of a native reference snapshot before interpreted assignments.
///
/// # Safety
/// The scope must be live and the supplied name and optional type must be readable UTF-8 ranges.
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_scope_native_type_v1(
    scope: *mut ElephcEvalScope, name_ptr: *const u8, name_len: u64,
    type_ptr: *const u8, type_len: u64,
) -> i32 {
    std::panic::catch_unwind(|| unsafe {
        let Some(scope) = scope.as_mut() else { return EvalStatus::RuntimeFatal.code(); };
        let Ok(name) = abi_name_to_string(name_ptr, name_len) else { return EvalStatus::RuntimeFatal.code(); };
        let ty = if type_len == 0 { None } else {
            let Some(ty) = super::native_methods::native_callable_type_from_abi(
                type_ptr, type_len, super::native_methods::NativeCallableTypePosition::Parameter,
            ) else { return EvalStatus::RuntimeFatal.code(); };
            Some(ty)
        };
        scope.set_native_storage_type(name, ty);
        EvalStatus::Ok.code()
    }).unwrap_or_else(|_| EvalStatus::RuntimeFatal.code())
}

/// Allocates a materialized activation scope handle for generated code.
#[no_mangle]
pub extern "C" fn __elephc_eval_scope_new() -> *mut ElephcEvalScope {
    runtime_opaque_owner::publish_new(ElephcEvalScope::new())
}

/// Frees an activation scope completely and transfers any accumulated Throwable to native code.
///
/// # Safety
/// `scope` must be null or a pointer returned by `__elephc_eval_scope_new`
/// that has not already been freed.
#[export_name = "__elephc_eval_scope_free_v2"]
pub unsafe extern "C" fn __elephc_eval_scope_free(scope: *mut ElephcEvalScope) -> *mut RuntimeCell {
    let Some(mut scope) = (unsafe { runtime_opaque_owner::reclaim(scope) }) else {
        return std::ptr::null_mut();
    };
    let thrown = release_owned_scope_cells(&mut scope);
    drop(scope);
    thrown.map_or(std::ptr::null_mut(), RuntimeCellHandle::as_ptr)
}

/// Stores a named runtime cell in a materialized eval scope.
///
/// # Safety
/// `scope` must be a valid eval scope handle. `name_ptr` must be readable for
/// `name_len` bytes when `name_len > 0`; names must be UTF-8 variable names.
/// `throwable` must point to writable pointer storage for an owned escaping exception.
#[export_name = "__elephc_eval_scope_set_v2"]
pub unsafe extern "C" fn __elephc_eval_scope_set(
    scope: *mut ElephcEvalScope,
    name_ptr: *const u8,
    name_len: u64,
    cell: *mut RuntimeCell,
    flags: u32,
    throwable: *mut *mut RuntimeCell,
) -> i32 {
    let Some(throwable) = (unsafe { RuntimeOwnerOut::prepare(throwable) }) else {
        return EvalStatus::RuntimeFatal.code();
    };
    let Some(scope) = scope.as_mut() else {
        return EvalStatus::RuntimeFatal.code();
    };
    let Ok(name) = (unsafe { borrow_abi_name(name_ptr, name_len) }) else {
        return EvalStatus::RuntimeFatal.code();
    };
    let replaced = if flags & EvalScopeFlags::NATIVE_RETIRED.abi_u32() != 0 {
        scope.take_native_snapshot(name)
    } else {
        let ownership = if flags & SCOPE_FLAG_OWNED != 0 {
            ScopeCellOwnership::Owned
        } else {
            ScopeCellOwnership::Borrowed
        };
        let replaced = scope.set_from_aot(name, RuntimeCellHandle::from_raw(cell), ownership);
        if flags & SCOPE_FLAG_NATIVE_SNAPSHOT != 0 {
            scope.mark_name_clean(name);
            scope.clear_native_name_detachment(name);
        }
        replaced
    };
    if let Some(replaced) = replaced {
        if let Some(thrown) = release_scope_cell(replaced) {
            throwable.publish(thrown);
            return EvalStatus::UncaughtThrowable.code();
        }
    }
    EvalStatus::Ok.code()
}

/// Looks up a named runtime cell in a materialized eval scope.
///
/// # Safety
/// `scope` must be a valid eval scope handle. `name_ptr` must be readable for
/// `name_len` bytes when `name_len > 0`. Output pointers may be null.
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_scope_get(
    scope: *const ElephcEvalScope,
    name_ptr: *const u8,
    name_len: u64,
    out_cell: *mut *mut RuntimeCell,
    out_flags: *mut u32,
) -> i32 {
    let Some(scope) = scope.as_ref() else {
        return EvalStatus::RuntimeFatal.code();
    };
    let Ok(name) = (unsafe { borrow_abi_name(name_ptr, name_len) }) else {
        return EvalStatus::RuntimeFatal.code();
    };
    let entry = scope.entry(name);
    let detached = !out_flags.is_null() && scope.native_name_detached(name);
    if !out_cell.is_null() {
        *out_cell = entry
            .filter(|entry| entry.flags().is_visible())
            .map(|entry| entry.cell().as_ptr())
            .unwrap_or(std::ptr::null_mut());
    }
    if !out_flags.is_null() {
        *out_flags = entry.map(scope_entry_abi_flags).unwrap_or(0);
        if detached { *out_flags |= SCOPE_FLAG_NATIVE_DETACHED; }
    }
    EvalStatus::Ok.code()
}

/// Marks a named runtime cell as unset in a materialized eval scope.
///
/// # Safety
/// `scope` must be a valid eval scope handle. `name_ptr` must be readable for
/// `name_len` bytes when `name_len > 0`; names must be UTF-8 variable names.
/// `throwable` must point to writable pointer storage for an owned escaping exception.
#[export_name = "__elephc_eval_scope_unset_v2"]
pub unsafe extern "C" fn __elephc_eval_scope_unset(
    scope: *mut ElephcEvalScope,
    name_ptr: *const u8,
    name_len: u64,
    throwable: *mut *mut RuntimeCell,
) -> i32 {
    let Some(throwable) = (unsafe { RuntimeOwnerOut::prepare(throwable) }) else {
        return EvalStatus::RuntimeFatal.code();
    };
    let Some(scope) = scope.as_mut() else {
        return EvalStatus::RuntimeFatal.code();
    };
    let Ok(name) = abi_name_to_string(name_ptr, name_len) else {
        return EvalStatus::RuntimeFatal.code();
    };
    if let Some(replaced) = scope.unset(name) {
        if let Some(thrown) = release_scope_cell(replaced) {
            throwable.publish(thrown);
            return EvalStatus::UncaughtThrowable.code();
        }
    }
    EvalStatus::Ok.code()
}

/// Marks a local eval-scope variable as an alias of a program-global variable.
///
/// # Safety
/// `scope` must be a valid eval scope handle. Name pointers must be readable
/// for their matching lengths when the length is greater than zero.
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_scope_mark_global_alias(
    scope: *mut ElephcEvalScope,
    name_ptr: *const u8,
    name_len: u64,
    global_name_ptr: *const u8,
    global_name_len: u64,
) -> i32 {
    let Some(scope) = scope.as_mut() else {
        return EvalStatus::RuntimeFatal.code();
    };
    let Ok(name) = abi_name_to_string(name_ptr, name_len) else {
        return EvalStatus::RuntimeFatal.code();
    };
    let Ok(global_name) = abi_name_to_string(global_name_ptr, global_name_len) else {
        return EvalStatus::RuntimeFatal.code();
    };
    scope.mark_global_alias_to(name, global_name);
    EvalStatus::Ok.code()
}

/// Clears dirty flags for every entry in a materialized eval scope.
///
/// # Safety
/// `scope` must be a valid eval scope handle allocated by the eval bridge.
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_scope_clear_dirty(scope: *mut ElephcEvalScope) -> i32 {
    let Some(scope) = scope.as_mut() else {
        return EvalStatus::RuntimeFatal.code();
    };
    scope.mark_all_clean();
    EvalStatus::Ok.code()
}
