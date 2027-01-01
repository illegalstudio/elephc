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
    abi_name_to_string, release_owned_scope_cells, release_scope_cell, scope_entry_abi_flags,
};
use crate::abi::{ElephcEvalContext, ElephcEvalScope, SCOPE_FLAG_NATIVE_DETACHED, SCOPE_FLAG_NATIVE_SNAPSHOT, SCOPE_FLAG_OWNED};
use crate::context::EvalPropertyBinding;
use crate::errors::EvalStatus;
use crate::scope::{EvalNativeOwner, ScopeCellOwnership};
use crate::value::{RuntimeCell, RuntimeCellHandle};

/// Registers the boxed native slot that still holds the value just flushed under a name.
///
/// # Safety
/// The scope must be live, the name range readable UTF-8, and `slot` a writable boxed-cell slot
/// that outlives the next `__elephc_eval_scope_native_owners_clear_v1` call.
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_scope_native_owner_v1(
    scope: *mut ElephcEvalScope, name_ptr: *const u8, name_len: u64, slot: *mut *mut RuntimeCell,
    shared: u64,
) -> i32 {
    std::panic::catch_unwind(|| unsafe {
        let Some(scope) = scope.as_mut() else { return EvalStatus::RuntimeFatal.code(); };
        let Ok(name) = abi_name_to_string(name_ptr, name_len) else { return EvalStatus::RuntimeFatal.code(); };
        scope.set_native_owner(name, EvalNativeOwner {
            slot: slot as usize, shared: shared != 0, replace: replace_native_owner,
        });
        EvalStatus::Ok.code()
    }).unwrap_or_else(|_| EvalStatus::RuntimeFatal.code())
}

/// Publishes the references the fragment bound between flushed variables, before generated code
/// reloads them.
///
/// # Safety
/// `context` and `scope` must be live eval handles.
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_scope_native_publish_v1(
    context: *mut ElephcEvalContext, scope: *mut ElephcEvalScope,
) -> i32 {
    std::panic::catch_unwind(|| unsafe {
        let Some(context) = context.as_mut() else { return EvalStatus::RuntimeFatal.code(); };
        #[cfg(not(test))]
        {
            let mut values = crate::runtime_hooks::ElephcRuntimeOps::with_context(context);
            if let Err(status) = crate::interpreter::publish_native_references(scope, context, &mut values) {
                return status.code();
            }
        }
        #[cfg(test)]
        let _ = (context, scope);
        EvalStatus::Ok.code()
    }).unwrap_or_else(|_| EvalStatus::RuntimeFatal.code())
}

/// Forgets the registered native slots once the interpreter returns to generated code.
///
/// # Safety
/// `scope` must be null or a live eval scope handle.
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_scope_native_owners_clear_v1(scope: *mut ElephcEvalScope) {
    if let Some(scope) = unsafe { scope.as_mut() } {
        scope.clear_native_owners();
    }
}

/// Declares which native reference cell the name just flushed reads, so that names sharing one
/// cell behave as PHP references inside the fragment.
///
/// # Safety
/// The scope must be live and the name range readable UTF-8.
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_scope_native_alias_v1(
    scope: *mut ElephcEvalScope, name_ptr: *const u8, name_len: u64, cell: usize,
) -> i32 {
    std::panic::catch_unwind(|| unsafe {
        let Some(scope) = scope.as_mut() else { return EvalStatus::RuntimeFatal.code(); };
        let Ok(name) = abi_name_to_string(name_ptr, name_len) else { return EvalStatus::RuntimeFatal.code(); };
        for replaced in scope.bind_native_alias(name, cell) {
            #[cfg(not(test))]
            let _ = release_scope_cell(replaced);
            #[cfg(test)]
            let _ = replaced;
        }
        EvalStatus::Ok.code()
    }).unwrap_or_else(|_| EvalStatus::RuntimeFatal.code())
}

/// Forgets the alias entries of native references after generated code reloaded them.
///
/// # Safety
/// `scope` must be null or a live eval scope handle.
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_scope_native_aliases_release_v1(scope: *mut ElephcEvalScope) {
    if let Some(scope) = unsafe { scope.as_mut() } {
        scope.release_native_aliases();
    }
}

