//! Purpose:
//! Declarative eval registry entry for `array_filter`.
//!
//! Called from:
//! - `crate::interpreter::builtins::array`.
//!
//! Key details:
//! - Runtime behavior stays delegated to the non-mutating array hook.

use super::super::super::*;

eval_builtin! {
    contract: "array_filter",
    area: Array,
    direct: Array,
    values: Array,
}
/// Dispatches direct eval calls for the `array_filter` array builtin.
pub(in crate::interpreter) fn eval_array_filter_declared_call(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_builtin_array_filter(args, context, scope, values)
}

/// Dispatches evaluated-argument eval calls for the `array_filter` array builtin.
pub(in crate::interpreter) fn eval_array_filter_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    lexical_scope: Option<&ElephcEvalScope>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match evaluated_args {
        [array] => eval_array_filter_result_from_scope(*array, None, None, lexical_scope, context, values),
        [array, callback] => eval_array_filter_result_from_scope(
            *array,
            Some(*callback),
            None,
            lexical_scope,
            context,
            values,
        ),
        [array, callback, mode] => eval_array_filter_result_from_scope(
            *array,
            Some(*callback),
            Some(*mode),
            lexical_scope,
            context,
            values,
        ),
        _ => Err(EvalStatus::RuntimeFatal),
    }
}

/// Evaluates PHP `array_filter()` for null and callable filtering modes.
pub(in crate::interpreter) fn eval_builtin_array_filter(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    // The evaluated argument handles are owned by this dispatcher (borrow-marked
    // reads no-op on release) and are retired once the call no longer needs them.
    let mut evaluated = Vec::new();
    let built: Result<RuntimeCellHandle, EvalStatus> = (|| {
        match args {
            [array] => {
                let array = eval_expr(array, context, scope, values)?;
                evaluated.push(array);
                eval_array_filter_result_from_scope(array, None, None, Some(scope), context, values)
            }
            [array, callback] => {
                let array = eval_expr(array, context, scope, values)?;
                evaluated.push(array);
                let callback = eval_expr(callback, context, scope, values)?;
                evaluated.push(callback);
                eval_array_filter_result_from_scope(
                    array,
                    Some(callback),
                    None,
                    Some(scope),
                    context,
                    values,
                )
            }
            [array, callback, mode] => {
                let array = eval_expr(array, context, scope, values)?;
                evaluated.push(array);
                let callback = eval_expr(callback, context, scope, values)?;
                evaluated.push(callback);
                let mode = eval_expr(mode, context, scope, values)?;
                evaluated.push(mode);
                eval_array_filter_result_from_scope(
                    array,
                    Some(callback),
                    Some(mode),
                    Some(scope),
                    context,
                    values,
                )
            }
            _ => Err(EvalStatus::RuntimeFatal),
        }
    })();
    let mut cleanup = Ok(());
    for handle in evaluated {
        let released = release_expr_result(handle, context, values);
        if cleanup.is_ok() {
            cleanup = released;
        }
    }
    built.and_then(|result| cleanup.map(|()| result))
}

/// Filters eval array entries with optional lexical scope for callback names.
fn eval_array_filter_result_from_scope(
    array: RuntimeCellHandle,
    callback: Option<RuntimeCellHandle>,
    mode: Option<RuntimeCellHandle>,
    lexical_scope: Option<&ElephcEvalScope>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let callback = match callback {
        Some(callback) if !values.is_null(callback)? => {
            Some(eval_callable_with_optional_scope(
                callback,
                context,
                lexical_scope,
                values,
            )?)
        }
        _ => None,
    };
    with_optional_evaluated_callable(callback, context, values, |callback, context, values| {
        let mode = match mode {
            Some(mode) => eval_array_filter_mode_value(mode, context, values)?,
            None => EVAL_ARRAY_FILTER_USE_VALUE,
        };

        let len = values.array_len(array)?;
        let mut result = values.assoc_new(len)?;
        // Every loop temporary — the iteration key, the element read and the
        // callback result — is an owned handle. array_set borrows key and value
        // while storage retains its own value ref, and the callable invocation
        // borrows its arguments, so all of them are retired after the loop on
        // every path.
        let mut operands = Vec::new();
        let built: Result<(), EvalStatus> = (|| {
            for position in 0..len {
                let key = values.array_iter_key(array, position)?;
                operands.push(key);
                let value = values.array_get(array, key)?;
                operands.push(value);
                let keep = if let Some(callback) = callback.as_ref() {
                    let args = eval_array_filter_callback_args(mode, key, value)?;
                    let call = eval_evaluated_callable_with_values(callback, args, context, values)?;
                    operands.push(call);
                    values.truthy(call)?
                } else {
                    values.truthy(value)?
                };
                if keep {
                    result = values.array_set(result, key, value)?;
                }
            }
            Ok(())
        })();
        let mut cleanup = Ok(());
        for operand in operands {
            let released = release_expr_result(operand, context, values);
            if cleanup.is_ok() {
                cleanup = released;
            }
        }
        match (built, cleanup) {
            (Ok(()), Ok(())) => Ok(result),
            (Err(status), _) | (Ok(()), Err(status)) => {
                let _ = eval_release_value(context, values, result);
                Err(status)
            }
        }
    })
}

/// Normalizes legacy modes and raises a catchable ValueError for invalid PHP 8.6 modes.
pub(in crate::interpreter) fn eval_array_filter_mode_value(
    mode: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<i64, EvalStatus> {
    let mode = eval_int_value(mode, values)?;
    match mode {
        EVAL_ARRAY_FILTER_USE_VALUE | EVAL_ARRAY_FILTER_USE_BOTH | EVAL_ARRAY_FILTER_USE_KEY => {
            Ok(mode)
        }
        _ if crate::eval_php_profile::eval_php_version_id() < 80600 => Ok(EVAL_ARRAY_FILTER_USE_VALUE),
        _ => eval_throw_builtin_value_error(
            "array_filter(): Argument #3 ($mode) must be one of ARRAY_FILTER_USE_VALUE, ARRAY_FILTER_USE_KEY, or ARRAY_FILTER_USE_BOTH",
            context,
            values,
        ),
    }
}

/// Builds the callback argument list for one `array_filter()` entry.
pub(in crate::interpreter) fn eval_array_filter_callback_args(
    mode: i64,
    key: RuntimeCellHandle,
    value: RuntimeCellHandle,
) -> Result<Vec<RuntimeCellHandle>, EvalStatus> {
    match mode {
        EVAL_ARRAY_FILTER_USE_VALUE => Ok(vec![value]),
        EVAL_ARRAY_FILTER_USE_BOTH => Ok(vec![value, key]),
        EVAL_ARRAY_FILTER_USE_KEY => Ok(vec![key]),
        _ => Err(EvalStatus::RuntimeFatal),
    }
}
