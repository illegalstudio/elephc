//! Purpose:
//! Exports post-barrier construction and method calls for classes declared by
//! eval fragments. Generated code uses this ABI when native object operations
//! may target a dynamic eval class instead of an AOT class.
//!
//! Called from:
//! - Generated EIR backend assembly through `__elephc_eval_new_object`.
//! - Generated EIR backend assembly through `__elephc_eval_try_new_object`.
//! - Generated EIR backend assembly through `__elephc_eval_method_call`.
//! - Generated runtime assembly through `__elephc_eval_string_context`.
//! - Generated runtime assembly through `__elephc_eval_sprintf_numeric_warning`.
//! - Generated runtime assembly through `__elephc_eval_object_is_enum` and
//!   `__elephc_eval_objects_share_class`.
//! - Generated EIR backend assembly through `__elephc_eval_static_method_call`.
//!
//! Key details:
//! - The ABI currently accepts positional arguments already boxed as Mixed cells.
//! - Calls return either a value cell or an uncaught throwable cell through
//!   `ElephcEvalResult`.

use super::util::{abi_name_to_string, clear_result, write_outcome};
use crate::abi::{ElephcEvalContext, ElephcEvalResult, ABI_VERSION};
use crate::context::{live_native_context_for_class, native_frame_active_eval_context, native_frame_called_class_override_context};
use crate::errors::EvalStatus;
use crate::interpreter;
use crate::interpreter::RuntimeValueOps;
use crate::runtime_hooks::ElephcRuntimeOps;
use crate::value::{RuntimeCell, RuntimeCellHandle};
use std::slice;

/// Constructs a class previously declared through `eval()` with positional cells.
///
/// # Safety
/// `ctx` must be a valid eval context handle. `name_ptr` must be readable for
/// `name_len` bytes when `name_len > 0`. `args` must be readable for
/// `arg_count` runtime-cell pointers when `arg_count > 0`, and `out` may be null.
#[cfg(not(test))]
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_new_object(
    ctx: *mut ElephcEvalContext,
    name_ptr: *const u8,
    name_len: u64,
    args: *const *mut RuntimeCell,
    arg_count: u64,
    out: *mut ElephcEvalResult,
) -> i32 {
    std::panic::catch_unwind(|| unsafe {
        eval_new_object_inner(ctx, name_ptr, name_len, args, arg_count, out)
    })
    .unwrap_or_else(|_| EvalStatus::RuntimeFatal.code())
}

/// Attempts to construct an eval-declared class with positional cells.
///
/// # Safety
/// `ctx` must be a valid eval context handle. `name_ptr` must be readable for
/// `name_len` bytes when `name_len > 0`. `args` must be readable for
/// `arg_count` runtime-cell pointers when `arg_count > 0`, and `out` may be null.
/// Returns -1 when the class name is not declared in the eval context.
#[cfg(not(test))]
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_try_new_object(
    ctx: *mut ElephcEvalContext,
    name_ptr: *const u8,
    name_len: u64,
    args: *const *mut RuntimeCell,
    arg_count: u64,
    out: *mut ElephcEvalResult,
) -> i32 {
    std::panic::catch_unwind(|| unsafe {
        eval_try_new_object_inner(ctx, name_ptr, name_len, args, arg_count, out)
    })
    .unwrap_or_else(|_| EvalStatus::RuntimeFatal.code())
}

/// Attempts constructorless allocation in the current interpreter activation.
///
/// # Safety
/// `ctx` must be null or a valid live eval context. A null context borrows the active
/// native-frame context or a live request owner. The name must be readable for `name_len`
/// bytes; `out` may be null. Returns -1 if no owning context or matching eval class exists.
#[cfg(not(test))]
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_try_allocate_object_v1(
    ctx: *mut ElephcEvalContext,
    name_ptr: *const u8,
    name_len: u64,
    out: *mut ElephcEvalResult,
) -> i32 {
    std::panic::catch_unwind(|| unsafe {
        eval_try_allocate_object_inner(ctx, name_ptr, name_len, out, false)
    }).unwrap_or_else(|_| EvalStatus::RuntimeFatal.code())
}

/// Allocates a native factory wrapper, including abstract subclasses, without a constructor.
///
/// # Safety
/// The context, name and output pointer obey `__elephc_eval_try_allocate_object_v1`.
/// The native factory validates the requested class family before calling this helper.
#[cfg(not(test))]
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_try_allocate_native_object_v1(
    ctx: *mut ElephcEvalContext,
    name_ptr: *const u8,
    name_len: u64,
    out: *mut ElephcEvalResult,
) -> i32 {
    std::panic::catch_unwind(|| unsafe {
        eval_try_allocate_object_inner(ctx, name_ptr, name_len, out, true)
    }).unwrap_or_else(|_| EvalStatus::RuntimeFatal.code())
}

