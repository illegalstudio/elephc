//! Purpose:
//! Declarative eval registry entry for `array_column`.
//!
//! Called from:
//! - `crate::interpreter::builtins::array`.
//!
//! Key details:
//! - Runtime behavior stays delegated to the non-mutating array hook.

use super::super::super::*;

eval_builtin! {
    contract: "array_column",
    area: Array,
    direct: Array,
    values: Array,
}
/// Dispatches direct eval calls for the `array_column` array builtin.
pub(in crate::interpreter) fn eval_array_column_declared_call(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_builtin_array_column(args, context, scope, values)
}

/// Dispatches evaluated-argument eval calls for the `array_column` array builtin.
pub(in crate::interpreter) fn eval_array_column_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [array, column_key] = evaluated_args else { return Err(EvalStatus::RuntimeFatal); };
    eval_array_column_result(*array, *column_key, context, values)
}

/// Evaluates PHP `array_column()` over row-array and column-key expressions.
pub(in crate::interpreter) fn eval_builtin_array_column(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [array, column_key] = args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    let array = eval_expr(array, context, scope, values)?;
    let column_key = eval_expr(column_key, context, scope, values)?;
    // The evaluated argument handles are owned by this dispatcher (borrow-marked
    // reads no-op on release) and are retired once the call no longer needs them.
    let result = eval_array_column_result(array, column_key, context, values);
    let released = release_expr_result(array, context, values)
        .and_then(|()| release_expr_result(column_key, context, values));
    result.and_then(|result| released.map(|()| result))
}

/// Builds `array_column()` by extracting present row columns into a reindexed array.
pub(in crate::interpreter) fn eval_array_column_result(
    array: RuntimeCellHandle,
    column_key: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let len = values.array_len(array)?;
    let mut result = values.array_new(len)?;
    let mut output_index = 0_i64;
    // The row keys, row reads, existence probes, column reads and fresh target
    // keys are owned handles — array_key_exists and array_get return fresh
    // cells, array_set borrows key and value while storage retains its own
    // value ref — so all of them are retired after the loop on every path,
    // including the skipped rows.
    let mut operands = Vec::new();
    let built: Result<(), EvalStatus> = (|| {
        for position in 0..len {
            let row_key = values.array_iter_key(array, position)?;
            operands.push(row_key);
            let row = values.array_get(array, row_key)?;
            operands.push(row);
            if !matches!(values.type_tag(row)?, EVAL_TAG_ARRAY | EVAL_TAG_ASSOC) {
                continue;
            }
            let exists = values.array_key_exists(column_key, row)?;
            operands.push(exists);
            if !values.truthy(exists)? {
                continue;
            }
            let column = values.array_get(row, column_key)?;
            operands.push(column);
            let target_key = values.int(output_index)?;
            operands.push(target_key);
            output_index = output_index
                .checked_add(1)
                .ok_or(EvalStatus::RuntimeFatal)?;
            result = values.array_set(result, target_key, column)?;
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
