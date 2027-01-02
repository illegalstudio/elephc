//! Purpose:
//! Eval registry entry and implementation for `array_keys`.
//!
//! Called from:
//! - `crate::interpreter::builtins::hooks`.
//!
//! Key details:
//! - Output is always a sequential indexed array containing input keys in
//!   iteration order.

use super::super::super::*;

eval_builtin! {
    contract: "array_keys",
    area: Array,
    direct: ArrayKeys,
    values: ArrayKeys,
}

/// Evaluates PHP `array_keys()` over one eval array expression.
pub(in crate::interpreter) fn eval_builtin_array_keys(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if args.is_empty() || args.len() > 3 {
        return Err(EvalStatus::RuntimeFatal);
    }
    let mut evaluated = Vec::with_capacity(args.len());
    for arg in args {
        evaluated.push(eval_expr(arg, context, scope, values)?);
    }
    eval_array_keys_declared_values_result(&evaluated, context, values)
}

/// Builds the list of keys whose elements equal `filter`, with `===` when `strict` is set.
fn eval_array_keys_filtered_result(
    array: RuntimeCellHandle,
    filter: RuntimeCellHandle,
    strict: bool,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let comparison = if strict { EvalBinOp::StrictEq } else { EvalBinOp::LooseEq };
    let len = values.array_len(array)?;
    let mut matches = Vec::new();
    for position in 0..len {
        let key = values.array_iter_key(array, position)?;
        let value = values.array_get(array, key)?;
        let equal = values.compare(comparison, filter, value)?;
        if values.truthy(equal)? {
            matches.push(position);
        }
    }
    let mut result =
        super::super::collection_builder::EvalArrayBuilder::indexed(values, matches.len())?;
    for (index, position) in matches.into_iter().enumerate() {
        result.index(index, |values| values.array_iter_key(array, position))?;
    }
    Ok(result.finish())
}

/// Builds the sequential result array for `array_keys()`.
pub(in crate::interpreter) fn eval_array_keys_result(
    array: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let len = values.array_len(array)?;
    let mut result = super::super::collection_builder::EvalArrayBuilder::indexed(values, len)?;
    for position in 0..len {
        result.index(position, |values| values.array_iter_key(array, position))?;
    }
    Ok(result.finish())
}
/// Dispatches direct eval calls for the `array_keys` array builtin.
pub(in crate::interpreter) fn eval_array_keys_declared_call(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_builtin_array_keys(args, context, scope, values)
}

/// Dispatches evaluated-argument eval calls for the `array_keys` array builtin.
pub(in crate::interpreter) fn eval_array_keys_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    _context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match evaluated_args {
        [array] => eval_array_keys_result(*array, values),
        [array, filter] => eval_array_keys_filtered_result(*array, *filter, false, values),
        [array, filter, strict] => {
            let strict = values.truthy(*strict)?;
            eval_array_keys_filtered_result(*array, *filter, strict, values)
        }
        _ => Err(EvalStatus::RuntimeFatal),
    }
}
