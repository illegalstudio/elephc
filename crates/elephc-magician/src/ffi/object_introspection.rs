//! Purpose:
//! Exports post-barrier object introspection for values that may have been
//! created from eval-declared classes. Generated code uses this ABI when native
//! type metadata must consult the persistent eval context.
//!
//! Called from:
//! - Generated EIR backend assembly through `__elephc_eval_object_class_name`.
//! - Generated EIR backend assembly through `__elephc_eval_object_is_a`.
//! - Generated EIR backend assembly through `__elephc_eval_object_is_a_dynamic`.
//! - Generated EIR backend assembly through `__elephc_eval_member_exists`.
//! - Generated EIR backend assembly through `__elephc_eval_class_relation`.
//! - Generated EIR backend assembly through `__elephc_eval_dynamic_object_has_to_string`.
//!
//! Key details:
//! - Class-name and relation lookups return boxed Mixed cells through `ElephcEvalResult`.
//! - Named predicate probes fail closed as false; dynamic `instanceof` invalid
//!   targets return -1 so generated code can raise PHP's catchable `Error`.
//! - Relation predicates prefer a dynamic object's owner over the caller context. Context-free
//!   native values consult global eval aliases only for registered targets, then use native
//!   class metadata directly.

use super::util::{abi_name_to_string, clear_result, write_outcome};
use crate::abi::{ElephcEvalContext, ElephcEvalResult, ABI_VERSION};
use crate::errors::EvalStatus;
use crate::interpreter::{self, EvalOutcome};
use crate::runtime_hooks::ElephcRuntimeOps;
#[cfg(not(test))]
use crate::runtime_hooks::owner_frames::{with_consumed_runtime_cell, with_replaced_runtime_cell};
use crate::interpreter::RuntimeValueOps;
use crate::value::{RuntimeCell, RuntimeCellHandle};

const CLASS_LOOKUP_GET_CLASS: u64 = 0;
const CLASS_LOOKUP_GET_PARENT_CLASS: u64 = 1;
const MEMBER_LOOKUP_METHOD_EXISTS: u64 = 0;
const MEMBER_LOOKUP_PROPERTY_EXISTS: u64 = 1;
const CLASS_RELATION_IMPLEMENTS: u64 = 0;
const CLASS_RELATION_PARENTS: u64 = 1;
const CLASS_RELATION_USES: u64 = 2;
const RUNTIME_TAG_OBJECT: u64 = elephc_memoir::ValueTag::OBJECT.abi_u64();

/// Tests an eval class string against a target and its compiled inheritance candidates.
/// The first NUL-separated candidate is the target used by the exclude-self rule.
///
/// # Safety
/// Both byte ranges must be readable UTF-8. Contexts are borrowed only on their owning thread.
#[cfg(not(test))]
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_class_string_relation_v1(
    source_ptr: *const u8, source_len: u64, candidates_ptr: *const u8,
    candidates_len: u64, exclude_self: u64,
) -> u64 {
    std::panic::catch_unwind(|| unsafe {
        let Ok(source) = abi_name_to_string(source_ptr, source_len) else { return 0; };
        let Ok(candidates) = abi_name_to_string(candidates_ptr, candidates_len) else { return 0; };
        let candidates = candidates.split('\0').collect::<Vec<_>>();
        let owner = crate::context::native_frame_active_eval_context()
            .or_else(|| crate::context::live_native_context_for_class(&source));
        if let Some(context) = owner.and_then(|owner| owner.as_mut()) {
            context.sync_global_eval_classes();
            return u64::from(crate::context::native_class_string_relation(context, &source, &candidates, exclude_self != 0));
        }
        // A read-only query can use a metadata snapshot without registering object ownership.
        // Unknown names need no declaration bodies or temporary context.
        if !crate::context::global_eval_class_like_exists(&source) { return 0; }
        let mut snapshot = ElephcEvalContext::new();
        snapshot.sync_global_eval_classes();
        u64::from(crate::context::native_class_string_relation(&snapshot, &source, &candidates, exclude_self != 0))
    }).unwrap_or(0)
}