/// Shares context discovery while keeping native factory and Reflection allocation distinct.
///
/// # Safety
/// Pointer validity is inherited from the two exported constructorless allocation helpers.
#[cfg(not(test))]
unsafe fn eval_try_allocate_object_inner(
    ctx: *mut ElephcEvalContext,
    name_ptr: *const u8,
    name_len: u64,
    out: *mut ElephcEvalResult,
    native_factory: bool,
) -> i32 {
    unsafe {
        clear_result(out);
        let Ok(name) = abi_name_to_string(name_ptr, name_len) else {
            return EvalStatus::RuntimeFatal.code();
        };
        let ctx = native_frame_active_eval_context().or_else(|| (!ctx.is_null()).then_some(ctx))
            .or_else(|| live_native_context_for_class(&name)).unwrap_or(std::ptr::null_mut());
        let Some(context) = ctx.as_mut() else { return -1; };
        if context.abi_version() != ABI_VERSION { return EvalStatus::AbiMismatch.code(); }
        context.sync_global_eval_classes();
        let mut values = ElephcRuntimeOps::with_context(context as *const ElephcEvalContext);
        let result = if native_factory {
            interpreter::execute_context_try_allocate_native_object_outcome(context, &name, &mut values)
        } else {
            interpreter::execute_context_try_allocate_object_outcome(context, &name, &mut values)
        };
        match result {
            Ok(Some(outcome)) => write_outcome(outcome, out).code(),
            Ok(None) => -1,
            Err(status) => status.code(),
        }
    }
}

/// Calls a method on a value that may be an eval-created object.
///
/// # Safety
/// `ctx` must be a valid eval context handle. `object` must point at a boxed
/// runtime cell. `method_ptr` must be readable for `method_len` bytes when
/// `method_len > 0`. `arg_pack` points at a native-word count followed by that
/// many runtime-cell pointers, and `out` may be null.
#[cfg(not(test))]
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_method_call(
    ctx: *mut ElephcEvalContext,
    object: *mut RuntimeCell,
    method_ptr: *const u8,
    method_len: u64,
    arg_pack: *const usize,
    out: *mut ElephcEvalResult,
) -> i32 {
    std::panic::catch_unwind(|| unsafe {
        eval_method_call_inner(ctx, object, method_ptr, method_len, arg_pack, out)
    })
    .unwrap_or_else(|_| EvalStatus::RuntimeFatal.code())
}

/// Applies eval-aware PHP string-context semantics to a boxed runtime value.
///
/// # Safety
/// `ctx` may be null when `value` is an eval-created object still registered with its
/// owning context. Otherwise it must be a valid eval context handle. `value` must point
/// at a boxed runtime cell, and `out` may be null.
#[cfg(not(test))]
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_string_context(
    ctx: *mut ElephcEvalContext,
    value: *mut RuntimeCell,
    out: *mut ElephcEvalResult,
) -> i32 {
    std::panic::catch_unwind(|| unsafe { eval_string_context_inner(ctx, value, out) })
        .unwrap_or_else(|_| EvalStatus::RuntimeFatal.code())
}

/// Emits the PHP warning for numeric conversion of an eval-created object.
///
/// # Safety
/// `ctx` may be null when `object` remains registered with its owning eval context.
/// `object` must be a live eval-created object payload. `is_float != 0` selects the
/// float wording; zero selects the integer wording.
#[cfg(not(test))]
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_sprintf_numeric_warning(
    ctx: *mut ElephcEvalContext,
    object: *mut RuntimeCell,
    is_float: u64,
) -> i32 {
    std::panic::catch_unwind(|| unsafe {
        eval_sprintf_numeric_warning_inner(ctx, object, is_float)
    })
    .unwrap_or_else(|_| EvalStatus::RuntimeFatal.code())
}

/// Reports whether an object payload is an enum case declared through `eval()`.
///
/// Returns 1 for an eval enum case and 0 otherwise, including for unregistered objects.
///
/// # Safety
/// `object` must be null or a live object payload; it is only used as an identity key.
#[cfg(not(test))]
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_object_is_enum(object: *mut RuntimeCell) -> u64 {
    std::panic::catch_unwind(|| eval_object_is_enum(object as u64) as u64).unwrap_or(0)
}

