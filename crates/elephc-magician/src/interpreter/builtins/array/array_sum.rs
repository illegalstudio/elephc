//! Purpose:
//! Declarative eval registry entry for `array_sum`.
//!
//! Called from:
//! - `crate::interpreter::builtins::array`.
//!
//! Key details:
//! - Runtime behavior stays delegated to the array-aggregate hook.

use super::super::super::*;

eval_builtin! {
    contract: "array_sum",
    area: Array,
    direct: ArrayAggregate,
    values: ArrayAggregate,
}
/// Dispatches direct eval calls for the `array_sum` array builtin.
pub(in crate::interpreter) fn eval_array_sum_declared_call(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_builtin_array_aggregate("array_sum", args, context, scope, values)
}

/// Dispatches evaluated-argument eval calls for the `array_sum` array builtin.
pub(in crate::interpreter) fn eval_array_sum_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [array] = evaluated_args else { return Err(EvalStatus::RuntimeFatal); };
    eval_array_aggregate_result("array_sum", *array, context, values)
}

/// Evaluates PHP array aggregate builtins over one eval array expression.
pub(in crate::interpreter) fn eval_builtin_array_aggregate(
    name: &str,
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
    let result = eval_array_aggregate_result(name, array, context, values);
    let released = release_expr_result(array, context, values);
    result.and_then(|result| released.map(|()| result))
}

/// Computes `array_sum()` or `array_product()` through eval's numeric value hooks.
pub(in crate::interpreter) fn eval_array_aggregate_result(
    name: &str,
    array: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let len = values.array_len(array)?;
    // The loop consumes the accumulator chain: every add/mul borrows its inputs
    // and returns a fresh result, so each replacement retires the previous
    // result — the initial zero/one on the first pass, then the previous sum —
    // and an empty array returns the initial value as the result. The iteration
    // key, the element read and the numeric conversion are retired with the
    // same operand list.
    let mut result = match name {
        "array_sum" => values.int(0)?,
        "array_product" => values.int(1)?,
        _ => return Err(EvalStatus::UnsupportedConstruct),
    };
    let mut operands = Vec::new();
    let built: Result<(), EvalStatus> = (|| {
        for position in 0..len {
            let key = values.array_iter_key(array, position)?;
            operands.push(key);
            let value = values.array_get(array, key)?;
            operands.push(value);
            // php-src's numeric aggregate uses `_IS_NUMBER` on internal value objects: GMP
            // contributes `int` when it fits and `float` otherwise, not a GMP arithmetic result.
            // number_value answers the SAME handle when no object cast applies, so the
            // converted view is only retired when it is a distinct handle.
            let number = values.number_value(value)?;
            if number != value {
                operands.push(number);
            }
            let next = match name {
                "array_sum" => values.add(result, number)?,
                "array_product" => values.mul(result, number)?,
                _ => return Err(EvalStatus::UnsupportedConstruct),
            };
            operands.push(result);
            result = next;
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
