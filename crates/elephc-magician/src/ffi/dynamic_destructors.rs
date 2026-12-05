//! Purpose:
//! Owns the process-local registry that lets native object release call back
//! into eval-declared `__destruct()` methods for dynamic classes, and the sibling
//! callback that lets a generated `clone` reach the same eval class metadata.
//!
//! Called from:
//! - `crate::context::ElephcEvalContext` when dynamic objects are registered or freed.
//! - The generated runtime through the installed destructor and clone hook function pointers.
//!
//! Key details:
//! - The runtime owns object storage and calls this hook while the object is still
//!   intact, either in a pinned collector pass or in the final-release path.
//! - Registry values are stored as integer addresses so the global mutex remains
//!   `Sync`; every use revalidates null pointers and ABI version.

#[cfg(not(test))]
use crate::abi::ABI_VERSION;
use crate::abi::ElephcEvalContext;
#[cfg(not(test))]
use crate::errors::EvalStatus;
#[cfg(not(test))]
use crate::interpreter::eval_dynamic_destructor_for_object_cell;
#[cfg(not(test))]
use crate::interpreter::eval_object_clone_with_properties_for_ffi;
#[cfg(not(test))]
use crate::interpreter::RuntimeValueOps;
#[cfg(not(test))]
use crate::runtime_hooks::{self, ElephcRuntimeOps};
#[cfg(not(test))]
use crate::value::{RuntimeCell, RuntimeCellHandle};
use elephc_memoir::object_owners::WeakIdentityOwners;
use std::sync::{Mutex, OnceLock};

static DYNAMIC_DESTRUCTOR_CONTEXTS: OnceLock<Mutex<WeakIdentityOwners>> = OnceLock::new();

/// Returns the process-local dynamic object to eval context registry.
fn dynamic_destructor_contexts() -> &'static Mutex<WeakIdentityOwners> {
    DYNAMIC_DESTRUCTOR_CONTEXTS.get_or_init(|| Mutex::new(WeakIdentityOwners::default()))
}

/// Reports whether a raw object identity belongs to a live eval-declared class.
/// Native property helpers use this only after ordinary declared-property dispatch misses.
#[cfg(not(test))]
#[no_mangle]
pub extern "C" fn __elephc_eval_dynamic_object_owns_properties(identity: u64) -> u64 {
    let Some(context) = dynamic_object_owner_context(identity) else { return 0; };
    // Closure identities also use this registry for metadata cleanup, but their
    // stdClass payload does not have eval-declared property storage.
    let Some(context) = (unsafe { context.as_ref() }) else { return 0; };
    u64::from(context.abi_version() == ABI_VERSION && context.dynamic_object_class(identity).is_some())
}

/// Installs the eval dynamic object destructor, clone and closure-binding callbacks, and the
/// highlight scan, into the generated runtime.
#[cfg(not(test))]
pub(crate) fn install_dynamic_object_destructor_hook() {
    unsafe {
        runtime_hooks::install_dynamic_object_destructor_hook(
            __elephc_eval_dynamic_object_destruct as *const () as usize,
        );
        runtime_hooks::install_dynamic_object_clone_hook(
            __elephc_eval_dynamic_object_clone as *const () as usize,
        );
        runtime_hooks::install_closure_bind_hook(
            crate::ffi::callables::__elephc_eval_closure_bind_this as *const () as usize,
        );
    }
    runtime_hooks::install_highlight_scan_hook();
}

/// Records which eval context owns one dynamic object's eval class metadata.
pub(crate) fn register_dynamic_object_context(identity: u64, context: *mut ElephcEvalContext) {
    if identity == 0 || context.is_null() {
        return;
    }
    if let Ok(mut contexts) = dynamic_destructor_contexts().lock() {
        contexts.register(identity, context as usize);
    }
}

/// Removes one dynamic object from the process-local destructor registry.
pub(crate) fn unregister_dynamic_object(identity: u64) {
    if identity == 0 {
        return;
    }
    if let Ok(mut contexts) = dynamic_destructor_contexts().lock() {
        contexts.take(identity);
    }
}

