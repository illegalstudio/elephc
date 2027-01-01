//! Purpose:
//! Declarative eval registry entry for `array_flip`.
//!
//! Called from:
//! - `crate::interpreter::builtins::array`.
//!
//! Key details:
//! - Runtime behavior stays delegated to the array-flip hook.

use super::super::super::*;

eval_builtin! {
    contract: "array_flip",
    area: Array,
    direct: ArrayFlip,
    values: ArrayFlip,
}
/// Dispatches direct eval calls for the `array_flip` array builtin.
pub(in crate::interpreter) fn eval_array_flip_declared_call(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_builtin_array_flip(args, context, scope, values)
}

/// Dispatches evaluated-argument eval calls for the `array_flip` array builtin.
pub(in crate::interpreter) fn eval_array_flip_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    _context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [array] = evaluated_args else { return Err(EvalStatus::RuntimeFatal); };
    eval_array_flip_result(*array, values)
}

/// Evaluates PHP `array_flip()` over one eval array expression.
pub(in crate::interpreter) fn eval_builtin_array_flip(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [array] = args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    let array = eval_expr(array, context, scope, values)?;
    eval_array_flip_result(array, values)
}

/// Builds the associative result for `array_flip()` using PHP's valid value-key subset.
pub(in crate::interpreter) fn eval_array_flip_result(
    array: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let len = values.array_len(array)?;
    let mut result = values.assoc_new(len)?;
    for position in 0..len {
        let key = values.array_iter_key(array, position)?;
        let value = values.array_get(array, key)?;
        let flipped = match values.type_tag(value)? {
            EVAL_TAG_INT | EVAL_TAG_STRING => values.array_set(result, value, key).map(|next| result = next),
            _ => values.warning("Warning: array_flip(): Can only flip string and integer values, entry skipped\n"),
        };
        values.release(key)?;
        values.release(value)?;
        if let Err(status) = flipped {
            // An error handler threw, so nothing receives the array being built.
            let _ = values.release(result);
            return Err(status);
        }
    }
    Ok(result)
}
