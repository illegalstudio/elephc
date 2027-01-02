//! Purpose:
//! Declarative eval registry entry for `array_diff`.
//!
//! Called from:
//! - `crate::interpreter::builtins::array`.
//!
//! Key details:
//! - Runtime behavior stays delegated to the non-mutating array hook.

use super::super::super::*;

eval_builtin! {
    contract: "array_diff",
    area: Array,
    direct: Array,
    values: Array,
}
/// Dispatches direct eval calls for the `array_diff` array builtin.
pub(in crate::interpreter) fn eval_array_diff_declared_call(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_builtin_array_value_set("array_diff", args, context, scope, values)
}

/// Dispatches evaluated-argument eval calls for the `array_diff` array builtin.
pub(in crate::interpreter) fn eval_array_diff_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [left, right] = evaluated_args else { return Err(EvalStatus::RuntimeFatal); };
    eval_array_value_set_result("array_diff", *left, *right, context, values)
}

/// Evaluates PHP value-set array builtins over two eval array expressions.
pub(in crate::interpreter) fn eval_builtin_array_value_set(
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
    let result = eval_array_value_set_result(name, left, right, context, values);
    let released = release_expr_result(left, context, values)
        .and_then(|()| release_expr_result(right, context, values));
    result.and_then(|result| released.map(|()| result))
}

/// Builds `array_diff()` or `array_intersect()` using PHP's default string comparison mode.
pub(in crate::interpreter) fn eval_array_value_set_result(
    name: &str,
    left: RuntimeCellHandle,
    right: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let left_len = values.array_len(left)?;
    let right_len = values.array_len(right)?;
    // The iteration keys and element reads of both scans are owned handles;
    // string_bytes borrows the value and array_set borrows key and value while
    // storage retains its own value ref, so all of them are retired after the
    // scans on every path.
    let mut operands = Vec::new();
    let mut right_values = Vec::with_capacity(right_len);
    let collected: Result<(), EvalStatus> = (|| {
        for position in 0..right_len {
            let key = values.array_iter_key(right, position)?;
            operands.push(key);
            let value = values.array_get(right, key)?;
            operands.push(value);
            right_values.push(values.string_bytes(value)?);
        }
        Ok(())
    })();
    if let Err(status) = collected {
        for operand in operands {
            let _ = release_expr_result(operand, context, values);
        }
        return Err(status);
    }

    let mut result = values.assoc_new(left_len)?;
    let built: Result<(), EvalStatus> = (|| {
        for position in 0..left_len {
            let key = values.array_iter_key(left, position)?;
            operands.push(key);
            let value = values.array_get(left, key)?;
            operands.push(value);
            let comparable = values.string_bytes(value)?;
            let found = right_values
                .iter()
                .any(|right_value| right_value == &comparable);
            let keep = match name {
                "array_diff" => !found,
                "array_intersect" => found,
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