/// Removes every dynamic object currently associated with a soon-to-be-freed context.
pub(crate) fn unregister_dynamic_objects_for_context(context: *mut ElephcEvalContext) {
    if context.is_null() {
        return;
    }
    let context = context as usize;
    if let Ok(mut contexts) = dynamic_destructor_contexts().lock() {
        contexts.untrack_context(context);
    }
}

/// Looks up the eval context that owns one dynamic object identity.
#[cfg(not(test))]
pub(crate) fn dynamic_object_owner_context(identity: u64) -> Option<*mut ElephcEvalContext> {
    let contexts = dynamic_destructor_contexts().lock().ok()?;
    let context = contexts.owner(identity)?;
    Some(context as *mut ElephcEvalContext)
}

/// Drops final object metadata after receiver release, preserving it during collector destructors.
#[cfg(not(test))]
pub(crate) fn forget_released_object(identity: u64) {
    // A freed reflector's address can identify the next object, so its registry entry goes
    // first; owners untrack their identities before teardown, so the owner is live.
    unsafe { crate::context::forget_released_reflection_identity(identity) };
    let Some(context) = dynamic_object_owner_context(identity) else { return; };
    // Context teardown unregisters its identities before freeing the context.
    let Some(context) = (unsafe { context.as_mut() }) else { return; };
    if context.abi_version() == ABI_VERSION {
        context.forget_dynamic_object(identity);
    }
}

/// Drops eval metadata when the native runtime frees an object's final owner.
#[cfg(not(test))]
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_dynamic_object_forget(object: *mut RuntimeCell) {
    forget_released_object(object as u64);
}

/// Runs a dynamic bridge callback and keeps its output and saved Throwable rooted through cleanup.
#[cfg(not(test))]
fn with_bridge_ownership(
    object: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut ElephcRuntimeOps,
    invoke: impl FnOnce(RuntimeCellHandle, &mut ElephcEvalContext, &mut ElephcRuntimeOps)
        -> Result<(u64, Option<RuntimeCellHandle>), EvalStatus>,
) -> Result<(u64, Option<RuntimeCellHandle>), EvalStatus> {
    use crate::runtime_hooks::owner_frames::{RuntimeOwnerSlot, with_runtime_owners};
    use elephc_memoir::runtime_owners::{CleanupErrorPolicy, finish_owner_cleanup};

    let receiver = RuntimeOwnerSlot::new(object);
    let previous = RuntimeOwnerSlot::empty();
    previous.replace(context.take_pending_throw());
    let outgoing = RuntimeOwnerSlot::empty();
    with_runtime_owners(&(&receiver, &(&previous, &outgoing)), || {
        let outcome = invoke(receiver.borrowed(), context, values).or_else(|status| {
            if status != EvalStatus::UncaughtThrowable { return Err(status); }
            let thrown = context.take_pending_throw().ok_or(EvalStatus::RuntimeFatal)?;
            let thrown = if thrown.is_borrowed() { values.retain(thrown)? } else { thrown };
            Ok((2, Some(thrown)))
        });
        let outcome = outcome.map(|(status, owner)| {
            outgoing.replace(owner);
            status
        });
        if let Some(thrown) = previous.take_optional() { context.set_pending_throw(thrown); }
        let status = finish_owner_cleanup(
            outcome, [&receiver], CleanupErrorPolicy::First, values,
            |values, receiver| values.release(receiver.take()),
            |values, _| {
                if let Some(owner) = outgoing.take_optional() { let _ = values.release(owner); }
            },
        )?;
        Ok((status, outgoing.take_optional()))
    })
}