/// Binds a reference variable to the `global` it aliases for the duration of one fragment.
///
/// # Safety
/// The scope must be live and both name ranges readable UTF-8.
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_scope_native_global_link_v1(
    scope: *mut ElephcEvalScope, name_ptr: *const u8, name_len: u64,
    global_ptr: *const u8, global_len: u64,
) -> i32 {
    std::panic::catch_unwind(|| unsafe {
        let Some(scope) = scope.as_mut() else { return EvalStatus::RuntimeFatal.code(); };
        let Ok(name) = abi_name_to_string(name_ptr, name_len) else { return EvalStatus::RuntimeFatal.code(); };
        let Ok(global) = abi_name_to_string(global_ptr, global_len) else { return EvalStatus::RuntimeFatal.code(); };
        if let Some(previous) = scope.link_native_global(name, global) {
            #[cfg(not(test))]
            let _ = release_scope_cell(previous);
            #[cfg(test)]
            let _ = previous;
        }
        EvalStatus::Ok.code()
    }).unwrap_or_else(|_| EvalStatus::RuntimeFatal.code())
}

/// Ends the global links once the fragment returned, so the reload sees each linked value.
///
/// # Safety
/// `scope` and `global_scope` must be null or live eval scope handles; they may be the same.
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_scope_native_global_unlink_v1(
    scope: *mut ElephcEvalScope, global_scope: *mut ElephcEvalScope,
) {
    let Some(links) = (unsafe { scope.as_ref() }).map(ElephcEvalScope::native_global_links) else { return; };
    let globals: Vec<_> = links.into_iter().map(|(name, global)| {
        let cell = unsafe { global_scope.as_ref() }.and_then(|scope| scope.visible_cell(&global));
        (name, cell)
    }).collect();
    if let Some(scope) = unsafe { scope.as_mut() } {
        scope.unlink_native_globals(&globals);
    }
}