/// Resolves a callback's owner before its explicit caller or active native invocation context.
/// Named callbacks have no object owner and use the existing scoped native-frame context.
///
/// # Safety
/// `object` must be null or a live boxed value and `ctx` null or a valid context handle.
/// The returned context is borrowed from its existing request host.
#[cfg(not(test))]
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_object_context(
    ctx: *mut ElephcEvalContext, object: *mut RuntimeCell,
) -> *mut ElephcEvalContext {
    std::panic::catch_unwind(|| {
        if object.is_null() { return std::ptr::null_mut(); }
        let object = RuntimeCellHandle::from_raw(object).borrowed();
        let mut values = ElephcRuntimeOps::new();
        let owner = values.object_identity(object).ok().and_then(|identity| {
            crate::ffi::dynamic_destructors::dynamic_object_owner_context(identity)
        });
        let resolved = owner.or_else(|| (!ctx.is_null()).then_some(ctx))
            .or_else(crate::context::native_frame_active_eval_context)
            .unwrap_or(std::ptr::null_mut());
        match unsafe { resolved.as_ref() } {
            Some(context) if context.abi_version() == ABI_VERSION => resolved,
            _ => std::ptr::null_mut(),
        }
    }).unwrap_or(std::ptr::null_mut())
}

/// Resolves `get_class()` or `get_parent_class()` against eval dynamic objects.
///
/// # Safety
/// `ctx` must be a valid eval context handle. `object_or_class` must point at a
/// boxed runtime cell, `lookup_kind` must be a supported lookup discriminator,
/// and `out` may be null.
#[cfg(not(test))]
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_object_class_name(
    ctx: *mut ElephcEvalContext,
    object_or_class: *mut RuntimeCell,
    lookup_kind: u64,
    out: *mut ElephcEvalResult,
) -> i32 {
    std::panic::catch_unwind(|| unsafe {
        eval_object_class_name_inner(ctx, object_or_class, lookup_kind, out)
    })
    .unwrap_or_else(|_| EvalStatus::RuntimeFatal.code())
}

/// Status returned when an object has no owning eval context.
///
/// The generated runtime treats this as "fall back to the compiled class-name tables"; every
/// other non-zero code is a real eval failure.
pub const EVAL_DYNAMIC_CLASS_NOT_FOUND: i32 = 1;

/// Resolves `get_class()` for an object that may belong to an eval-declared class.
///
/// Unlike [`__elephc_eval_object_class_name`], this entry takes the object's raw payload
/// pointer and finds its owning eval context from the process-local dynamic-object registry.
/// Compiled functions that do not own an eval context (the GMP prelude helpers, ordinary AOT
/// functions called from eval) use it so their diagnostics name the eval class instead of the
/// native `stdClass` carrier.
///
/// # Safety
/// `object` must be null or a live object payload, `lookup_kind` must be a supported lookup
/// discriminator, and `out` may be null.
#[cfg(not(test))]
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_dynamic_object_class_name(
    object: *mut RuntimeCell,
    lookup_kind: u64,
    out: *mut ElephcEvalResult,
) -> i32 {
    std::panic::catch_unwind(|| unsafe {
        if object.is_null() {
            return EVAL_DYNAMIC_CLASS_NOT_FOUND;
        }
        let Some(context) =
            crate::ffi::dynamic_destructors::dynamic_object_owner_context(object as u64)
        else {
            return EVAL_DYNAMIC_CLASS_NOT_FOUND;
        };
        let Some(context) = context.as_mut() else {
            return EVAL_DYNAMIC_CLASS_NOT_FOUND;
        };
        if context.abi_version() != ABI_VERSION {
            return EvalStatus::AbiMismatch.code();
        }
        let Some(lookup) = object_class_name_lookup(lookup_kind) else {
            return EvalStatus::RuntimeFatal.code();
        };
        // Compiled callers hold the raw object payload. The temporary box and the returned
        // name have independent leases until the native caller can take the name.
        let mut values = ElephcRuntimeOps::new();
        let Ok(boxed) = values.raw_heap_word_value(object as u64) else {
            return EVAL_DYNAMIC_CLASS_NOT_FOUND;
        };
        clear_result(out);
        let result = with_replaced_runtime_cell(
            boxed, &mut (context, values),
            |(context, _), boxed| {
                let mut values = ElephcRuntimeOps::with_context(*context as *const ElephcEvalContext);
                interpreter::execute_context_object_class_name(context, lookup, boxed, &mut values).map(Some)
            },
            |(_, values), name| values.retain(name),
            |(_, values), boxed| {
                // This ABI continues to report lookup status independently of boxing cleanup.
                let _ = values.release(boxed);
                Ok(())
            },
        );
        match result {
            Ok(Some(name)) => write_outcome(EvalOutcome::Value(name), out).code(),
            Ok(None) => EvalStatus::RuntimeFatal.code(),
            Err(status) => status.code(),
        }
    })
    .unwrap_or_else(|_| EvalStatus::RuntimeFatal.code())
}