/// Looks an object identity up in the context that declared it, without dereferencing it.
#[cfg(not(test))]
pub(crate) fn eval_object_is_enum(identity: u64) -> bool {
    let Some(context) = crate::ffi::dynamic_destructors::dynamic_object_owner_context(identity)
        // Owners untrack their identities before teardown, so a registered owner is live.
        .and_then(|context| unsafe { context.as_ref() })
    else {
        return false;
    };
    context.abi_version() == ABI_VERSION
        && context.dynamic_object_class_name(identity).is_some_and(|name| context.has_enum(&name))
}

/// Reports whether two distinct objects that share a native class id also share their PHP class.
///
/// Eval classes are stored on `stdClass` or a compiled parent, so the native id alone cannot
/// tell them apart. Returns 1 when neither object is registered with eval or both have the same
/// eval class. Distinct closures are never equal, so they report 0.
///
/// # Safety
/// `left` and `right` must be live native object identities.
#[cfg(not(test))]
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_objects_share_class(
    left: *mut RuntimeCell, right: *mut RuntimeCell,
) -> u64 {
    std::panic::catch_unwind(|| unsafe {
        match (registered_eval_class_name(left as u64), registered_eval_class_name(right as u64)) {
            (None, None) => 1,
            (Some(left), Some(right)) => {
                u64::from(left != "Closure" && left.eq_ignore_ascii_case(&right))
            }
            _ => 0,
        }
    })
    .unwrap_or(0)
}

/// Returns the PHP class name the eval registry holds for a native object identity.
///
/// # Safety
/// The registered owner context of `identity`, when there is one, must be live.
#[cfg(not(test))]
unsafe fn registered_eval_class_name(identity: u64) -> Option<String> {
    let context = crate::ffi::dynamic_destructors::dynamic_object_owner_context(identity)?;
    let context = unsafe { context.as_ref()? };
    if context.abi_version() != ABI_VERSION {
        return None;
    }
    context.dynamic_object_class_name(identity)
}

/// Calls a static method on a class previously declared through `eval()`.
///
/// # Safety
/// `ctx` must be a valid eval context handle. `target_ptr` must be readable
/// for `target_len` bytes and contain `ClassName::method`. `arg_pack` points at
/// a native-word count followed by that many runtime-cell pointers, and `out`
/// may be null.
#[cfg(not(test))]
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_static_method_call(
    ctx: *mut ElephcEvalContext,
    target_ptr: *const u8,
    target_len: u64,
    arg_pack: *const usize,
    out: *mut ElephcEvalResult,
) -> i32 {
    std::panic::catch_unwind(|| unsafe {
        eval_static_method_call_inner(ctx, target_ptr, target_len, arg_pack, out)
    })
    .unwrap_or_else(|_| EvalStatus::RuntimeFatal.code())
}

/// Calls a static method through the current eval late-static AOT-frame override.
///
/// # Safety
/// `frame_class_ptr` and `method_ptr` must be readable UTF-8 byte ranges.
/// `arg_pack` points at a native-word count followed by that many runtime-cell
/// pointers, and `out` may be null.
#[cfg(not(test))]
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_native_frame_static_method_call(
    frame_class_ptr: *const u8,
    frame_class_len: u64,
    method_ptr: *const u8,
    method_len: u64,
    arg_pack: *const usize,
    out: *mut ElephcEvalResult,
) -> i32 {
    std::panic::catch_unwind(|| unsafe {
        eval_native_frame_static_method_call_inner(
            frame_class_ptr,
            frame_class_len,
            method_ptr,
            method_len,
            arg_pack,
            out,
        )
    })
    .unwrap_or_else(|_| EvalStatus::RuntimeFatal.code())
}

