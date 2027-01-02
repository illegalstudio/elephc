//! Purpose:
//! Declarative eval registry entry and implementation for `array_count_values`.
//!
//! Called from:
//! - `crate::interpreter::builtins::array`.
//!
//! Key details:
//! - Only `int` and `string` elements are countable; PHP warns and skips anything
//!   else, and eval skips silently because it emits no diagnostics.
//! - Counting through `array_set` means the array layer applies PHP's key
//!   normalization, so the integer `1` and the string `"1"` share one bucket
//!   exactly as they do in the compiled runtime.

use super::super::super::*;

eval_builtin! {
    contract: "array_count_values",
    area: Array,
    direct: Array,
    values: Array,
}

/// Dispatches direct eval calls for the `array_count_values` array builtin.
pub(in crate::interpreter) fn eval_array_count_values_declared_call(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_builtin_array_count_values(args, context, scope, values)
}

/// Dispatches evaluated-argument eval calls for the `array_count_values` array builtin.
pub(in crate::interpreter) fn eval_array_count_values_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [array] = evaluated_args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    eval_array_count_values_result(*array, context, values)
}

/// Evaluates PHP `array_count_values()` over one eval array expression.
pub(in crate::interpreter) fn eval_builtin_array_count_values(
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
    let result = eval_array_count_values_result(array, context, values);
    let released = release_expr_result(array, context, values);
    result.and_then(|result| released.map(|()| result))
}

/// Builds the value-to-occurrence-count map PHP's `array_count_values()` returns.
pub(in crate::interpreter) fn eval_array_count_values_result(
    array: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let len = values.array_len(array)?;
    let mut result = values.assoc_new(len)?;
    // The iteration keys, element reads, one cells, existence probes, existing
    // counts and incremented results are owned handles — array_key_exists,
    // array_get and add return fresh cells, add borrows its inputs, and
    // array_set borrows key and value while storage retains its own value ref.
    // The absent branch reuses the one cell as the stored count (aliased), so
    // the next count is only retired when it is a distinct handle.
    let mut operands = Vec::new();
    let built: Result<(), EvalStatus> = (|| {
        for position in 0..len {
            let key = values.array_iter_key(array, position)?;
            operands.push(key);
            let value = values.array_get(array, key)?;
            operands.push(value);
            if !matches!(values.type_tag(value)?, EVAL_TAG_INT | EVAL_TAG_STRING) {
                continue;
            }
            let one = values.int(1)?;
            operands.push(one);
            let present = values.array_key_exists(value, result)?;
            operands.push(present);
            let next = if values.truthy(present)? {
                let existing = values.array_get(result, value)?;
                operands.push(existing);
                let next = values.add(existing, one)?;
                operands.push(next);
                next
            } else {
                one
            };
            result = values.array_set(result, value, next)?;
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
