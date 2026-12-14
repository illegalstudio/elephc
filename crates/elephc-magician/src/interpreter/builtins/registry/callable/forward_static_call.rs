//! Purpose:
//! Applies the late static binding of `forward_static_call()` and
//! `forward_static_call_array()` to a callback `call_user_func()` already resolved.
//!
//! Called from:
//! - `super::eval_call_user_func_values_as()` and `super::eval_call_user_func_array_values_as()`.
//!
//! Key details:
//! - php-src (`ZEND_FUNCTION(forward_static_call)`) keeps the callback as `call_user_func()`
//!   resolved it and only replaces its called class with the calling frame's, when that class
//!   is the callback's class or one of its descendants.
//! - `forward_static_call()` refuses a frame without a class scope once the callback passed
//!   validation; `forward_static_call_array()` has no such check.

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

/// Returns whether class `source` is class `target` or one of its descendants, for eval and
/// generated classes alike (`is_a($source, $target, true)`).
fn eval_class_name_is_a(
    source: &str,
    target: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    let mut operands = Vec::with_capacity(3);
    let result = (|| {
        operands.push(values.string(source)?);
        operands.push(values.string(target)?);
        operands.push(values.bool_value(true)?);
        let relation = eval_is_a_relation_result("is_a", &operands, context, values)?;
        let is_a = values.truthy(relation);
        values.release(relation)?;
        is_a
    })();
    for operand in operands {
        values.release(operand)?;
    }
    result
}
