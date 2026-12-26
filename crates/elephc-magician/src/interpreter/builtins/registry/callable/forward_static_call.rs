//! Purpose:
//! Applies the late static binding of `forward_static_call()` and
//! `forward_static_call_array()` to a callback `call_user_func()` already resolved.
//!
//! Called from:
//! - `super::eval_call_user_func_values_as()`, `super::eval_call_user_func_array_values_as()`
//!   and `super::call_user_func::eval_call_user_func_with_call_args_from_scope()`.
//!
//! Key details:
//! - php-src (`ZEND_FUNCTION(forward_static_call)`) keeps the callback as `call_user_func()`
//!   resolved it and only replaces its called class with the calling frame's, when that class
//!   is the callback's class or one of its descendants.
//! - An object callback naming a static method (`[$object, 'm']`) runs as that method of the
//!   object's runtime class, so it forwards like `[ClassName, 'm']` does; an instance method
//!   keeps its object and its class.
//! - `forward_static_call()` refuses a frame without a class scope once the callback passed
//!   validation; `forward_static_call_array()` has no such check.
//! - php-src calls the callback from the internal function's frame, which is never strict, so
//!   its parameters bind coercively even in a fragment that declared `strict_types=1`
//!   (`eval_in_forwarding_frame`); `call_user_func()` forwards the caller's mode instead.

use super::*;

/// Returns `callback` running with the frame's called class when `function_name` is
/// `forward_static_call()` or `forward_static_call_array()`; other names pass it through.
pub(super) fn eval_forward_called_class(
    function_name: &str,
    mut callback: ResolvedEvalCallable,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<ResolvedEvalCallable, EvalStatus> {
    if !matches!(function_name, "forward_static_call" | "forward_static_call_array") {
        return Ok(callback);
    }
    if function_name == "forward_static_call" && context.current_class_scope().is_none() {
        let _ = callback.release(context, values);
        return eval_throw_error(
            "Cannot call forward_static_call() when no class scope is active",
            context,
            values,
        );
    }
    let Some(frame_class) = context
        .current_called_class_scope()
        .or_else(|| context.current_class_scope())
        .map(str::to_string)
    else {
        return Ok(callback);
    };
    if let EvaluatedCallable::ObjectMethod { object, method, called_class, native_class, bridge_scope } =
        &callback.callable
    {
        match eval_object_static_method_class(*object, method, native_class.as_deref(), context, values) {
            Ok(Some(class_name)) => {
                callback.callable = EvaluatedCallable::StaticMethod {
                    class_name,
                    method: method.clone(),
                    called_class: called_class.clone(),
                    native_class: native_class.clone(),
                    bridge_scope: bridge_scope.clone(),
                };
            }
            Ok(None) => {}
            Err(status) => {
                let _ = callback.release(context, values);
                return Err(status);
            }
        }
    }
    if let EvaluatedCallable::StaticMethod { class_name, called_class, .. } = &mut callback.callable {
        match eval_class_name_is_a(&frame_class, class_name, context, values) {
            Ok(true) => *called_class = Some(frame_class),
            Ok(false) => {}
            Err(status) => {
                let _ = callback.release(context, values);
                return Err(status);
            }
        }
    }
    Ok(callback)
}

/// Returns the runtime class of an object-method callback when its method is static, `None` for
/// an instance method. `native_class` is the AOT class that implements an AOT method.
fn eval_object_static_method_class(
    object: RuntimeCellHandle,
    method: &str,
    native_class: Option<&str>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<String>, EvalStatus> {
    // An object of an eval-declared class names its class through the eval context.
    let class_name = eval_get_class_result(object, context, values)?;
    let bytes = crate::runtime_hooks::owner_frames::with_consumed_runtime_cell(
        class_name, values, |values, cell| values.string_bytes(cell), |values, cell| values.release(cell),
    )?;
    let class_name = String::from_utf8(bytes).map_err(|_| EvalStatus::RuntimeFatal)?;
    let is_static = match native_class {
        None => context
            .class_method(&class_name, method)
            .is_some_and(|(_, method)| method.is_static()),
        Some(native_class) => {
            eval_aot_method_dispatch_metadata_in_hierarchy(native_class, method, context, values)?
                .is_some_and(|(_, _, is_static, _)| is_static)
        }
    };
    Ok(is_static.then_some(class_name))
}

/// Returns whether class `source` is class `target` or one of its descendants, for eval and
/// generated classes alike (`is_a($source, $target, true)`).
pub(in crate::interpreter) fn eval_class_name_is_a(
    source: &str,
    target: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    crate::interpreter::builtins::collection_builder::with_collection_cells(values, |values, owners| {
        let source = owners.stage(values.string(source)?);
        let target = owners.stage(values.string(target)?);
        let allow_string = owners.stage(values.bool_value(true)?);
        let operands = [source.borrowed(), target.borrowed(), allow_string.borrowed()];
        let relation = eval_is_a_relation_result("is_a", &operands, context, values)?;
        crate::interpreter::operands::consume_eval_truthiness(relation, values)
    })
}

/// Runs `invoke` in the frame php-src calls the callback of `function_name` from.
///
/// `forward_static_call()` and `forward_static_call_array()` call it from their internal frame,
/// which is never strict, so its parameters bind coercively; the callee's body then runs in its
/// own mode. Any other name keeps the calling fragment's mode, which `call_user_func*()`
/// forwards to its callback.
pub(super) fn eval_in_forwarding_frame<T>(
    function_name: &str,
    context: &mut ElephcEvalContext,
    invoke: impl FnOnce(&mut ElephcEvalContext) -> T,
) -> T {
    if !matches!(function_name, "forward_static_call" | "forward_static_call_array") {
        return invoke(context);
    }
    let caller_strict_types = context.strict_types();
    context.set_strict_types(false);
    let result = invoke(context);
    context.set_strict_types(caller_strict_types);
    result
}
