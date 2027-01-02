//! Purpose:
//! Declarative eval registry entry for `array_merge`.
//!
//! Called from:
//! - `crate::interpreter::builtins::array`.
//!
//! Key details:
//! - Runtime behavior stays delegated to the non-mutating array hook.

use super::super::super::*;

eval_builtin! {
    contract: "array_merge",
    area: Array,
    direct: Array,
    values: Array,
}
/// Dispatches direct eval calls for the `array_merge` array builtin.
pub(in crate::interpreter) fn eval_array_merge_declared_call(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_builtin_array_merge(args, context, scope, values)
}

/// Dispatches evaluated-argument eval calls for the `array_merge` array builtin.
pub(in crate::interpreter) fn eval_array_merge_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [left, right] = evaluated_args else { return Err(EvalStatus::RuntimeFatal); };
    eval_array_merge_result(*left, *right, context, values)
}

/// Evaluates PHP `array_merge()` over two array expressions.
pub(in crate::interpreter) fn eval_builtin_array_merge(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [left, right] = args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    let left = eval_expr(left, context, scope, values)?;
    let right = eval_expr(right, context, scope, values)?;
    // The evaluated argument handles are owned by this dispatcher (borrow-marked
    // reads no-op on release) and are retired once the call no longer needs them.
    let result = eval_array_merge_result(left, right, context, values);
    let released = release_expr_result(left, context, values)
        .and_then(|()| release_expr_result(right, context, values));
    result.and_then(|result| released.map(|()| result))
}

/// Builds an `array_merge()` result with PHP numeric reindexing and string-key overwrites.
pub(in crate::interpreter) fn eval_array_merge_result(
    left: RuntimeCellHandle,
    right: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let left_len = values.array_len(left)?;
    let right_len = values.array_len(right)?;
    let capacity = left_len
        .checked_add(right_len)
        .ok_or(EvalStatus::RuntimeFatal)?;
    let mut result = values.assoc_new(capacity)?;
    let mut next_numeric_key = 0_i64;
    result = eval_array_merge_append_operand(result, left, &mut next_numeric_key, context, values)?;
    eval_array_merge_append_operand(result, right, &mut next_numeric_key, context, values)
}

/// Appends one source array to an `array_merge()` result using PHP key handling.
pub(in crate::interpreter) fn eval_array_merge_append_operand(
    mut result: RuntimeCellHandle,
    source: RuntimeCellHandle,
    next_numeric_key: &mut i64,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let len = values.array_len(source)?;
    // The iteration key, the element read and a fresh numeric target key are
    // owned handles; array_set borrows key and value while storage retains its
    // own value ref. A string source key IS the target key (aliased), so it is
    // retired exactly once through the operand list.
    let mut operands = Vec::new();
    let built: Result<(), EvalStatus> = (|| {
        for position in 0..len {
            let source_key = values.array_iter_key(source, position)?;
            operands.push(source_key);
            let source_value = values.array_get(source, source_key)?;
            operands.push(source_value);
            let target_key = if values.type_tag(source_key)? == EVAL_TAG_STRING {
                source_key
            } else {
                let target_key = values.int(*next_numeric_key)?;
                operands.push(target_key);
                *next_numeric_key = (*next_numeric_key)
                    .checked_add(1)
                    .ok_or(EvalStatus::RuntimeFatal)?;
                target_key
            };
            result = values.array_set(result, target_key, source_value)?;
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