/// Runs the dynamic object-construction ABI body after installing a panic boundary.
///
/// # Safety
/// Mirrors `__elephc_eval_new_object`; callers must provide a valid context,
/// readable class-name bytes, and readable argument pointer storage.
#[cfg(not(test))]
unsafe fn eval_new_object_inner(
    ctx: *mut ElephcEvalContext,
    name_ptr: *const u8,
    name_len: u64,
    args: *const *mut RuntimeCell,
    arg_count: u64,
    out: *mut ElephcEvalResult,
) -> i32 {
    let Some(context) = ctx.as_mut() else {
        return EvalStatus::RuntimeFatal.code();
    };
    if context.abi_version() != ABI_VERSION {
        return EvalStatus::AbiMismatch.code();
    }
    let Ok(name) = abi_name_to_string(name_ptr, name_len) else {
        return EvalStatus::RuntimeFatal.code();
    };
    let Ok(arg_count) = usize::try_from(arg_count) else {
        return EvalStatus::RuntimeFatal.code();
    };
    if arg_count > 0 && args.is_null() {
        return EvalStatus::RuntimeFatal.code();
    }
    let args = if arg_count == 0 {
        Vec::new()
    } else {
        slice::from_raw_parts(args, arg_count)
            .iter()
            .map(|arg| RuntimeCellHandle::from_raw(*arg).borrowed())
            .collect()
    };
    clear_result(out);
    let mut values = ElephcRuntimeOps::with_context(context as *const ElephcEvalContext);
    match interpreter::execute_context_new_object_outcome(context, &name, args, &mut values) {
        Ok(outcome) => write_outcome(outcome, out).code(),
        Err(status) => status.code(),
    }
}

/// Runs the dynamic object-construction probe ABI body after installing a panic boundary.
///
/// # Safety
/// Mirrors `__elephc_eval_try_new_object`; callers must provide a valid context,
/// readable class-name bytes, and readable argument pointer storage.
#[cfg(not(test))]
unsafe fn eval_try_new_object_inner(
    ctx: *mut ElephcEvalContext,
    name_ptr: *const u8,
    name_len: u64,
    args: *const *mut RuntimeCell,
    arg_count: u64,
    out: *mut ElephcEvalResult,
) -> i32 {
    let Some(context) = ctx.as_mut() else {
        return EvalStatus::RuntimeFatal.code();
    };
    if context.abi_version() != ABI_VERSION {
        return EvalStatus::AbiMismatch.code();
    }
    let Ok(name) = abi_name_to_string(name_ptr, name_len) else {
        return EvalStatus::RuntimeFatal.code();
    };
    let Ok(arg_count) = usize::try_from(arg_count) else {
        return EvalStatus::RuntimeFatal.code();
    };
    if arg_count > 0 && args.is_null() {
        return EvalStatus::RuntimeFatal.code();
    }
    let args = if arg_count == 0 {
        Vec::new()
    } else {
        slice::from_raw_parts(args, arg_count)
            .iter()
            .map(|arg| RuntimeCellHandle::from_raw(*arg).borrowed())
            .collect()
    };
    clear_result(out);
    let mut values = ElephcRuntimeOps::with_context(context as *const ElephcEvalContext);
    match interpreter::execute_context_try_new_object_outcome(context, &name, args, &mut values) {
        Ok(Some(outcome)) => write_outcome(outcome, out).code(),
        Ok(None) => -1,
        Err(status) => status.code(),
    }
}

/// Runs the dynamic static-method call ABI body after installing a panic boundary.
///
/// # Safety
/// Mirrors `__elephc_eval_static_method_call`; callers must provide a valid
/// context, readable `ClassName::method` bytes, and a readable argument pack.
#[cfg(not(test))]
unsafe fn eval_static_method_call_inner(
    ctx: *mut ElephcEvalContext,
    target_ptr: *const u8,
    target_len: u64,
    arg_pack: *const usize,
    out: *mut ElephcEvalResult,
) -> i32 {
    let Some(context) = ctx.as_mut() else {
        return EvalStatus::RuntimeFatal.code();
    };
    if context.abi_version() != ABI_VERSION {
        return EvalStatus::AbiMismatch.code();
    }
    if arg_pack.is_null() {
        return EvalStatus::RuntimeFatal.code();
    }
    let Ok(target) = abi_name_to_string(target_ptr, target_len) else {
        return EvalStatus::RuntimeFatal.code();
    };
    let Some((class_name, method)) = target.rsplit_once("::") else {
        return EvalStatus::RuntimeFatal.code();
    };
    let arg_count = *arg_pack;
    let arg_ptrs = arg_pack.add(1) as *const *mut RuntimeCell;
    let args = if arg_count == 0 {
        Vec::new()
    } else {
        slice::from_raw_parts(arg_ptrs, arg_count)
            .iter()
            .map(|arg| RuntimeCellHandle::from_raw(*arg).borrowed())
            .collect()
    };
    clear_result(out);
    let mut values = ElephcRuntimeOps::with_context(context as *const ElephcEvalContext);
    match interpreter::execute_context_static_method_call_outcome(
        context, class_name, method, args, &mut values,
    ) {
        Ok(outcome) => write_outcome(outcome, out).code(),
        Err(status) => status.code(),
    }
}

