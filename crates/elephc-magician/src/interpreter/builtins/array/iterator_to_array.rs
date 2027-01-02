//! Purpose:
//! Declarative eval registry entry for `iterator_to_array`.
//!
//! Called from:
//! - `crate::interpreter::builtins::array`.
//!
//! Key details:
//! - Runtime behavior stays delegated to the non-mutating array hook.

use super::super::super::*;

eval_builtin! {
    contract: "iterator_to_array",
    area: Array,
    direct: Array,
    values: Array,
}
/// Dispatches direct eval calls for the `iterator_to_array` array builtin.
pub(in crate::interpreter) fn eval_iterator_to_array_declared_call(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_builtin_iterator_to_array(args, context, scope, values)
}

/// Dispatches evaluated-argument eval calls for the `iterator_to_array` array builtin.
pub(in crate::interpreter) fn eval_iterator_to_array_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match evaluated_args {
        [iterator] => eval_iterator_to_array_result(*iterator, true, context, values),
        [iterator, preserve_keys] => {
            let preserve_keys = values.truthy(*preserve_keys)?;
            eval_iterator_to_array_result(*iterator, preserve_keys, context, values)
        }
        _ => Err(EvalStatus::RuntimeFatal),
    }
}

/// Evaluates PHP `iterator_to_array()` for eval-supported array iterator inputs.
pub(in crate::interpreter) fn eval_builtin_iterator_to_array(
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
            [iterator] => {
                let iterator = eval_expr(iterator, context, scope, values)?;
                evaluated.push(iterator);
                eval_iterator_to_array_result(iterator, true, context, values)
            }
            [iterator, preserve_keys] => {
                let iterator = eval_expr(iterator, context, scope, values)?;
                evaluated.push(iterator);
                let preserve_keys = eval_expr(preserve_keys, context, scope, values)?;
                evaluated.push(preserve_keys);
                let preserve_keys = values.truthy(preserve_keys)?;
                eval_iterator_to_array_result(iterator, preserve_keys, context, values)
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

/// Copies eval-supported array iterator inputs into a PHP array result.
pub(in crate::interpreter) fn eval_iterator_to_array_result(
    iterator: RuntimeCellHandle,
    preserve_keys: bool,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if !matches!(values.type_tag(iterator)?, EVAL_TAG_ARRAY | EVAL_TAG_ASSOC) {
        return Err(EvalStatus::RuntimeFatal);
    }
    if preserve_keys {
        return eval_array_copy_preserve_keys(iterator, context, values);
    }
    super::array_values::eval_array_values_result(iterator, context, values)
}

/// Copies one array-like eval value while preserving iteration keys and order.
pub(in crate::interpreter) fn eval_array_copy_preserve_keys(
    array: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let len = values.array_len(array)?;
    let mut result = values.assoc_new(len)?;
    // The iteration key and element read are owned handles; array_set borrows
    // both while storage retains its own value ref, so they are retired after
    // the loop on every path.
    let mut operands = Vec::new();
    let built: Result<(), EvalStatus> = (|| {
        for position in 0..len {
            let key = values.array_iter_key(array, position)?;
            operands.push(key);
            let value = values.array_get(array, key)?;
            operands.push(value);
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
