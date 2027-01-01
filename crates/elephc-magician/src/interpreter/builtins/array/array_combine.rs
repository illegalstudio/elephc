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
    eval_array_combine_result(keys, values_array, context, values)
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
    for position in 0..len {
        let source_key = values.array_iter_key(keys, position)?;
        let target_key = values.array_get(keys, source_key)?;
        let string_key = values.cast_string(target_key)?;
        let value_key = values.array_iter_key(values_array, position)?;
        let value = values.array_get(values_array, value_key)?;
        result = values.array_set(result, string_key, value)?;
        for temporary in [value, value_key, string_key, target_key, source_key] {
            values.release(temporary)?;
        }
    }
    Ok(result)
}
