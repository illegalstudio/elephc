//! Purpose:
//! Declarative eval registry entry for `array_reverse`.
//!
//! Called from:
//! - `crate::interpreter::builtins::array`.
//!
//! Key details:
//! - Runtime behavior stays delegated to the array-reverse hook.

use super::super::super::*;

eval_builtin! {
    contract: "array_reverse",
    area: Array,
    direct: ArrayReverse,
    values: ArrayReverse,
}
/// Dispatches direct eval calls for the `array_reverse` array builtin.
pub(in crate::interpreter) fn eval_array_reverse_declared_call(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_builtin_array_reverse(args, context, scope, values)
}

/// Dispatches evaluated-argument eval calls for the `array_reverse` array builtin.
pub(in crate::interpreter) fn eval_array_reverse_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match evaluated_args {
        [array] => eval_array_reverse_result(*array, false, context, values),
        [array, preserve_keys] => {
            let preserve_keys = values.truthy(*preserve_keys)?;
            eval_array_reverse_result(*array, preserve_keys, context, values)
        }
        _ => Err(EvalStatus::RuntimeFatal),
    }
}

/// Evaluates PHP `array_reverse()` over an eval array expression.
pub(in crate::interpreter) fn eval_builtin_array_reverse(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    // The evaluated argument handles are owned by this dispatcher (borrow-marked
    // reads no-op on release) and are retired once the call no longer needs them.
    let mut evaluated = Vec::new();
    let built: Result<RuntimeCellHandle, EvalStatus> = (|| {
        match args {
            [array] => {
                let array = eval_expr(array, context, scope, values)?;
                evaluated.push(array);
                eval_array_reverse_result(array, false, context, values)
            }
            [array, preserve_keys] => {
                let array = eval_expr(array, context, scope, values)?;
                evaluated.push(array);
                let preserve_keys = eval_expr(preserve_keys, context, scope, values)?;
                evaluated.push(preserve_keys);
                let preserve_keys = values.truthy(preserve_keys)?;
                eval_array_reverse_result(array, preserve_keys, context, values)
            }
            _ => Err(EvalStatus::RuntimeFatal),
        }
    })();
    let mut cleanup = Ok(());
    for handle in evaluated {
        let released = release_expr_result(handle, context, values);
        if cleanup.is_ok() {
            cleanup = released;
        }
    }
    built.and_then(|result| cleanup.map(|()| result))
}

/// Builds an `array_reverse()` result while preserving PHP key rules.
pub(in crate::interpreter) fn eval_array_reverse_result(
    array: RuntimeCellHandle,
    preserve_keys: bool,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let len = values.array_len(array)?;
    // The collected iteration keys, the element reads and the fresh numeric
    // target keys are owned handles; array_set borrows key and value while
    // storage retains its own value ref, so all of them are retired after the
    // rebuild on every path. A preserved or string key IS the target key
    // (aliased), so it is retired exactly once through the operand list.
    let mut operands = Vec::new();
    let mut keys = Vec::with_capacity(len);
    let mut has_string_key = false;
    let collected: Result<(), EvalStatus> = (|| {
        for position in 0..len {
            let key = values.array_iter_key(array, position)?;
            operands.push(key);
            has_string_key |= values.type_tag(key)? == EVAL_TAG_STRING;
            keys.push(key);
        }
        Ok(())
    })();
    if let Err(status) = collected {
        for operand in operands {
            let _ = release_expr_result(operand, context, values);
        }
        return Err(status);
    }

    let mut result = if preserve_keys || has_string_key {
        values.assoc_new(len)?
    } else {
        values.array_new(len)?
    };
    let mut next_numeric_key = 0_i64;

    let built: Result<(), EvalStatus> = (|| {
        for key in keys.iter().rev().copied() {
            let value = values.array_get(array, key)?;
            operands.push(value);
            let target_key = if preserve_keys || values.type_tag(key)? == EVAL_TAG_STRING {
                key
            } else {
                let key = values.int(next_numeric_key)?;
                operands.push(key);
                next_numeric_key += 1;
                key
            };
            result = values.array_set(result, target_key, value)?;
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
