//! Purpose:
//! Resolves PHP callbacks into normalized callable targets.
//! Invocation strategies live in focused child modules.
//!
//! Called from:
//! - `crate::interpreter::builtins::registry` re-exports.
//!
//! Key details:
//! - Helpers are scoped to the eval interpreter and operate on already parsed
//!   EvalIR call metadata or evaluated runtime-cell handles.
//! - Callback normalization remains centralized while dispatch is grouped by
//!   evaluated, object, static, and call-array entry surfaces.

mod array_dispatch;
mod call_user_func;
mod execution;
mod forward_static_call;
mod native_descriptor;
mod object_dispatch;
mod ownership;
pub(in crate::interpreter) use ownership::*;
mod static_dispatch;

use super::*;

pub(in crate::interpreter) use array_dispatch::*;
pub(in crate::interpreter) use call_user_func::*;
pub(in crate::interpreter) use execution::*;
use object_dispatch::*;
use native_descriptor::*;
use static_dispatch::*;

/// Distinguishes PHP's invokable-object callback form from an explicit method callback.
#[derive(Clone, Copy, PartialEq, Eq)]
enum EvalObjectCallbackKind {
    /// A bare object callback whose `__invoke` magic method is callable regardless of visibility.
    InvokableObject,
    /// An explicit object-method callback that must pass normal visibility validation.
    Method,
}

/// Returns the canonical name of a scope builtin that PHP forbids through dynamic invocation.
fn eval_forbidden_dynamic_scope_builtin(name: &str) -> Option<&'static str> {
    if name.eq_ignore_ascii_case("func_get_arg") {
        Some("func_get_arg")
    } else if name.eq_ignore_ascii_case("func_get_args") {
        Some("func_get_args")
    } else if name.eq_ignore_ascii_case("func_num_args") {
        Some("func_num_args")
    } else if name.eq_ignore_ascii_case("get_defined_vars") {
        Some("get_defined_vars")
    } else {
        None
    }
}