/// Probes an eval-created object's stringability without invoking user code.
///
/// Compiled argument guards consult this before native carrier metadata so eval overrides
/// take precedence over inherited hooks. The owning eval context is recovered from the dynamic
/// object registry. Returns 1 when conversion is available, or 0 on a missing owner, invalid
/// ABI, failed lookup, or panic, matching the fail-closed contract of the other predicates.
///
/// # Safety
/// `object` must be null or a live object payload that remains valid throughout the probe.
#[cfg(not(test))]
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_dynamic_object_has_to_string(
    object: *mut RuntimeCell,
) -> u64 {
    std::panic::catch_unwind(|| unsafe {
        if object.is_null() { return 0; }
        let Some(context) =
            crate::ffi::dynamic_destructors::dynamic_object_owner_context(object as u64)
        else { return 0; };
        let Some(context) = context.as_mut() else { return 0; };
        if context.abi_version() != ABI_VERSION { return 0; }
        let values = ElephcRuntimeOps::with_context(context as *const ElephcEvalContext);
        let Ok(boxed) = ElephcRuntimeOps::object_from_raw(object) else { return 0; };
        let available = with_consumed_runtime_cell(
            boxed, &mut (context, values),
            |(context, values), boxed| interpreter::execute_context_object_has_to_string(context, boxed, values),
            |(_, values), boxed| values.release(boxed),
        );
        u64::from(matches!(available, Ok(true)))
    }).unwrap_or(0)
}

/// Tests whether an object satisfies a class/interface relation in the eval context.
///
/// # Safety
/// `ctx` may be null or must be a valid eval context handle. `object` must point
/// at a boxed runtime cell. `target_ptr` must be readable for `target_len` bytes
/// when `target_len > 0`.
#[cfg(not(test))]
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_object_is_a(
    ctx: *mut ElephcEvalContext,
    object: *mut RuntimeCell,
    target_ptr: *const u8,
    target_len: u64,
    exclude_self: u64,
) -> i32 {
    std::panic::catch_unwind(|| unsafe {
        eval_object_is_a_inner(ctx, object, target_ptr, target_len, exclude_self)
    })
    .unwrap_or(0)
}

/// Tests whether an object satisfies a runtime string/object class target.
///
/// # Safety
/// `ctx` may be null or must be a valid eval context handle. `object` and
/// `target` must point at boxed runtime cells. Returns -1 when the target is
/// invalid for `instanceof`.
#[cfg(not(test))]
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_object_is_a_dynamic(
    ctx: *mut ElephcEvalContext,
    object: *mut RuntimeCell,
    target: *mut RuntimeCell,
    exclude_self: u64,
) -> i32 {
    std::panic::catch_unwind(|| unsafe {
        eval_object_is_a_dynamic_inner(ctx, object, target, exclude_self)
    })
    .unwrap_or(-1)
}

/// Tests whether a method or property exists in the eval context.
///
/// # Safety
/// `ctx` must be a valid eval context handle. `target` and `member` must point
/// at boxed runtime cells. `lookup_kind` must be a supported discriminator.
#[cfg(not(test))]
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_member_exists(
    ctx: *mut ElephcEvalContext,
    target: *mut RuntimeCell,
    member: *mut RuntimeCell,
    lookup_kind: u64,
) -> i32 {
    std::panic::catch_unwind(|| unsafe {
        eval_member_exists_inner(ctx, target, member, lookup_kind)
    })
    .unwrap_or(0)
}

/// Resolves class/interface/trait relation metadata in the eval context.
///
/// # Safety
/// `ctx` must be a valid eval context handle. `target` must point at a boxed
/// runtime cell. `relation_kind` must be a supported discriminator, and `out`
/// may be null.
#[cfg(not(test))]
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_class_relation(
    ctx: *mut ElephcEvalContext,
    target: *mut RuntimeCell,
    relation_kind: u64,
    out: *mut ElephcEvalResult,
) -> i32 {
    std::panic::catch_unwind(|| unsafe {
        eval_class_relation_inner(ctx, target, relation_kind, out)
    })
    .unwrap_or_else(|_| EvalStatus::RuntimeFatal.code())
}

