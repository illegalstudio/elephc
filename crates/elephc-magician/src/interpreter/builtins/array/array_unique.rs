//! Purpose:
//! Declarative eval registry entry for `array_unique`.
//!
//! Called from:
//! - `crate::interpreter::builtins::array`.
//!
//! Key details:
//! - Runtime behavior stays delegated to the array-unique hook.

use super::super::super::*;

eval_builtin! {
    contract: "array_unique",
    area: Array,
    direct: ArrayUnique,
    values: ArrayUnique,
}
/// Dispatches direct eval calls for the `array_unique` array builtin.
pub(in crate::interpreter) fn eval_array_unique_declared_call(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_builtin_array_unique(args, context, scope, values)
}

/// Dispatches evaluated-argument eval calls for the `array_unique` array builtin.
pub(in crate::interpreter) fn eval_array_unique_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [array] = evaluated_args else { return Err(EvalStatus::RuntimeFatal); };
    eval_array_unique_result(*array, context, values)
}

/// Evaluates PHP `array_unique()` over one eval array expression.
pub(in crate::interpreter) fn eval_builtin_array_unique(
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
    let result = eval_array_unique_result(array, context, values);
    let released = release_expr_result(array, context, values);
    result.and_then(|result| released.map(|()| result))
}

/// Builds `array_unique()` by comparing values with PHP's default string comparison mode.
pub(in crate::interpreter) fn eval_array_unique_result(
    array: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let len = values.array_len(array)?;
    let mut seen = Vec::<Vec<u8>>::with_capacity(len);
    let mut result = values.assoc_new(len)?;
    // The iteration keys and element reads are owned handles; string_bytes
    // borrows the value and array_set borrows key and value while storage
    // retains its own value ref, so both are retired after the loop on every
    // path, including the skipped duplicates.
    let mut operands = Vec::new();
    let built: Result<(), EvalStatus> = (|| {
        for position in 0..len {
            let key = values.array_iter_key(array, position)?;
            operands.push(key);
            let value = values.array_get(array, key)?;
            operands.push(value);
            let unique_key = values.string_bytes(value)?;
            if seen.iter().any(|seen_key| seen_key == &unique_key) {
                continue;
            }
            seen.push(unique_key);
            result = values.array_set(result, key, value)?;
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
