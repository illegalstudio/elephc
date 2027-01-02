//! Purpose:
//! Declarative eval registry entry for `array_map`.
//!
//! Called from:
//! - `crate::interpreter::builtins::array`.
//!
//! Key details:
//! - Runtime behavior stays delegated to the non-mutating array hook.

use super::super::super::*;

eval_builtin! {
    contract: "array_map",
    area: Array,
    direct: Array,
    values: Array,
}
/// Dispatches direct eval calls for the `array_map` array builtin.
pub(in crate::interpreter) fn eval_array_map_declared_call(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_builtin_array_map(args, context, scope, values)
}

/// Dispatches evaluated-argument eval calls for the `array_map` array builtin.
pub(in crate::interpreter) fn eval_array_map_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    lexical_scope: Option<&ElephcEvalScope>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let Some((callback, arrays)) = evaluated_args.split_first() else { return Err(EvalStatus::RuntimeFatal); };
    eval_array_map_result_from_scope(*callback, arrays, lexical_scope, context, values)
}

/// Evaluates PHP `array_map()` for one or more arrays and an optional callback.
pub(in crate::interpreter) fn eval_builtin_array_map(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let Some((callback, arrays)) = args.split_first() else {
        return Err(EvalStatus::RuntimeFatal);
    };
    // The evaluated argument handles are owned by this dispatcher (borrow-marked
    // reads no-op on release) and are retired once the call no longer needs them.
    let callback = eval_expr(callback, context, scope, values)?;
    let mut evaluated_arrays = Vec::with_capacity(arrays.len());
    for array in arrays {
        evaluated_arrays.push(eval_expr(array, context, scope, values)?);
    }
    let result = eval_array_map_result_from_scope(callback, &evaluated_arrays, Some(scope), context, values);
    let mut cleanup = release_expr_result(callback, context, values);
    for array in evaluated_arrays {
        let released = release_expr_result(array, context, values);
        if cleanup.is_ok() {
            cleanup = released;
        }
    }
    result.and_then(|result| cleanup.map(|()| result))
}

/// Maps one or more eval arrays with optional lexical scope for callback names.
fn eval_array_map_result_from_scope(
    callback: RuntimeCellHandle,
    arrays: &[RuntimeCellHandle],
    lexical_scope: Option<&ElephcEvalScope>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [array] = arrays else {
        return eval_array_map_variadic_result_from_scope(
            callback,
            arrays,
            lexical_scope,
            context,
            values,
        );
    };
    let callback = if values.is_null(callback)? {
        None
    } else {
        Some(eval_callable_with_optional_scope(
            callback,
            context,
            lexical_scope,
            values,
        )?)
    };
    with_optional_evaluated_callable(callback, context, values, |callback, context, values| {
        let len = values.array_len(*array)?;
        let mut result = values.assoc_new(len)?;
        // Every loop temporary — the iteration key, the element read and the
        // callback result — is an owned handle. array_set borrows key and value
        // while storage retains its own value ref, and the callable invocation
        // borrows its arguments, so all of them are retired after the loop on
        // every path. Without a callback the mapped value IS the element read,
        // already owned by the operand list and retired exactly once there.
        let mut operands = Vec::new();
        let built: Result<(), EvalStatus> = (|| {
            for position in 0..len {
                let key = values.array_iter_key(*array, position)?;
                operands.push(key);
                let value = values.array_get(*array, key)?;
                operands.push(value);
                let mapped = if let Some(callback) = callback.as_ref() {
                    let mapped = eval_evaluated_callable_with_values(callback, vec![value], context, values)?;
                    operands.push(mapped);
                    mapped
                } else {
                    value
                };
                result = values.array_set(result, key, mapped)?;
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

/// Maps multiple eval arrays with optional lexical scope for callback names.
fn eval_array_map_variadic_result_from_scope(
    callback: RuntimeCellHandle,
    arrays: &[RuntimeCellHandle],
    lexical_scope: Option<&ElephcEvalScope>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if arrays.is_empty() {
        return Err(EvalStatus::RuntimeFatal);
    }
    let callback = if values.is_null(callback)? {
        None
    } else {
        Some(eval_callable_with_optional_scope(
            callback,
            context,
            lexical_scope,
            values,
        )?)
    };
    with_optional_evaluated_callable(callback, context, values, |callback, context, values| {
        let mut lengths = Vec::with_capacity(arrays.len());
        let mut max_len = 0;
        for array in arrays {
            let len = values.array_len(*array)?;
            max_len = max_len.max(len);
            lengths.push(len);
        }

        let mut result = values.array_new(max_len)?;
        // Iteration keys are always-owned temporaries. Row values are retired
        // either here (callback branch: the invocation borrows its arguments) or
        // inside eval_array_map_zipped_row (null-callback branch: it consumes the
        // row), so each value is released exactly once.
        let mut operands = Vec::new();
        let built: Result<(), EvalStatus> = (|| {
            for position in 0..max_len {
                let mut callback_args = Vec::with_capacity(arrays.len());
                for (array, len) in arrays.iter().zip(lengths.iter()) {
                    let value = if position < *len {
                        let key = values.array_iter_key(*array, position)?;
                        operands.push(key);
                        values.array_get(*array, key)?
                    } else {
                        values.null()?
                    };
                    callback_args.push(value);
                }
                let mapped = if let Some(callback) = callback.as_ref() {
                    operands.extend(callback_args.iter().copied());
                    let mapped = eval_evaluated_callable_with_values(callback, callback_args, context, values)?;
                    operands.push(mapped);
                    mapped
                } else {
                    let row = eval_array_map_zipped_row(callback_args, context, values)?;
                    operands.push(row);
                    row
                };
                let key = values.int(i64::try_from(position).map_err(|_| EvalStatus::RuntimeFatal)?)?;
                operands.push(key);
                result = values.array_set(result, key, mapped)?;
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

/// Builds one row for `array_map(null, $a, $b, ...)`.
///
/// Consumes the row values: array_set borrows key and value while storage
/// retains its own value ref, so each moved-in value and its fresh key are
/// retired right after insertion, on every path.
pub(in crate::interpreter) fn eval_array_map_zipped_row(
    values_row: Vec<RuntimeCellHandle>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let mut row = values.array_new(values_row.len())?;
    let mut operands = Vec::with_capacity(values_row.len() * 2);
    let built: Result<(), EvalStatus> = (|| {
        for (index, value) in values_row.into_iter().enumerate() {
            operands.push(value);
            let key = values.int(i64::try_from(index).map_err(|_| EvalStatus::RuntimeFatal)?)?;
            operands.push(key);
            row = values.array_set(row, key, value)?;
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
        (Ok(()), Ok(())) => Ok(row),
        (Err(status), _) | (Ok(()), Err(status)) => {
            let _ = eval_release_value(context, values, row);
            Err(status)
        }
    }
}
