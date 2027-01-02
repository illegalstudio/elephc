//! Purpose:
//! Declarative eval registry entry for `array_diff_key`.
//!
//! Called from:
//! - `crate::interpreter::builtins::array`.
//!
//! Key details:
//! - Runtime behavior stays delegated to the non-mutating array hook.

use super::super::super::*;

eval_builtin! {
    contract: "array_diff_key",
    area: Array,
    direct: Array,
    values: Array,
}
/// Dispatches direct eval calls for the `array_diff_key` array builtin.
pub(in crate::interpreter) fn eval_array_diff_key_declared_call(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_builtin_array_key_set("array_diff_key", args, context, scope, values)
}

/// Dispatches evaluated-argument eval calls for the `array_diff_key` array builtin.
pub(in crate::interpreter) fn eval_array_diff_key_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [left, right] = evaluated_args else { return Err(EvalStatus::RuntimeFatal); };
    eval_array_key_set_result("array_diff_key", *left, *right, context, values)
}

/// Evaluates PHP key-set array builtins over two eval array expressions.
pub(in crate::interpreter) fn eval_builtin_array_key_set(
    name: &str,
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
    let result = eval_array_key_set_result(name, left, right, context, values);
    let released = release_expr_result(left, context, values)
        .and_then(|()| release_expr_result(right, context, values));
    result.and_then(|result| released.map(|()| result))
}

/// Builds `array_diff_key()` or `array_intersect_key()` by testing first-array keys.
pub(in crate::interpreter) fn eval_array_key_set_result(
    name: &str,
    left: RuntimeCellHandle,
    right: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let left_len = values.array_len(left)?;
    let mut result = values.assoc_new(left_len)?;
    // The iteration keys, element reads and existence probes are owned handles;
    // array_key_exists returns a fresh cell, and array_set borrows key and value
    // while storage retains its own value ref, so all of them are retired after
    // the scan on every path.
    let mut operands = Vec::new();
    let built: Result<(), EvalStatus> = (|| {
        for position in 0..left_len {
            let key = values.array_iter_key(left, position)?;
            operands.push(key);
            let value = values.array_get(left, key)?;
            operands.push(value);
            let exists = values.array_key_exists(key, right)?;
            operands.push(exists);
            let found = values.truthy(exists)?;
            let keep = match name {
                "array_diff_key" => !found,
                "array_intersect_key" => found,
                _ => return Err(EvalStatus::UnsupportedConstruct),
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
}
