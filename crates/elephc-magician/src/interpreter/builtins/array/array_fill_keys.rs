//! Purpose:
//! Declarative eval registry entry for `array_fill_keys`.
//!
//! Called from:
//! - `crate::interpreter::builtins::array`.
//!
//! Key details:
//! - Runtime behavior stays delegated to the non-mutating array hook.

use super::super::super::*;

eval_builtin! {
    contract: "array_fill_keys",
    area: Array,
    direct: Array,
    values: Array,
}
/// Dispatches direct eval calls for the `array_fill_keys` array builtin.
pub(in crate::interpreter) fn eval_array_fill_keys_declared_call(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_builtin_array_fill_keys(args, context, scope, values)
}

/// Dispatches evaluated-argument eval calls for the `array_fill_keys` array builtin.
pub(in crate::interpreter) fn eval_array_fill_keys_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [keys, value] = evaluated_args else { return Err(EvalStatus::RuntimeFatal); };
    eval_array_fill_keys_result(*keys, *value, context, values)
}

/// Evaluates PHP `array_fill_keys()` over key-array and value expressions.
pub(in crate::interpreter) fn eval_builtin_array_fill_keys(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [keys, value] = args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    let keys = eval_expr(keys, context, scope, values)?;
    let value = eval_expr(value, context, scope, values)?;
    // The evaluated argument handles are owned by this dispatcher (borrow-marked
    // reads no-op on release) and are retired once the call no longer needs them.
    let result = eval_array_fill_keys_result(keys, value, context, values);
    let released = release_expr_result(keys, context, values)
        .and_then(|()| release_expr_result(value, context, values));
    result.and_then(|result| released.map(|()| result))
}

/// Builds an `array_fill_keys()` result preserving the source key iteration order.
pub(in crate::interpreter) fn eval_array_fill_keys_result(
    keys: RuntimeCellHandle,
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let len = values.array_len(keys)?;
    let mut result = values.assoc_new(len)?;
    // The iteration keys and key reads are owned handles; array_set borrows key
    // and value while storage retains its own value ref, so both are retired
    // after the loop on every path. The fill value is borrowed throughout.
    let mut operands = Vec::new();
    let built: Result<(), EvalStatus> = (|| {
        for position in 0..len {
            let source_key = values.array_iter_key(keys, position)?;
            operands.push(source_key);
            let target_key = values.array_get(keys, source_key)?;
            operands.push(target_key);
            result = values.array_set(result, target_key, value)?;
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
