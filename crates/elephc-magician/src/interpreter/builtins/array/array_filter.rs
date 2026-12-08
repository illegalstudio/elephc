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
    match args {
        [array] => {
            let array = eval_expr(array, context, scope, values)?;
            eval_array_filter_result_from_scope(array, None, None, Some(scope), context, values)
        }
        [array, callback] => {
            let array = eval_expr(array, context, scope, values)?;
            let callback = eval_expr(callback, context, scope, values)?;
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
            let callback = eval_expr(callback, context, scope, values)?;
            let mode = eval_expr(mode, context, scope, values)?;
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
    // Every caller has already evaluated its whole operand list, which is where php puts
    // the type check too, so this one site serves the direct and evaluated paths alike.
    super::array_arg_check::eval_check_array_args("array_filter", &[array], context, values)?;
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
        for position in 0..len {
            let key = values.array_iter_key(array, position)?;
            let value = values.array_get(array, key)?;
            let keep = if let Some(callback) = callback.as_ref() {
                let args = eval_array_filter_callback_args(mode, key, value)?;
                let result = eval_evaluated_callable_with_values(callback, args, context, values)?;
                values.truthy(result)?
            } else {
                values.truthy(value)?
            };
            if keep {
                result = values.array_set(result, key, value)?;
            }
        }
        Ok(result)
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