/// Moves a native slot from its flushed value to `replacement`, or to null.
///
/// The displaced scope entry still owns the old value here, so this never runs a destructor:
/// the release of that entry does, at the point PHP runs it.
fn replace_native_owner(slot: usize, replacement: Option<RuntimeCellHandle>) {
    #[cfg(not(test))]
    {
        use crate::interpreter::RuntimeValueOps;
        let slot = slot as *mut *mut RuntimeCell;
        // SAFETY: generated code registered a live boxed slot for the duration of this eval.
        let previous = unsafe { *slot };
        if previous.is_null() {
            return;
        }
        let mut values = crate::runtime_hooks::ElephcRuntimeOps::with_context(std::ptr::null());
        let next = match replacement {
            Some(cell) => values.retain(cell),
            None => values.null(),
        };
        let Ok(next) = next else { return; };
        unsafe { *slot = next.as_ptr() };
        let _ = release_scope_cell(RuntimeCellHandle::from_raw(previous));
    }
    #[cfg(test)]
    let _ = (slot, replacement);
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

/// Records that the reference local `name` aliases a typed compiled property, so interpreted
/// writes to it convert and reject values like PHP. `suffix` is the runtime's diagnostic text,
/// ` to reference held by property C::$p of type T`; an empty one leaves the local unconstrained.
///
/// # Safety
/// The context and scope must be live and both byte ranges readable UTF-8.
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_scope_native_property_reference_v1(
    context: *mut ElephcEvalContext, scope: *mut ElephcEvalScope, name_ptr: *const u8,
    suffix_ptr: *const u8, suffix_len: u64, name_len: u64,
) -> i32 {
    std::panic::catch_unwind(|| unsafe {
        let (Some(context), Some(scope)) = (context.as_ref(), scope.as_mut()) else {
            return EvalStatus::RuntimeFatal.code();
        };
        if suffix_len == 0 {
            return EvalStatus::Ok.code();
        }
        let (Ok(name), Ok(suffix)) =
            (abi_name_to_string(name_ptr, name_len), abi_name_to_string(suffix_ptr, suffix_len))
        else {
            return EvalStatus::RuntimeFatal.code();
        };
        let declaration = suffix
            .split_once(" property ")
            .and_then(|(_, declaration)| declaration.split_once(" of type "))
            .and_then(|(property, _)| property.split_once("::$").map(|parts| (property, parts)));
        if let Some((property, (class, field))) = declaration {
            if let Some(ty) = context.native_property_type(class, field) {
                let binding = EvalPropertyBinding { cell: 0, property: property.to_string(), ty, order: 0 };
                scope.set_native_property_contract(name, binding);
            }
        }
        EvalStatus::Ok.code()
    }).unwrap_or_else(|_| EvalStatus::RuntimeFatal.code())
}

/// Records the runtime cell behind the contract `__elephc_eval_scope_native_property_reference_v1`
/// installed for `name`, so eval drops the contract once no property holds that cell.
///
/// # Safety
/// The scope must be live and the name range readable UTF-8. `cell` is only kept as an address.
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_scope_native_property_cell_v1(
    scope: *mut ElephcEvalScope, name_ptr: *const u8, name_len: u64, cell: usize,
) -> i32 {
    std::panic::catch_unwind(|| unsafe {
        let Some(scope) = scope.as_mut() else { return EvalStatus::RuntimeFatal.code(); };
        let Ok(name) = abi_name_to_string(name_ptr, name_len) else { return EvalStatus::RuntimeFatal.code(); };
        scope.set_native_property_cell(&name, cell);
        EvalStatus::Ok.code()
    }).unwrap_or_else(|_| EvalStatus::RuntimeFatal.code())
}

/// Allocates a materialized activation scope handle for generated code.
#[no_mangle]
pub extern "C" fn __elephc_eval_scope_new() -> *mut ElephcEvalScope {
    Box::into_raw(Box::new(ElephcEvalScope::new()))
}

/// Frees an activation scope completely and transfers any accumulated Throwable to native code.
///
/// # Safety
/// `scope` must be null or a pointer returned by `__elephc_eval_scope_new`
/// that has not already been freed.
#[export_name = "__elephc_eval_scope_free_v2"]
pub unsafe extern "C" fn __elephc_eval_scope_free(scope: *mut ElephcEvalScope) -> *mut RuntimeCell {
    if !scope.is_null() {
        let mut scope = Box::from_raw(scope);
        let thrown = release_owned_scope_cells(&mut scope);
        drop(scope);
        return thrown.map_or(std::ptr::null_mut(), RuntimeCellHandle::as_ptr);
    }
    std::ptr::null_mut()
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
    if throwable.is_null() { return EvalStatus::RuntimeFatal.code(); }
    *throwable = std::ptr::null_mut();
    let Some(scope) = scope.as_mut() else {
        return EvalStatus::RuntimeFatal.code();
    };
    let Ok(name) = abi_name_to_string(name_ptr, name_len) else {
        return EvalStatus::RuntimeFatal.code();
    };
    let ownership = if flags & SCOPE_FLAG_OWNED != 0 {
        ScopeCellOwnership::Owned
    } else {
        ScopeCellOwnership::Borrowed
    };
    let replaced = scope.set_from_aot(name.clone(), RuntimeCellHandle::from_raw(cell), ownership);
    if flags & SCOPE_FLAG_NATIVE_SNAPSHOT != 0 {
        scope.mark_name_clean(&name);
        scope.clear_native_name_detachment(&name);
    }
    if let Some(replaced) = replaced {
        if let Some(thrown) = release_scope_cell(replaced) {
            *throwable = thrown.as_ptr();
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
    let Ok(name) = abi_name_to_string(name_ptr, name_len) else {
        return EvalStatus::RuntimeFatal.code();
    };
    let entry = scope.entry(&name);
    if !out_cell.is_null() {
        *out_cell = entry
            .filter(|entry| entry.flags().is_visible())
            .map(|entry| entry.cell().as_ptr())
            .unwrap_or(std::ptr::null_mut());
    }
    if !out_flags.is_null() {
        *out_flags = entry.map(scope_entry_abi_flags).unwrap_or(0);
        if scope.native_name_detached(&name) { *out_flags |= SCOPE_FLAG_NATIVE_DETACHED; }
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
    if throwable.is_null() { return EvalStatus::RuntimeFatal.code(); }
    *throwable = std::ptr::null_mut();
    let Some(scope) = scope.as_mut() else {
        return EvalStatus::RuntimeFatal.code();
    };
    let Ok(name) = abi_name_to_string(name_ptr, name_len) else {
        return EvalStatus::RuntimeFatal.code();
    };
    if let Some(replaced) = scope.unset(name) {
        if let Some(thrown) = release_scope_cell(replaced) {
            *throwable = thrown.as_ptr();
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