/// Runs an eval destructor, returning zero for a miss, one for success, or two with an owned Throwable.
///
/// # Safety
/// `object` must be null or a live elephc runtime object pointer. The runtime
/// calls this only while its object destruction guard bit is set, so boxing the
/// borrowed object for `$this` cannot recursively free the same storage.
/// `throwable_out` must point to a writable cell-pointer slot. Throws are transferred
/// through that output only after Rust has returned; native unwinding must not cross Rust frames.
#[cfg(not(test))]
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_dynamic_object_destruct(
    object: *mut RuntimeCell,
    throwable_out: *mut *mut RuntimeCell,
) -> u64 {
    match std::panic::catch_unwind(|| unsafe { dynamic_object_destruct_inner(object, throwable_out) }) {
        Ok(Ok(status)) => status,
        Ok(Err(_)) | Err(_) => {
            let mut values = ElephcRuntimeOps::with_context(std::ptr::null());
            let _ = values.fatal("Fatal error: eval() destructor failed\n");
            std::process::abort()
        }
    }
}

/// Executes the callback body after the exported ABI shim has installed a panic boundary.
///
/// # Safety
/// Mirrors `__elephc_eval_dynamic_object_destruct`; callers must pass a live raw
/// object pointer whose refcount guard marks destruction active and a writable output slot.
#[cfg(not(test))]
unsafe fn dynamic_object_destruct_inner(
    object: *mut RuntimeCell,
    throwable_out: *mut *mut RuntimeCell,
) -> Result<u64, EvalStatus> {
    let throwable_out = unsafe {
        elephc_memoir::runtime_owner_out::RuntimeOwnerOut::prepare(throwable_out)
    }.ok_or(EvalStatus::RuntimeFatal)?;
    if object.is_null() {
        return Ok(0);
    }
    let identity = object as u64;
    let Some(context) = dynamic_object_owner_context(identity) else {
        return Ok(0);
    };
    let Some(context) = (unsafe { context.as_mut() }) else {
        unregister_dynamic_object(identity);
        return Ok(0);
    };
    if context.abi_version() != ABI_VERSION {
        unregister_dynamic_object(identity);
        return Ok(0);
    }
    if context.dynamic_object_class(identity).is_none() {
        // Closure metadata may own a foreign eval context needed by its receiver's
        // destructor. Its final owner callback drops metadata after child release.
        if context.closure_object_target(identity).is_none() {
            unregister_dynamic_object(identity);
        }
        return Ok(0);
    }

    let mut values = ElephcRuntimeOps::with_context(context as *const ElephcEvalContext);
    let object_cell = ElephcRuntimeOps::object_from_raw(object)?;
    let (status, thrown) = with_bridge_ownership(object_cell, context, &mut values, |object, context, values| {
        eval_dynamic_destructor_for_object_cell(identity, object, context, values)
            .map(|handled| (u64::from(handled), None))
    })?;
    // Final release retires class metadata after the receiver can no longer be resurrected.
    throwable_out.publish_optional(thrown);
    Ok(status)
}

/// Writes a property on an eval-declared object under eval's visibility and `__set` rules.
///
/// The generated stdClass write arm is where a boxed receiver lands when no declared slot
/// matched, and an eval-declared class instance is backed by exactly that layout. Writing
/// straight into its hash bypassed the class's private slots and its `__set` guard, so a
/// `mixed $object` parameter could create `$object->hidden` where php raises
/// `Cannot access private property`. Returns zero when Magician does not own `object` (the
/// generated path continues untouched), one when the write completed, or two with an owned
/// Throwable in `throwable_out`.
///
/// The write runs under the CALLER's lexical class scope, `scope_ptr`/`scope_len` (empty for a
/// free function or the top level), not under whatever eval method happens to be on the class
/// stack: an eval `__set` that hands `$this` to a generated free function must see that function
/// refused, exactly as php refuses it.
///
/// `value_block` is one writable three-word stack block: word 0 receives an owned Throwable on
/// status two (it is cleared first), word 2 holds the boxed value cell the caller keeps owning —
/// the write retains its own reference. Packing them keeps the call inside the six integer
/// argument registers both supported ABIs share.
///
/// # Safety
/// `object` must be null or a live elephc runtime object pointer that stays borrowed for the
/// call. `name_ptr` must be readable for `name_len` bytes and `scope_ptr` for `scope_len` bytes.
/// `value_block` must point at three writable native words as described above; a Throwable is
/// transferred through word 0 only after Rust has returned, so native unwinding never crosses
/// a Rust frame.
#[cfg(not(test))]
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_dynamic_object_property_set(
    object: *mut RuntimeCell,
    name_ptr: *const u8,
    name_len: u64,
    value_block: *mut *mut RuntimeCell,
    scope_ptr: *const u8,
    scope_len: u64,
) -> u64 {
    let written = std::panic::catch_unwind(|| unsafe {
        dynamic_object_property_set_inner(
            object, name_ptr, name_len, value_block, scope_ptr, scope_len,
        )
    });
    match written {
        Ok(Ok(status)) => status,
        Ok(Err(_)) | Err(_) => {
            let mut values = ElephcRuntimeOps::with_context(std::ptr::null());
            let _ = values.fatal("Fatal error: eval() property write failed\n");
            std::process::abort()
        }
    }
}

