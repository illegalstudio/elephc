//! Purpose:
//! Eval registry entry and implementation for `array_values`.
//!
//! Called from:
//! - `crate::interpreter::builtins::hooks`.
//!
//! Key details:
//! - Output is always a sequential indexed array containing input values in
//!   iteration order.

use super::super::super::*;

eval_builtin! {
    contract: "array_values",
    area: Array,
    direct: ArrayValues,
    values: ArrayValues,
}

/// Evaluates PHP `array_values()` over one eval array expression.
pub(in crate::interpreter) fn eval_builtin_array_values(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [array] = args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    let array = eval_expr(array, context, scope, values)?;
    // The evaluated argument handle is owned by this dispatcher (borrow-marked
    // reads no-op on release) and is retired once the call no longer needs it.
    let result = eval_array_values_result(array, context, values);
    let released = release_expr_result(array, context, values);
    result.and_then(|result| released.map(|()| result))
}

/// Builds the sequential result array for `array_values()`.
pub(in crate::interpreter) fn eval_array_values_result(
    array: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let len = values.array_len(array)?;
    let mut result = values.array_new(len)?;
    // Every loop temporary — the iteration key, the element read and the fresh
    // index — is an owned handle; array_set borrows key and value while storage
    // retains its own value ref, so all of them are retired after the loop on
    // every path.
    let mut operands = Vec::new();
    let built: Result<(), EvalStatus> = (|| {
        for position in 0..len {
            let source_key = values.array_iter_key(array, position)?;
            operands.push(source_key);
            let value = values.array_get(array, source_key)?;
            operands.push(value);
            let index = values.int(position as i64)?;
            operands.push(index);
            result = values.array_set(result, index, value)?;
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
/// Dispatches direct eval calls for the `array_values` array builtin.
pub(in crate::interpreter) fn eval_array_values_declared_call(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_builtin_array_values(args, context, scope, values)
}

/// Dispatches evaluated-argument eval calls for the `array_values` array builtin.
pub(in crate::interpreter) fn eval_array_values_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [array] = evaluated_args else { return Err(EvalStatus::RuntimeFatal); };
    eval_array_values_result(*array, context, values)
}