/// Runs the eval object class-name ABI body after installing a panic boundary.
///
/// # Safety
/// Mirrors `__elephc_eval_object_class_name`; callers must provide a valid
/// context, a boxed runtime cell, and optional writable result storage.
#[cfg(not(test))]
unsafe fn eval_object_class_name_inner(
    ctx: *mut ElephcEvalContext,
    object_or_class: *mut RuntimeCell,
    lookup_kind: u64,
    out: *mut ElephcEvalResult,
) -> i32 {
    let Some(context) = ctx.as_mut() else {
        return EvalStatus::RuntimeFatal.code();
    };
    if context.abi_version() != ABI_VERSION {
        return EvalStatus::AbiMismatch.code();
    }
    if object_or_class.is_null() {
        return EvalStatus::RuntimeFatal.code();
    }
    let Some(lookup) = object_class_name_lookup(lookup_kind) else {
        return EvalStatus::RuntimeFatal.code();
    };
    clear_result(out);
    let mut values = ElephcRuntimeOps::with_context(context as *const ElephcEvalContext);
    match interpreter::execute_context_object_class_name(
        context,
        lookup,
        RuntimeCellHandle::from_raw(object_or_class).borrowed(),
        &mut values,
    ) {
        Ok(result) => write_outcome(EvalOutcome::Value(result), out).code(),
        Err(status) => status.code(),
    }
}

/// Resolves the shared lookup discriminator for both raw and boxed object entry points.
#[cfg(not(test))]
fn object_class_name_lookup(lookup_kind: u64) -> Option<&'static str> {
    match lookup_kind {
        CLASS_LOOKUP_GET_CLASS => Some("get_class"),
        CLASS_LOOKUP_GET_PARENT_CLASS => Some("get_parent_class"),
        _ => None,
    }
}

/// Runs the eval class-relation ABI body after installing a panic boundary.
///
/// # Safety
/// Mirrors `__elephc_eval_class_relation`; callers must provide a valid context,
/// a boxed runtime cell target, and optional writable result storage.
#[cfg(not(test))]
unsafe fn eval_class_relation_inner(
    ctx: *mut ElephcEvalContext,
    target: *mut RuntimeCell,
    relation_kind: u64,
    out: *mut ElephcEvalResult,
) -> i32 {
    let Some(context) = ctx.as_mut() else {
        return EvalStatus::RuntimeFatal.code();
    };
    if context.abi_version() != ABI_VERSION {
        return EvalStatus::AbiMismatch.code();
    }
    if target.is_null() {
        return EvalStatus::RuntimeFatal.code();
    }
    let lookup = match relation_kind {
        CLASS_RELATION_IMPLEMENTS => "class_implements",
        CLASS_RELATION_PARENTS => "class_parents",
        CLASS_RELATION_USES => "class_uses",
        _ => return EvalStatus::RuntimeFatal.code(),
    };
    clear_result(out);
    let mut values = ElephcRuntimeOps::with_context(context as *const ElephcEvalContext);
    match interpreter::execute_context_class_relation(
        context,
        lookup,
        RuntimeCellHandle::from_raw(target).borrowed(),
        &mut values,
    ) {
        Ok(result) => write_outcome(EvalOutcome::Value(result), out).code(),
        Err(status) => status.code(),
    }
}

/// Runs the eval object relation ABI body after installing a panic boundary.
///
/// # Safety
/// Mirrors `__elephc_eval_object_is_a`; invalid handles or unreadable target
/// storage fail closed as false.
#[cfg(not(test))]
unsafe fn eval_object_is_a_inner(
    ctx: *mut ElephcEvalContext,
    object: *mut RuntimeCell,
    target_ptr: *const u8,
    target_len: u64,
    exclude_self: u64,
) -> i32 {
    if object.is_null() {
        return 0;
    }
    let Ok(target) = abi_name_to_string(target_ptr, target_len) else {
        return 0;
    };
    let object = RuntimeCellHandle::from_raw(object).borrowed();
    match eval_object_relation_with_target(ctx, object, &target, None, exclude_self != 0) {
        Ok(result) => i32::from(result),
        Err(_) => 0,
    }
}

