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
    _context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [array] = evaluated_args else { return Err(EvalStatus::RuntimeFatal); };
    eval_array_aggregate_result("array_sum", *array, values)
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
    eval_array_aggregate_result(name, array, values)
}

/// Computes `array_sum()` or `array_product()` through eval's numeric value hooks.
pub(in crate::interpreter) fn eval_array_aggregate_result(
    name: &str,
    array: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let len = values.array_len(array)?;
    let mut result = match name {
        "array_sum" => values.int(0)?,
        "array_product" => values.int(1)?,
        _ => return Err(EvalStatus::UnsupportedConstruct),
    };
    for position in 0..len {
        let key = values.array_iter_key(array, position)?;
        let value = values.array_get(array, key)?;
        // php-src's numeric aggregate uses `_IS_NUMBER` on internal value objects: GMP
        // contributes `int` when it fits and `float` otherwise, not a GMP arithmetic result.
        let number = values.number_value(value)?;
        let next = match name {
            "array_sum" => values.add(result, number)?,
            "array_product" => values.mul(result, number)?,
            _ => return Err(EvalStatus::UnsupportedConstruct),
        };
        // `number_value` hands back `value` itself unless a value object needed converting.
        if number != value {
            values.release(number)?;
        }
        for temporary in [result, value, key] {
            values.release(temporary)?;
        }
        result = next;
    }
    Ok(result)
}