/// Runs a late-static eval override call from a generated/AOT frame.
///
/// # Safety
/// Mirrors `__elephc_eval_native_frame_static_method_call`; callers must
/// provide readable frame/method names and a readable argument pack.
#[cfg(not(test))]
unsafe fn eval_native_frame_static_method_call_inner(
    frame_class_ptr: *const u8,
    frame_class_len: u64,
    method_ptr: *const u8,
    method_len: u64,
    arg_pack: *const usize,
    out: *mut ElephcEvalResult,
) -> i32 {
    if arg_pack.is_null() {
        return EvalStatus::RuntimeFatal.code();
    }
    let Ok(frame_class) = abi_name_to_string(frame_class_ptr, frame_class_len) else {
        return EvalStatus::RuntimeFatal.code();
    };
    let Ok(method) = abi_name_to_string(method_ptr, method_len) else {
        return EvalStatus::RuntimeFatal.code();
    };
    let Some((context, called_class)) = native_frame_called_class_override_context(&frame_class)
    else {
        return -1;
    };
    let Some(context) = context.as_mut() else {
        return EvalStatus::RuntimeFatal.code();
    };
    if context.abi_version() != ABI_VERSION {
        return EvalStatus::AbiMismatch.code();
    }
    let arg_count = *arg_pack;
    let arg_ptrs = arg_pack.add(1) as *const *mut RuntimeCell;
    let args = if arg_count == 0 {
        Vec::new()
    } else {
        slice::from_raw_parts(arg_ptrs, arg_count)
            .iter()
            .map(|arg| RuntimeCellHandle::from_raw(*arg).borrowed())
            .collect()
    };
    clear_result(out);
    let mut values = ElephcRuntimeOps::with_context(context as *const ElephcEvalContext);
    match interpreter::execute_context_static_method_call_outcome(
        context,
        &called_class,
        &method,
        args,
        &mut values,
    ) {
        Ok(outcome) => write_outcome(outcome, out).code(),
        Err(status) => status.code(),
    }
}

/// Runs the dynamic method-call ABI body after installing a panic boundary.
///
/// # Safety
/// Mirrors `__elephc_eval_method_call`; callers must provide a valid context,
/// boxed object cell, readable method-name bytes, and a readable argument pack.
#[cfg(not(test))]
unsafe fn eval_method_call_inner(
    ctx: *mut ElephcEvalContext,
    object: *mut RuntimeCell,
    method_ptr: *const u8,
    method_len: u64,
    arg_pack: *const usize,
    out: *mut ElephcEvalResult,
) -> i32 {
    let Some(context) = ctx.as_mut() else {
        return EvalStatus::RuntimeFatal.code();
    };
    if context.abi_version() != ABI_VERSION {
        return EvalStatus::AbiMismatch.code();
    }
    if object.is_null() || arg_pack.is_null() {
        return EvalStatus::RuntimeFatal.code();
    }
    let Ok(method) = abi_name_to_string(method_ptr, method_len) else {
        return EvalStatus::RuntimeFatal.code();
    };
    let arg_count = *arg_pack;
    let arg_ptrs = arg_pack.add(1) as *const *mut RuntimeCell;
    let args = if arg_count == 0 {
        Vec::new()
    } else {
        slice::from_raw_parts(arg_ptrs, arg_count)
            .iter()
            .map(|arg| RuntimeCellHandle::from_raw(*arg).borrowed())
            .collect()
    };
    clear_result(out);
    let mut values = ElephcRuntimeOps::with_context(context as *const ElephcEvalContext);
    match interpreter::execute_context_method_call_outcome(
        context,
        RuntimeCellHandle::from_raw(object).borrowed(),
        &method,
        args,
        &mut values,
    ) {
        Ok(outcome) => write_outcome(outcome, out).code(),
        Err(status) => status.code(),
    }
}