/// Resolves one named object relation through live eval metadata or a gated snapshot.
#[cfg(not(test))]
unsafe fn eval_object_relation_with_target(
    ctx: *mut ElephcEvalContext,
    object: RuntimeCellHandle,
    target: &str,
    target_owner: Option<*mut ElephcEvalContext>,
    exclude_self: bool,
) -> Result<bool, EvalStatus> {
    let target = target.trim_start_matches('\\');
    let mut probe = ElephcRuntimeOps::new();
    let object_owner = probe.object_identity(object).ok().and_then(|identity| {
        crate::ffi::dynamic_destructors::dynamic_object_owner_context(identity)
    });
    let resolved = object_owner
        .or(target_owner)
        .or_else(crate::context::native_frame_active_eval_context)
        .unwrap_or(ctx);
    if let Some(context) = resolved.as_mut() {
        if context.abi_version() != ABI_VERSION {
            return Err(EvalStatus::AbiMismatch);
        }
        context.sync_global_eval_classes();
        let mut values = ElephcRuntimeOps::with_context(context as *const ElephcEvalContext);
        return interpreter::execute_context_object_is_a(
            context,
            object,
            target,
            exclude_self,
            &mut values,
        );
    }
    if !crate::context::global_eval_class_like_exists(target) {
        return probe.object_is_a(object, target, exclude_self);
    }
    let mut snapshot = ElephcEvalContext::new();
    snapshot.sync_global_eval_classes();
    let mut values = ElephcRuntimeOps::with_context(&snapshot as *const ElephcEvalContext);
    interpreter::execute_context_object_is_a(
        &mut snapshot,
        object,
        target,
        exclude_self,
        &mut values,
    )
}

/// Runs the eval dynamic object relation ABI body after installing a panic boundary.
///
/// # Safety
/// Mirrors `__elephc_eval_object_is_a_dynamic`; invalid target cells report -1
/// so generated code can use the normal dynamic-`instanceof` fatal path.
#[cfg(not(test))]
unsafe fn eval_object_is_a_dynamic_inner(
    ctx: *mut ElephcEvalContext,
    object: *mut RuntimeCell,
    target: *mut RuntimeCell,
    exclude_self: u64,
) -> i32 {
    if object.is_null() || target.is_null() {
        return -1;
    }
    let object = RuntimeCellHandle::from_raw(object).borrowed();
    let target = RuntimeCellHandle::from_raw(target).borrowed();
    let mut probe = ElephcRuntimeOps::new();
    let (target, target_owner) = match probe.type_tag(target) {
        Ok(crate::interpreter::EVAL_TAG_STRING) => {
            let Ok(bytes) = probe.string_bytes(target) else { return -1; };
            let Ok(target) = String::from_utf8(bytes) else { return 0; };
            (target, None)
        }
        Ok(RUNTIME_TAG_OBJECT) => {
            let Ok(identity) = probe.object_identity(target) else { return -1; };
            let owner = crate::ffi::dynamic_destructors::dynamic_object_owner_context(identity);
            let resolved = owner.unwrap_or(ctx);
            let dynamic_name = if let Some(context) = resolved.as_mut() {
                if context.abi_version() != ABI_VERSION {
                    return -1;
                }
                context.sync_global_eval_classes();
                context.dynamic_object_class_name(identity)
            } else {
                None
            };
            let target = match dynamic_name {
                Some(target) => target,
                None => {
                    let Ok(class_name) = probe.object_class_name(target) else { return -1; };
                    let bytes = probe.string_bytes(class_name);
                    let released = probe.release(class_name);
                    if released.is_err() { return -1; }
                    let Ok(bytes) = bytes else { return -1; };
                    let Ok(target) = String::from_utf8(bytes) else { return -1; };
                    target
                }
            };
            (target, owner)
        }
        _ => return -1,
    };
    match eval_object_relation_with_target(
        ctx,
        object,
        &target,
        target_owner,
        exclude_self != 0,
    ) {
        Ok(result) => i32::from(result),
        Err(_) => -1,
    }
}

/// Runs the eval member-exists ABI body after installing a panic boundary.
///
/// # Safety
/// Mirrors `__elephc_eval_member_exists`; invalid handles fail closed as false.
#[cfg(not(test))]
unsafe fn eval_member_exists_inner(
    ctx: *mut ElephcEvalContext,
    target: *mut RuntimeCell,
    member: *mut RuntimeCell,
    lookup_kind: u64,
) -> i32 {
    let Some(context) = ctx.as_mut() else {
        return 0;
    };
    if context.abi_version() != ABI_VERSION || target.is_null() || member.is_null() {
        return 0;
    }
    let lookup = match lookup_kind {
        MEMBER_LOOKUP_METHOD_EXISTS => "method_exists",
        MEMBER_LOOKUP_PROPERTY_EXISTS => "property_exists",
        _ => return 0,
    };
    let mut values = ElephcRuntimeOps::with_context(context as *const ElephcEvalContext);
    match interpreter::execute_context_member_exists(
        context,
        lookup,
        RuntimeCellHandle::from_raw(target).borrowed(),
        RuntimeCellHandle::from_raw(member).borrowed(),
        &mut values,
    ) {
        Ok(result) => i32::from(result),
        Err(_) => 0,
    }
}