/// Throws PHP's dynamic-call diagnostic for one forbidden scope builtin.
fn eval_throw_forbidden_dynamic_scope_builtin<T>(
    name: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<T, EvalStatus> {
    eval_throw_error(
        &format!("Cannot call {name}() dynamically"),
        context,
        values,
    )
}

/// Dispatches `call_user_func_array` with optional lexical scope for special class receivers.
pub(in crate::interpreter) fn eval_call_user_func_array_with_values_from_scope(
    callback: RuntimeCellHandle,
    arg_array: RuntimeCellHandle,
    lexical_scope: Option<&ElephcEvalScope>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_call_user_func_array_values_as(
        "call_user_func_array",
        callback,
        arg_array,
        lexical_scope,
        context,
        values,
    )
}

/// Dispatches `call_user_func_array()` or `forward_static_call_array()`, named by
/// `function_name` in callback errors; the latter forwards the frame's called class.
pub(in crate::interpreter) fn eval_call_user_func_array_values_as(
    function_name: &str,
    callback: RuntimeCellHandle,
    arg_array: RuntimeCellHandle,
    lexical_scope: Option<&ElephcEvalScope>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let callback_is_object = values.type_tag(callback)? == EVAL_TAG_OBJECT;
    let callback = eval_call_user_func_callback(
        callback,
        function_name,
        lexical_scope,
        context,
        values,
    )?;
    let callback = forward_static_call::eval_forward_called_class(function_name, callback, context, values)?;
    callback.with_values(context, values, |callback, context, values| {
        eval_call_user_func_array_dispatch(
            function_name,
            callback,
            callback_is_object,
            arg_array,
            lexical_scope,
            context,
            values,
        )
    })
}

/// Dispatches a normalized `call_user_func_array` callback with the array's arguments.
fn eval_call_user_func_array_dispatch(
    function_name: &str,
    callback: &EvaluatedCallable,
    callback_is_object: bool,
    arg_array: RuntimeCellHandle,
    lexical_scope: Option<&ElephcEvalScope>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if !values.is_array_like(arg_array)? {
        return Err(EvalStatus::RuntimeFatal);
    }
    with_eval_array_call_arguments(arg_array, context, values, |evaluated_args, context, values| {
        if let EvaluatedCallable::Named { name, .. } = callback {
            if let Some(forbidden) = eval_forbidden_dynamic_scope_builtin(name) {
                if forbidden != "get_defined_vars" || callback_is_object {
                    // php-src parses the parameters before it refuses the dynamic call.
                    eval_check_builtin_arity(forbidden, evaluated_args.len(), context, values)?;
                    return eval_throw_forbidden_dynamic_scope_builtin(forbidden, context, values);
                }
            }
            if name.eq_ignore_ascii_case("get_defined_vars") {
                if let Some(lexical_scope) = lexical_scope {
                    if evaluated_args.iter().any(|arg| arg.name.is_some()) {
                        return Err(EvalStatus::RuntimeFatal);
                    }
                    let evaluated_values =
                        evaluated_args.iter().map(|arg| arg.value).collect::<Vec<_>>();
                    return eval_get_defined_vars_from_scope(
                        &evaluated_values,
                        lexical_scope,
                        values,
                    );
                }
            }
        }
        forward_static_call::eval_in_forwarding_frame(function_name, context, |context| {
            eval_evaluated_callable_with_call_array_args(callback, evaluated_args, context, values)
        })
    })
}

/// Dispatches `call_user_func` with optional lexical scope for special class receivers.
pub(in crate::interpreter) fn eval_call_user_func_with_values_from_scope(
    evaluated_args: Vec<RuntimeCellHandle>,
    lexical_scope: Option<&ElephcEvalScope>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_call_user_func_values_as("call_user_func", evaluated_args, lexical_scope, context, values)
}

/// Dispatches `call_user_func()` or `forward_static_call()`, named by `function_name` in
/// callback errors; the latter forwards the frame's called class.
pub(in crate::interpreter) fn eval_call_user_func_values_as(
    function_name: &str,
    evaluated_args: Vec<RuntimeCellHandle>,
    lexical_scope: Option<&ElephcEvalScope>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let Some((callback, callback_args)) = evaluated_args.split_first() else {
        return Err(EvalStatus::RuntimeFatal);
    };
    let callback_is_object = values.type_tag(*callback)? == EVAL_TAG_OBJECT;
    let callback =
        eval_call_user_func_callback(*callback, function_name, lexical_scope, context, values)?;
    let callback = forward_static_call::eval_forward_called_class(function_name, callback, context, values)?;
    callback.with_values(context, values, |callback, context, values| {
        eval_call_user_func_values_dispatch(
            function_name,
            callback,
            callback_is_object,
            callback_args,
            lexical_scope,
            context,
            values,
        )
    })
}

/// Dispatches a normalized `call_user_func` callback with already evaluated positional values.
fn eval_call_user_func_values_dispatch(
    function_name: &str,
    callback: &EvaluatedCallable,
    callback_is_object: bool,
    callback_args: &[RuntimeCellHandle],
    lexical_scope: Option<&ElephcEvalScope>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if let EvaluatedCallable::Named { name, .. } = callback {
        if let Some(forbidden) = eval_forbidden_dynamic_scope_builtin(name) {
            if forbidden != "get_defined_vars" || callback_is_object {
                // php-src parses the parameters before it refuses the dynamic call.
                eval_check_builtin_arity(forbidden, callback_args.len(), context, values)?;
                return eval_throw_forbidden_dynamic_scope_builtin(forbidden, context, values);
            }
        }
        if name.eq_ignore_ascii_case("get_defined_vars") {
            if let Some(lexical_scope) = lexical_scope {
                return eval_get_defined_vars_from_scope(callback_args, lexical_scope, values);
            }
        }
    }
    forward_static_call::eval_in_forwarding_frame(function_name, context, |context| {
        eval_evaluated_callable_with_call_user_func_values(
            callback,
            callback_args.to_vec(),
            context,
            values,
        )
    })
}

/// Normalizes a `call_user_func*` callback and maps non-invokable objects to PHP's TypeError.
///
/// The resolved callable keeps the owned receiver a callable array's read produced; the caller
/// finishes the dispatch through `ResolvedEvalCallable::with_values()`, which releases it.
fn eval_call_user_func_callback(
    callback: RuntimeCellHandle,
    function_name: &str,
    lexical_scope: Option<&ElephcEvalScope>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<ResolvedEvalCallable, EvalStatus> {
    // A Closure is invocable from anywhere: its access was settled where it was created
    // (`$this->getService(...)` inside the class may target a protected method). Only the
    // array/string spellings are checked against the CALLER's scope; checking a closure too made
    // a compiled `($this->factory)(...)` on an interpreted container's closure throw
    // "cannot access protected method".
    let is_closure_value = values.type_tag(callback)? == EVAL_TAG_CALLABLE
        || (values.type_tag(callback)? == EVAL_TAG_OBJECT
            && values
                .object_identity(callback)
                .is_ok_and(|identity| context.closure_object_target(identity).is_some()));
    match eval_callable_with_optional_scope(callback, context, lexical_scope, values) {
        Ok(callback) => {
            if is_closure_value {
                return Ok(callback);
            }
            if let Err(status) = eval_validate_call_user_func_callback(
                &callback.callable,
                function_name,
                context,
                values,
            ) {
                let _ = callback.release(context, values);
                return Err(status);
            }
            Ok(callback)
        }
        Err(EvalStatus::UnsupportedConstruct) if values.type_tag(callback)? == EVAL_TAG_OBJECT => {
            eval_call_user_func_type_error(
                function_name,
                "no array or string given",
                context,
                values,
            )
        }
        Err(status) => Err(status),
    }
}

/// Normalizes one PHP callback value for eval dynamic callable dispatch.
pub(in crate::interpreter) fn eval_callable(
    callback: RuntimeCellHandle,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<ResolvedEvalCallable, EvalStatus> {
    eval_callable_with_optional_scope(callback, context, None, values)
}

/// Normalizes one PHP callback while retaining the current method scope when available.
pub(in crate::interpreter) fn eval_callable_from_scope(
    callback: RuntimeCellHandle,
    context: &ElephcEvalContext,
    scope: &ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<ResolvedEvalCallable, EvalStatus> {
    eval_callable_with_optional_scope(callback, context, Some(scope), values)
}

/// Releases the owned callable-array receiver of a finished transient dispatch.
///
/// The dispatch result wins: a release failure is reported only when the dispatch succeeded.
pub(in crate::interpreter) fn eval_release_callable_receiver<T>(
    result: Result<T, EvalStatus>,
    receiver: Option<RuntimeCellHandle>,
    values: &mut impl RuntimeValueOps,
) -> Result<T, EvalStatus> {
    let Some(receiver) = receiver.filter(|cell| !cell.is_borrowed()) else {
        return result;
    };
    let released = values.release(receiver);
    match (result, released) {
        (Err(status), _) => Err(status),
        (Ok(_), Err(status)) => Err(status),
        (Ok(value), Ok(())) => Ok(value),
    }
}

/// Normalizes one callback for a non-invoking probe and reports any owned array receiver.
pub(in crate::interpreter) fn eval_callable_for_probe(
    callback: RuntimeCellHandle,
    context: &ElephcEvalContext,
    lexical_scope: Option<&ElephcEvalScope>,
    values: &mut impl RuntimeValueOps,
) -> Result<(EvaluatedCallable, Option<RuntimeCellHandle>), EvalStatus> {
    eval_callable_with_optional_scope_and_array_receiver(
        callback,
        context,
        lexical_scope,
        values,
    )
}

/// Normalizes one PHP callback with optional scope-sensitive special class receivers.
pub(in crate::interpreter) fn eval_callable_with_optional_scope(
    callback: RuntimeCellHandle,
    context: &ElephcEvalContext,
    lexical_scope: Option<&ElephcEvalScope>,
    values: &mut impl RuntimeValueOps,
) -> Result<ResolvedEvalCallable, EvalStatus> {
    eval_callable_with_optional_scope_and_array_receiver(
        callback,
        context,
        lexical_scope,
        values,
    )
    .map(|(callback, owner)| ResolvedEvalCallable::new(callback, owner))
}

/// Normalizes one callback while preserving ownership supplied by an array read.
fn eval_callable_with_optional_scope_and_array_receiver(
    callback: RuntimeCellHandle,
    context: &ElephcEvalContext,
    lexical_scope: Option<&ElephcEvalScope>,
    values: &mut impl RuntimeValueOps,
) -> Result<(EvaluatedCallable, Option<RuntimeCellHandle>), EvalStatus> {
    if let Some(owner) =
        crate::context::pcntl_runtime::begin_callable_use(callback, context)
    {
        let Some(owner_context) = (unsafe { owner.context_ptr().as_ref() }) else {
            return Err(EvalStatus::RuntimeFatal);
        };
        let (callback, array_receiver) = eval_callable_with_optional_scope_and_array_receiver(
            callback,
            owner_context,
            None,
            values,
        )?;
        return Ok((
            EvaluatedCallable::ForeignContext {
                callback: Box::new(callback),
                owner,
            },
            array_receiver,
        ));
    }
    if values.type_tag(callback)? == EVAL_TAG_CALLABLE {
        // A compiled closure reached interpreted code as its descriptor. Its string form names
        // no function this context can find, so `array_map($compiledClosure, ...)` and every
        // other callback builtin refused it; the descriptor is what `$f()` already calls.
        let descriptor = values.raw_value_word(callback)? as usize;
        if unsafe { decode_callable_descriptor(descriptor as *mut std::ffi::c_void) }.is_some() {
            return Ok((EvaluatedCallable::DecodedDescriptor { descriptor }, None));
        }
    }
    if values.type_tag(callback)? == EVAL_TAG_OBJECT {
        if let Some(owner) = eval_foreign_closure_owner(callback, context, values)? {
            let Some(owner_context) = (unsafe { owner.context_ptr().as_ref() }) else {
                return Err(EvalStatus::RuntimeFatal);
            };
            let callback = eval_object_callable(callback, owner_context, values)?;
            return Ok((
                EvaluatedCallable::ForeignContext {
                    callback: Box::new(callback),
                    owner,
                },
                None,
            ));
        }
        return eval_object_callable(callback, context, values).map(|callback| (callback, None));
    }
    if values.type_tag(callback)? == EVAL_TAG_CALLABLE {
        let signature = values
            .native_callable_signature(callback)?
            .ok_or(EvalStatus::UnsupportedConstruct)?;
        return Ok((EvaluatedCallable::NativeDescriptor {
            callback,
            display_name: signature.display_name,
        }, None));
    }
    if values.is_array_like(callback)? {
        return eval_array_callable_with_receiver_owner(callback, context, lexical_scope, values);
    }
    eval_string_callable(callback, context, lexical_scope, values)
        .map(|callback| (callback, None))
}

/// Returns a lease on the eval context that owns a `Closure` object this context does not know.
///
/// A closure created while one compiled frame's context ran is registered there only. Symfony's
/// FrameworkBundle `Router` stores `$parameters->get(...)` while the container builds it, and a
/// cache warmer running under another context later calls `($this->paramFetcher)(...)`: the
/// object then looked like its `stdClass` carrier and failed as "not callable".
pub(in crate::interpreter) fn eval_foreign_closure_owner(
    callback: RuntimeCellHandle,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<crate::context::pcntl_runtime::EvalPcntlContextLease>, EvalStatus> {
    let Ok(identity) = values.object_identity(callback) else {
        return Ok(None);
    };
    if context.closure_object_target(identity).is_some() {
        return Ok(None);
    }
    let Some(owner) = crate::ffi::dynamic_destructors::dynamic_object_owner_context(identity) else {
        return Ok(None);
    };
    if std::ptr::eq(owner as *const ElephcEvalContext, context as *const ElephcEvalContext) {
        return Ok(None);
    }
    let Some(owner_context) = (unsafe { owner.as_ref() }) else {
        return Ok(None);
    };
    if owner_context.closure_object_target(identity).is_none() {
        return Ok(None);
    }
    Ok(crate::context::pcntl_runtime::begin_foreign_context_use(owner))
}

/// Runs `run` with BOTH the interpreter and the runtime hooks on a foreign closure's owner context.
///
/// Switching only `context` left `values` bound to the caller's context, and every hook that
/// reads the class scope answered for the caller. Constructing an exception inside such a closure
/// could not write the protected `Exception::$file`, the `new` failed, and the `throw` surfaced as
/// "unsupported Throw statement". Laravel's `$request->validate()` is a macro closure registered by
/// a service provider and invoked from a controller, so a failed validation killed the worker
/// instead of answering 422.
///
/// A Throwable escaping the closure is parked on the OWNER's pending-throw slot, while the
/// caller's `try` consults its own; it moves back here, or nothing would ever catch it.
pub(in crate::interpreter) fn with_foreign_owner_context<V: RuntimeValueOps, R>(
    owner: &crate::context::pcntl_runtime::EvalPcntlContextLease,
    caller: &mut ElephcEvalContext,
    values: &mut V,
    run: impl FnOnce(&mut ElephcEvalContext, &mut V) -> Result<R, EvalStatus>,
) -> Result<R, EvalStatus> {
    let Some(owner_context) = (unsafe { owner.context_ptr().as_mut() }) else {
        return Err(EvalStatus::RuntimeFatal);
    };
    let previous = values.rebind_context(owner_context as *const ElephcEvalContext);
    let result = run(owner_context, values);
    values.rebind_context(previous);
    if matches!(result, Err(EvalStatus::UncaughtThrowable)) {
        if let Some(thrown) = owner_context.take_pending_throw() {
            caller.set_pending_throw(thrown);
        }
    }
    result
}

/// Normalizes one invokable eval object for dynamic callable dispatch.
pub(in crate::interpreter) fn eval_object_callable(
    callback: RuntimeCellHandle,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<EvaluatedCallable, EvalStatus> {
    let identity = values.object_identity(callback)?;
    if let Some(target) = context.closure_object_target(identity) {
        return Ok(eval_closure_object_target_callable(target));
    }
    #[cfg(not(test))]
    if let Some(owner_pointer) = crate::ffi::dynamic_destructors::dynamic_object_owner_context(identity) {
        if !std::ptr::eq(owner_pointer, context as *const ElephcEvalContext) {
            if let Some(owner_context) = unsafe { owner_pointer.as_ref() }
                .filter(|owner| owner.abi_version() == crate::abi::ABI_VERSION)
            {
                if let Some(target) = owner_context.closure_object_target(identity) {
                    return Ok(EvaluatedCallable::ForeignContext {
                        callback: Box::new(eval_closure_object_target_callable(target)),
                        owner: crate::context::pcntl_runtime::EvalPcntlContextLease::for_live_dynamic_object(owner_pointer),
                    });
                }
            }
        }
    }
    let Some(class) = context.dynamic_object_class(identity) else {
        let class_name = runtime_object_class_name(callback, values)?;
        let Some((_, _, is_static, is_abstract)) =
            eval_aot_method_dispatch_metadata_in_hierarchy(
                &class_name,
                "__invoke",
                context,
                values,
            )?
        else {
            return Err(EvalStatus::UnsupportedConstruct);
        };
        if is_static || is_abstract {
            return Err(EvalStatus::UnsupportedConstruct);
        }
        return Ok(EvaluatedCallable::InvokableObject { object: callback });
    };
    let Some((_, method)) = context.class_method(class.name(), "__invoke") else {
        if eval_dynamic_class_native_invokable_method_class(class.name(), context, values)?
            .is_some()
        {
            return Ok(EvaluatedCallable::InvokableObject { object: callback });
        }
        return Err(EvalStatus::UnsupportedConstruct);
    };
    if method.is_static() || method.is_abstract() {
        return Err(EvalStatus::UnsupportedConstruct);
    }
    Ok(EvaluatedCallable::InvokableObject { object: callback })
}

/// Converts a PHP-visible eval `Closure` object target into the shared callback enum.
fn eval_closure_object_target_callable(target: &EvalClosureObjectTarget) -> EvaluatedCallable {
    match target {
        EvalClosureObjectTarget::ForeignContext { target, owner } => {
            EvaluatedCallable::ForeignContext {
                callback: Box::new(eval_closure_object_target_callable(target)),
                owner: owner.clone(),
            }
        }
        EvalClosureObjectTarget::NativeDescriptor { callback, display_name } => {
            EvaluatedCallable::NativeDescriptor {
                callback: *callback,
                display_name: display_name.clone(),
            }
        }
        EvalClosureObjectTarget::Named(name) => EvaluatedCallable::Named {
            name: name.clone(),
            display_name: name.clone(),
        },
        EvalClosureObjectTarget::BoundNamed {
            name,
            bound_this,
            bound_scope,
        } => EvaluatedCallable::BoundClosure {
            name: name.clone(),
            bound_this: *bound_this,
            bound_scope: bound_scope.clone(),
        },
        EvalClosureObjectTarget::InvokableObject { object } => EvaluatedCallable::InvokableObject {
            object: *object,
        },
        EvalClosureObjectTarget::ObjectMethod {
            object,
            method,
            called_class,
            native_class,
            bridge_scope,
        } => EvaluatedCallable::ObjectMethod {
            object: *object,
            method: method.clone(),
            called_class: called_class.clone(),
            native_class: native_class.clone(),
            bridge_scope: bridge_scope.clone(),
        },
        EvalClosureObjectTarget::StaticMethod {
            class_name,
            method,
            called_class,
            native_class,
            bridge_scope,
        } => EvaluatedCallable::StaticMethod {
            class_name: class_name.clone(),
            method: method.clone(),
            called_class: called_class.clone(),
            native_class: native_class.clone(),
            bridge_scope: bridge_scope.clone(),
        },
    }
}

/// Normalizes a callable array and identifies the owned object extracted for dispatch.
fn eval_array_callable_with_receiver_owner(
    callback: RuntimeCellHandle,
    context: &ElephcEvalContext,
    lexical_scope: Option<&ElephcEvalScope>,
    values: &mut impl RuntimeValueOps,
) -> Result<(EvaluatedCallable, Option<RuntimeCellHandle>), EvalStatus> {
    if values.array_len(callback)? != 2 {
        return Err(EvalStatus::RuntimeFatal);
    }
    let mut temporaries = Vec::with_capacity(4);
    let result = (|| {
        let zero = values.int(0)?;
        temporaries.push(zero);
        let one = values.int(1)?;
        temporaries.push(one);
        let receiver = values.array_get(callback, zero)?;
        temporaries.push(receiver);
        let method = values.array_get(callback, one)?;
        temporaries.push(method);
        let method =
            String::from_utf8(values.string_bytes(method)?).map_err(|_| EvalStatus::RuntimeFatal)?;
        match values.type_tag(receiver)? {
            EVAL_TAG_OBJECT => {
                let native_dispatch = context
                    .eval_object_callable_native_dispatch(callback, receiver, &method)
                    .map(|(native_class, bridge_scope, called_class)| {
                        (
                            native_class.to_string(),
                            bridge_scope.to_string(),
                            called_class.to_string(),
                        )
                    });
                let (native_class, bridge_scope, called_class) = native_dispatch
                    .map(|(native_class, bridge_scope, called_class)| {
                        (Some(native_class), Some(bridge_scope), Some(called_class))
                    })
                    .unwrap_or((None, None, None));
                Ok(EvaluatedCallable::ObjectMethod {
                    object: receiver,
                    method,
                    called_class,
                    native_class,
                    bridge_scope,
                })
            }
            EVAL_TAG_STRING => {
                let class_name = String::from_utf8(values.string_bytes(receiver)?)
                    .map_err(|_| EvalStatus::RuntimeFatal)?;
                if let Some(callable) = eval_special_class_array_callable(
                    &class_name,
                    &method,
                    lexical_scope,
                    context,
                    values,
                )? {
                    return Ok(callable);
                }
                let called_class = context
                    .eval_static_callable_called_class(callback, &class_name, &method)
                    .map(str::to_string);
                let native_dispatch = context
                    .eval_static_callable_native_dispatch(callback, &class_name, &method)
                    .map(|(native_class, bridge_scope)| {
                        (native_class.to_string(), bridge_scope.to_string())
                    });
                let (native_class, bridge_scope) = native_dispatch
                    .map(|(native_class, bridge_scope)| (Some(native_class), Some(bridge_scope)))
                    .unwrap_or((None, None));
                Ok(EvaluatedCallable::StaticMethod {
                    class_name,
                    method,
                    called_class,
                    native_class,
                    bridge_scope,
                })
            }
            other => {
                note_eval_runtime_failure(
                    format!(
                        "callable array receiver is neither an object nor a class name (runtime tag {other})"
                    ),
                    context,
                );
                Err(EvalStatus::UnsupportedConstruct)
            }
        }
    })();
    // Only an object-method result transfers the array read's receiver owner.
    // Special class strings resolve to a borrowed $this, not the temporary string cell.
    let receiver = match &result {
        Ok(EvaluatedCallable::ObjectMethod { object, .. })
            if !object.is_borrowed() && temporaries.contains(object) =>
        {
            Some(*object)
        }
        _ => None,
    };
    let mut cleanup = Ok(());
    for temporary in temporaries {
        if Some(temporary) != receiver {
            let released = values.release(temporary);
            if cleanup.is_ok() { cleanup = released; }
        }
    }
    match (result, cleanup) {
        (Err(status), _) => Err(status),
        (Ok(_), Err(status)) => {
            if let Some(receiver) = receiver.filter(|cell| !cell.is_borrowed()) {
                let _ = values.release(receiver);
            }
            Err(status)
        }
        (Ok(callable), Ok(())) => Ok((callable, receiver)),
    }
}

/// Resolves deprecated `self`/`static`/`parent` callable arrays inside method scope.
fn eval_special_class_array_callable(
    class_name: &str,
    method: &str,
    lexical_scope: Option<&ElephcEvalScope>,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<EvaluatedCallable>, EvalStatus> {
    if !eval_callable_array_receiver_is_special_class_name(class_name) {
        return Ok(None);
    }
    let Some(scope) = lexical_scope else {
        return Ok(None);
    };
    let receiver = resolve_eval_static_method_receiver(class_name, context)?;
    let use_instance_receiver =
        !eval_special_class_array_static_method_exists(&receiver.dispatch_class, method, context, values)?;
    if use_instance_receiver {
        if let Some(object) =
            eval_static_syntax_instance_receiver(&receiver.dispatch_class, Some(scope), context, values)?
        {
            return Ok(Some(EvaluatedCallable::ObjectMethod {
                object,
                method: method.to_string(),
                called_class: Some(receiver.called_class),
                native_class: None,
                bridge_scope: None,
            }));
        }
    }
    Ok(Some(EvaluatedCallable::StaticMethod {
        class_name: receiver.dispatch_class,
        method: method.to_string(),
        called_class: Some(receiver.called_class),
        native_class: None,
        bridge_scope: None,
    }))
}

/// Returns whether a callable-array receiver is PHP's deprecated special class string.
fn eval_callable_array_receiver_is_special_class_name(class_name: &str) -> bool {
    matches!(
        class_name.trim_start_matches('\\').to_ascii_lowercase().as_str(),
        "self" | "static" | "parent"
    )
}

/// Returns whether a special class callable array names a real static method.
fn eval_special_class_array_static_method_exists(
    class_name: &str,
    method: &str,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    if let Some((_, method)) = eval_dynamic_static_method_for_call(class_name, method, context) {
        return Ok(method.is_static());
    }
    let native_class = if context.has_class(class_name) {
        let Some(parent) = context.class_native_parent_name(class_name) else {
            return Ok(false);
        };
        parent
    } else if context.has_interface(class_name)
        || context.has_trait(class_name)
        || context.has_enum(class_name)
    {
        return Ok(false);
    } else {
        class_name.to_string()
    };
    Ok(eval_aot_method_dispatch_metadata_in_hierarchy(&native_class, method, context, values)?
        .is_some_and(|(_, _, is_static, _)| is_static))
}

/// Normalizes one string callback name for eval dynamic callable dispatch.
/// Uses method lexical scope only for PHP APIs that resolve deprecated `self::`,
/// `static::`, and `parent::` string callbacks through the current method.
pub(in crate::interpreter) fn eval_string_callable(
    callback: RuntimeCellHandle,
    context: &ElephcEvalContext,
    lexical_scope: Option<&ElephcEvalScope>,
    values: &mut impl RuntimeValueOps,
) -> Result<EvaluatedCallable, EvalStatus> {
    let callback = values.string_bytes(callback)?;
    let callback = String::from_utf8(callback).map_err(|_| EvalStatus::RuntimeFatal)?;
    if let Some((class_name, method)) = callback.split_once("::") {
        if class_name.is_empty() || method.is_empty() {
            return Err(EvalStatus::RuntimeFatal);
        }
        if let Some(callable) = eval_special_class_array_callable(
            class_name,
            method,
            lexical_scope,
            context,
            values,
        )? {
            return Ok(callable);
        }
        return Ok(EvaluatedCallable::StaticMethod {
            class_name: class_name.trim_start_matches('\\').to_string(),
            method: method.to_string(),
            called_class: None,
            native_class: None,
            bridge_scope: None,
        });
    }
    let display_name = callback.trim_start_matches('\\').to_string();
    Ok(EvaluatedCallable::Named {
        name: display_name.to_ascii_lowercase(),
        display_name,
    })
}


/// Probes the owned-argument builtin fast path without retaining an array receiver read.
pub(in crate::interpreter) fn eval_owned_argument_callback_name(
    callback: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    lexical_scope: Option<&ElephcEvalScope>,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<String>, EvalStatus> {
    let Ok(resolved) = eval_callable_with_optional_scope(callback, context, lexical_scope, values) else {
        return Ok(None);
    };
    let name = match &resolved.callable {
        EvaluatedCallable::Named { name, .. } if eval_builtin_uses_owned_arguments(name) => Some(name.clone()),
        _ => None,
    };
    resolved.release(context, values)?;
    Ok(name)
}