/// Executes the property write after the exported ABI shim has installed a panic boundary.
///
/// # Safety
/// Mirrors `__elephc_eval_dynamic_object_property_set`.
#[cfg(not(test))]
unsafe fn dynamic_object_property_set_inner(
    object: *mut RuntimeCell,
    name_ptr: *const u8,
    name_len: u64,
    value_block: *mut *mut RuntimeCell,
    scope_ptr: *const u8,
    scope_len: u64,
) -> Result<u64, EvalStatus> {
    use elephc_memoir::owner_layout::EvalPropertyWriteWords;
    let (value, throwable_out) = unsafe { EvalPropertyWriteWords::prepare(value_block) }
        .ok_or(EvalStatus::RuntimeFatal)?;
    if object.is_null() || value.is_null() {
        return Ok(0);
    }
    let identity = object as u64;
    let Some(context) = dynamic_object_owner_context(identity) else {
        return Ok(0);
    };
    let Some(context) = (unsafe { context.as_mut() }) else {
        return Ok(0);
    };
    if context.abi_version() != ABI_VERSION || context.dynamic_object_class(identity).is_none() {
        return Ok(0);
    }
    let name = crate::ffi::util::abi_name_to_string(name_ptr, name_len)?;
    let scope = crate::ffi::util::abi_name_to_string(scope_ptr, scope_len)?;
    let mut values = ElephcRuntimeOps::with_context(context as *const ElephcEvalContext);
    let object_cell = ElephcRuntimeOps::object_from_raw(object)?;
    let (status, thrown) = with_bridge_ownership(object_cell, context, &mut values, |object, context, values| {
        // An empty name selects free-function lexical scope.
        context.push_class_scope(scope);
        let written = crate::interpreter::eval_property_set_for_ffi(object, &name, value, context, values);
        context.pop_class_scope();
        written.map(|()| (1, None))
    })?;
    throwable_out.publish_optional(thrown);
    Ok(status)
}

/// Clones an eval-owned object, returning zero for a miss, one for success, or two with an owned Throwable.
///
/// The generated `clone` lowering calls this before its own shallow-clone adapter. A zero
/// status means Magician does not own the identity, so the AOT path continues untouched and
/// ordinary generated objects, stdClass, and enums never change behavior.
///
/// # Safety
/// `object` must be null or a live elephc runtime object pointer that the caller keeps
/// alive for the whole call; it stays borrowed. `properties` must be null or a borrowed
/// boxed PHP array cell. `scope_ptr` must be readable for `scope_len` bytes when
/// `scope_len > 0` and must hold the caller's lexical class name in UTF-8. `clone_out` and
/// `throwable_out` must point at writable cell-pointer slots; both receive owned boxes.
/// Throws are transferred through `throwable_out` only after Rust has returned, so native
/// unwinding never crosses a Rust frame.
#[cfg(not(test))]
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_dynamic_object_clone(
    object: *mut RuntimeCell,
    properties: *mut RuntimeCell,
    scope_ptr: *const u8,
    scope_len: u64,
    clone_out: *mut *mut RuntimeCell,
    throwable_out: *mut *mut RuntimeCell,
) -> u64 {
    let cloned = std::panic::catch_unwind(|| unsafe {
        dynamic_object_clone_inner(object, properties, scope_ptr, scope_len, clone_out, throwable_out)
    });
    match cloned {
        Ok(Ok(status)) => status,
        Ok(Err(_)) | Err(_) => {
            let mut values = ElephcRuntimeOps::with_context(std::ptr::null());
            let _ = values.fatal("Fatal error: eval() clone failed\n");
            std::process::abort()
        }
    }
}