/// Runs the eval-aware string-context ABI body after installing a panic boundary.
///
/// # Safety
/// Mirrors `__elephc_eval_string_context`; callers must provide a boxed cell. Dynamic
/// objects recover their owning eval context from the process registry, so they remain
/// stringable after crossing into an ordinary AOT helper that has no local eval slot.
#[cfg(not(test))]
unsafe fn eval_string_context_inner(
    ctx: *mut ElephcEvalContext,
    value: *mut RuntimeCell,
    out: *mut ElephcEvalResult,
) -> i32 {
    if value.is_null() {
        return EvalStatus::RuntimeFatal.code();
    }
    let value = RuntimeCellHandle::from_raw(value).borrowed();
    let mut probe = ElephcRuntimeOps::new();
    let owner = probe.object_identity(value).ok().and_then(|identity| {
        crate::ffi::dynamic_destructors::dynamic_object_owner_context(identity)
    });
    let resolved_context = owner.unwrap_or(ctx);
    let Some(context) = resolved_context.as_mut() else {
        return EvalStatus::RuntimeFatal.code();
    };
    if context.abi_version() != ABI_VERSION {
        return EvalStatus::AbiMismatch.code();
    }
    clear_result(out);
    let mut values = ElephcRuntimeOps::with_context(context as *const ElephcEvalContext);
    match interpreter::execute_context_string_outcome(
        context,
        value,
        &mut values,
    ) {
        Ok(outcome) => write_outcome(outcome, out).code(),
        Err(status) => status.code(),
    }
}

/// Runs the eval-created object numeric-warning ABI body after installing a panic boundary.
///
/// # Safety
/// Mirrors `__elephc_eval_sprintf_numeric_warning`; `object` must remain live for the
/// duration of the registry lookup and warning emission.
#[cfg(not(test))]
unsafe fn eval_sprintf_numeric_warning_inner(
    ctx: *mut ElephcEvalContext,
    object: *mut RuntimeCell,
    is_float: u64,
) -> i32 {
    if object.is_null() {
        return EvalStatus::RuntimeFatal.code();
    }
    let identity = object as u64;
    let owner = crate::ffi::dynamic_destructors::dynamic_object_owner_context(identity);
    let resolved_context = owner.unwrap_or(ctx);
    let Some(context) = resolved_context.as_mut() else {
        return EvalStatus::RuntimeFatal.code();
    };
    if context.abi_version() != ABI_VERSION {
        return EvalStatus::AbiMismatch.code();
    }
    let Some(class_name) = context.dynamic_object_class_name(identity) else {
        return EvalStatus::RuntimeFatal.code();
    };
    let target = if is_float & 0xff == 0 { "int" } else { "float" };
    // A comparison sets bit 8: PHP raises a notice there, and a warning for a cast or a format.
    let severity = if is_float & 0x100 == 0 { "Warning" } else { "Notice" };
    let mut values = ElephcRuntimeOps::with_context(context as *const ElephcEvalContext);
    match values.warning(&format!(
        "{severity}: Object of class {} could not be converted to {target}\n",
        class_name.trim_start_matches('\\')
    )) {
        Ok(()) => EvalStatus::Ok.code(),
        Err(status) => status.code(),
    }
}

/// Fetches a PostgreSQL row for a runtime-declared class, returning -1 on a missing declaration.
///
/// # Safety
/// The caller supplies four borrowed boxed argument cells and an output slot for the
/// owned result or Throwable. The cells must remain live until the call returns.
#[cfg(not(test))]
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_pgsql_runtime_fetch_v1(
    args: *const *mut RuntimeCell, out: *mut ElephcEvalResult,
) -> i32 {
    std::panic::catch_unwind(|| unsafe {
        if args.is_null() || out.is_null() { return EvalStatus::RuntimeFatal.code() }
        clear_result(out);
        let pointers = slice::from_raw_parts(args, 4);
        if pointers.iter().any(|p| p.is_null()) { return EvalStatus::RuntimeFatal.code() }
        let arguments: Vec<_> = pointers.iter()
            .map(|&p| RuntimeCellHandle::from_raw(p).borrowed()).collect();
        let Ok(bytes) = ElephcRuntimeOps::new().string_bytes(arguments[2]) else {
            return EvalStatus::RuntimeFatal.code();
        };
        let Ok(name) = std::str::from_utf8(&bytes) else { return -1 };
        let Some(ctx) = live_native_context_for_class(name).or_else(native_frame_active_eval_context) else { return -1 };
        let Some(context) = ctx.as_mut() else { return -1 };
        if context.abi_version() != ABI_VERSION { return EvalStatus::AbiMismatch.code() }
        context.sync_global_eval_classes();
        let mut values = ElephcRuntimeOps::with_context(ctx);
        match interpreter::execute_context_pgsql_fetch(context, &arguments, &mut values) {
            Ok(Some(outcome)) => write_outcome(outcome, out).code(),
            Ok(None) => -1,
            Err(status) => status.code(),
        }
    }).unwrap_or_else(|_| EvalStatus::RuntimeFatal.code())
}
