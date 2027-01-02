//! Purpose:
//! Declarative eval registry entry for `array_combine`.
//!
//! Called from:
//! - `crate::interpreter::builtins::array`.
//!
//! Key details:
//! - Runtime behavior stays delegated to the non-mutating array hook.
//! - Arrays of different lengths raise PHP's catchable `ValueError`, matching the compiled
//!   helper (#2631).

use super::super::super::*;

eval_builtin! {
    contract: "array_combine",
    area: Array,
    direct: Array,
    values: Array,
}
/// Dispatches direct eval calls for the `array_combine` array builtin.
pub(in crate::interpreter) fn eval_array_combine_declared_call(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_builtin_array_combine(args, context, scope, values)
}

/// Dispatches evaluated-argument eval calls for the `array_combine` array builtin.
pub(in crate::interpreter) fn eval_array_combine_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [keys, values_array] = evaluated_args else { return Err(EvalStatus::RuntimeFatal); };
    eval_array_combine_result(*keys, *values_array, context, values)
}

/// Evaluates PHP `array_combine()` over key and value array expressions.
pub(in crate::interpreter) fn eval_builtin_array_combine(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [keys, values_array] = args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    let keys = eval_expr(keys, context, scope, values)?;
    let values_array = eval_expr(values_array, context, scope, values)?;
    // The evaluated argument handles are owned by this dispatcher (borrow-marked
    // reads no-op on release) and are retired once the call no longer needs them.
    let result = eval_array_combine_result(keys, values_array, context, values);
    let released = release_expr_result(keys, context, values)
        .and_then(|()| release_expr_result(values_array, context, values));
    result.and_then(|result| released.map(|()| result))
}

/// Builds the associative result for `array_combine()` from two eval arrays.
///
/// Arrays of different lengths raise PHP's catchable `ValueError` before any pair is built.
pub(in crate::interpreter) fn eval_array_combine_result(
    keys: RuntimeCellHandle,
    values_array: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let len = values.array_len(keys)?;
    if len != values.array_len(values_array)? {
        return eval_throw_builtin_value_error(
            "array_combine(): Argument #1 ($keys) and argument #2 ($values) must have the same number of elements",
            context,
            values,
        );
    }

    let mut result = values.assoc_new(len)?;
    // The iteration keys, key/value reads and the cast string key are owned
    // handles; array_set borrows key and value while storage retains its own
    // value ref. cast_string can answer the same handle it was given, so the
    // cast result is only retired when it is distinct.
    let mut operands = Vec::new();
    let built: Result<(), EvalStatus> = (|| {
        for position in 0..len {
            let source_key = values.array_iter_key(keys, position)?;
            operands.push(source_key);
            let target_key = values.array_get(keys, source_key)?;
            operands.push(target_key);
            let cast_key = values.cast_string(target_key)?;
            if cast_key != target_key {
                operands.push(cast_key);
            }
            let value_key = values.array_iter_key(values_array, position)?;
            operands.push(value_key);
            let value = values.array_get(values_array, value_key)?;
            operands.push(value);
            result = values.array_set(result, cast_key, value)?;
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
}