/// Executes the clone callback body after the exported ABI shim has installed a panic boundary.
///
/// # Safety
/// Mirrors `__elephc_eval_dynamic_object_clone`; callers must pass a live borrowed raw
/// object pointer, a borrowed or null override array box, readable scope bytes, and two
/// writable output slots.
#[cfg(not(test))]
unsafe fn dynamic_object_clone_inner(
    object: *mut RuntimeCell,
    properties: *mut RuntimeCell,
    scope_ptr: *const u8,
    scope_len: u64,
    clone_out: *mut *mut RuntimeCell,
    throwable_out: *mut *mut RuntimeCell,
) -> Result<u64, EvalStatus> {
    let clone_out = unsafe {
        elephc_memoir::runtime_owner_out::RuntimeOwnerOut::prepare(clone_out)
    }.ok_or(EvalStatus::RuntimeFatal)?;
    let throwable_out = unsafe {
        elephc_memoir::runtime_owner_out::RuntimeOwnerOut::prepare(throwable_out)
    }.ok_or(EvalStatus::RuntimeFatal)?;
    if object.is_null() {
        return Ok(0);
    }
    let identity = object as u64;
    let Some(context) = dynamic_object_owner_context(identity) else {
        return Ok(0);
    };
    let Some(context) = (unsafe { context.as_mut() }) else {
        return Ok(0);
    };
    if context.abi_version() != ABI_VERSION {
        return Ok(0);
    }
    // Only an identity with live eval class metadata can be cloned here. Closure payloads and
    // generated objects that merely pass through this registry stay on the AOT clone path.
    if context.dynamic_object_class(identity).is_none() {
        return Ok(0);
    }
    let scope = unsafe { aot_invocation_scope(scope_ptr, scope_len) };

    let mut values = ElephcRuntimeOps::with_context(context as *const ElephcEvalContext);
    // The borrowed raw object needs one boxed owner for the shared clone operation; it is
    // retired below so the caller's own reference is the only one that survives the call.
    let object_cell = ElephcRuntimeOps::object_from_raw(object)?;
    // The override array stays owned by the caller for the whole call.
    let overrides =
        (!properties.is_null()).then(|| RuntimeCellHandle::from_raw(properties).borrowed());
    let (status, output) = with_bridge_ownership(object_cell, context, &mut values, |object, context, values| {
        if let Some(scope) = scope.as_deref() { context.push_class_scope(scope); }
        let cloned = eval_object_clone_with_properties_for_ffi(object, overrides, None, context, values);
        if scope.is_some() { context.pop_class_scope(); }
        cloned.map(|clone| (1, Some(clone)))
    })?;
    let target = if status == 2 { throwable_out } else { clone_out };
    target.publish_optional(output);
    Ok(status)
}

/// Reads the caller's lexical AOT class name, treating an empty name as global scope.
///
/// # Safety
/// `scope_ptr` must be readable for `scope_len` bytes when `scope_len > 0`.
#[cfg(not(test))]
unsafe fn aot_invocation_scope(scope_ptr: *const u8, scope_len: u64) -> Option<String> {
    if scope_ptr.is_null() || scope_len == 0 {
        return None;
    }
    let scope_len = usize::try_from(scope_len).ok()?;
    let bytes = unsafe { elephc_memoir::runtime_bytes::borrow(scope_ptr, scope_len) }?;
    String::from_utf8(bytes.to_vec()).ok().filter(|scope| !scope.is_empty())
}
