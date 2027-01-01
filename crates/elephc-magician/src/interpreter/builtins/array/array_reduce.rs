//! Purpose:
//! Declarative eval registry entry for `array_reduce`.
//!
//! Called from:
//! - `crate::interpreter::builtins::array`.
//!
//! Key details:
//! - Runtime behavior stays delegated to the non-mutating array hook.

use super::super::super::*;

eval_builtin! {
    contract: "array_reduce",
    area: Array,
    direct: Array,
    values: Array,
}
/// Dispatches direct eval calls for the `array_reduce` array builtin.
pub(in crate::interpreter) fn eval_array_reduce_declared_call(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_builtin_array_reduce(args, context, scope, values)
}

/// Dispatches evaluated-argument eval calls for the `array_reduce` array builtin.
pub(in crate::interpreter) fn eval_array_reduce_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    lexical_scope: Option<&ElephcEvalScope>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match evaluated_args {
        [array, callback] => {
            let initial = values.null()?;
            eval_array_reduce_result_from_scope(
                *array,
                *callback,
                initial,
                lexical_scope,
                context,
                values,
            )
        }
        [array, callback, initial] => eval_array_reduce_result_from_scope(
            *array,
            *callback,
            *initial,
            lexical_scope,
            context,
            values,
        ),
        _ => Err(EvalStatus::RuntimeFatal),
    }
}

/// Evaluates PHP `array_reduce()` with an optional initial carry value.
pub(in crate::interpreter) fn eval_builtin_array_reduce(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let (array, callback, initial) = match args {
        [array, callback] => {
            let array = eval_expr(array, context, scope, values)?;
            let callback = eval_expr(callback, context, scope, values)?;
            (array, callback, values.null()?)
        }
        [array, callback, initial] => {
            let array = eval_expr(array, context, scope, values)?;
            let callback = eval_expr(callback, context, scope, values)?;
            let initial = eval_expr(initial, context, scope, values)?;
            (array, callback, initial)
        }
        _ => return Err(EvalStatus::RuntimeFatal),
    };
    eval_array_reduce_result_from_scope(array, callback, initial, Some(scope), context, values)
}

/// Reduces one eval array with optional lexical scope for callback names.
fn eval_array_reduce_result_from_scope(
    array: RuntimeCellHandle,
    callback: RuntimeCellHandle,
    initial: RuntimeCellHandle,
    lexical_scope: Option<&ElephcEvalScope>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let callback = eval_callable_with_optional_scope(callback, context, lexical_scope, values)?;
    callback.with_values(context, values, |callback, context, values| {
        let len = values.array_len(array)?;
        let mut carry = initial;
        // The initial carry belongs to the caller; every later one is a callback result.
        let mut owns_carry = false;
        for position in 0..len {
            let key = values.array_iter_key(array, position)?;
            let value = values.array_get(array, key);
            values.release(key)?;
            let value = value?;
            let next =
                eval_evaluated_callable_with_values(&callback, vec![carry, value], context, values);
            eval_release_value(context, values, value)?;
            let next = match next {
                Ok(next) => next,
                Err(status) => {
                    if owns_carry {
                        eval_release_value(context, values, carry)?;
                    }
                    return Err(status);
                }
            };
            if owns_carry {
                eval_release_value(context, values, carry)?;
            }
            carry = next;
            owns_carry = true;
        }
        Ok(carry)
    })
}
