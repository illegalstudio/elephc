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
        [array, callback, initial] => {
            // The reduce loop consumes the initial carry, so the machinery-owned
            // argument is retained first: the loop retires the retained handle
            // while the argument machinery keeps its own.
            let initial = values.retain(*initial)?;
            eval_array_reduce_result_from_scope(
                *array,
                *callback,
                initial,
                lexical_scope,
                context,
                values,
            )
        },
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
    // The evaluated argument handles are owned by this dispatcher (borrow-marked
    // reads no-op on release); the initial carry is consumed by the reduce loop.
    let result = eval_array_reduce_result_from_scope(array, callback, initial, Some(scope), context, values);
    let released = release_expr_result(array, context, values)
        .and_then(|()| release_expr_result(callback, context, values));
    result.and_then(|result| released.map(|()| result))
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
    let callback = match eval_callable_with_optional_scope(callback, context, lexical_scope, values) {
        Ok(callback) => callback,
        Err(status) => {
            // The reduce loop never ran, so the initial carry is still owned by this
            // frame: retire it before propagating (release_expr_result no-ops on
            // storage borrows). Every later exit retires the carry inside the loop.
            let _ = release_expr_result(initial, context, values);
            return Err(status);
        }
    };
    callback.with_values(context, values, |callback, context, values| {
        let len = values.array_len(array)?;
        // The loop consumes the carry chain: every replacement retires the previous
        // carry — the initial handle on the first pass, then the previous call
        // result — and an empty array returns the initial handle as the result.
        // Callers therefore pass an initial they own for exactly this reason, and
        // the iteration key and element read are retired with the same operand list.
        let mut carry = initial;
        let mut operands = Vec::new();
        let built: Result<(), EvalStatus> = (|| {
            for position in 0..len {
                let key = values.array_iter_key(array, position)?;
                operands.push(key);
                let value = values.array_get(array, key)?;
                operands.push(value);
                let next =
                    eval_evaluated_callable_with_values(&callback, vec![carry, value], context, values)?;
                operands.push(carry);
                carry = next;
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
            (Ok(()), Ok(())) => Ok(carry),
            (Err(status), _) | (Ok(()), Err(status)) => {
                let _ = eval_release_value(context, values, carry);
                Err(status)
            }
        }
    })
}
