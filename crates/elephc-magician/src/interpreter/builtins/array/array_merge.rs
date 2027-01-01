//! Purpose:
//! Declarative eval registry entry for `array_merge`.
//!
//! Called from:
//! - `crate::interpreter::builtins::array`.
//!
//! Key details:
//! - Runtime behavior stays delegated to the non-mutating array hook.

use super::super::super::*;

eval_builtin! {
    contract: "array_merge",
    area: Array,
    direct: Array,
    values: Array,
}
/// Dispatches direct eval calls for the `array_merge` array builtin.
pub(in crate::interpreter) fn eval_array_merge_declared_call(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_builtin_array_merge(args, context, scope, values)
}

/// Dispatches evaluated-argument eval calls for the `array_merge` array builtin.
pub(in crate::interpreter) fn eval_array_merge_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    require_array_merge_operands(evaluated_args, context, values)?;
    eval_array_merge_result(evaluated_args, values)
}

/// Evaluates PHP `array_merge()` over any number of array expressions, in source order.
pub(in crate::interpreter) fn eval_builtin_array_merge(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let mut sources = Vec::with_capacity(args.len());
    for arg in args {
        sources.push(eval_expr(arg, context, scope, values)?);
    }
    require_array_merge_operands(&sources, context, values)?;
    eval_array_merge_result(&sources, values)
}

/// Throws PHP's `TypeError` for the first `array_merge()` operand that is not an array.
fn require_array_merge_operands(
    sources: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    for (index, source) in sources.iter().enumerate() {
        if !matches!(values.type_tag(*source)?, EVAL_TAG_ARRAY | EVAL_TAG_ASSOC) {
            let given = crate::interpreter::throwables::eval_given_type_name(*source, context, values)?;
            return crate::interpreter::throwables::eval_throw_type_error(
                &format!(
                    "array_merge(): Argument #{} must be of type array, {given} given",
                    index + 1
                ),
                context,
                values,
            );
        }
    }
    Ok(())
}

/// Builds an `array_merge()` result with PHP numeric reindexing and string-key overwrites.
pub(in crate::interpreter) fn eval_array_merge_result(
    sources: &[RuntimeCellHandle],
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let mut capacity = 0_usize;
    for source in sources {
        capacity = capacity
            .checked_add(values.array_len(*source)?)
            .ok_or(EvalStatus::RuntimeFatal)?;
    }
    let mut result = values.assoc_new(capacity)?;
    let mut next_numeric_key = 0_i64;
    for source in sources {
        result = eval_array_merge_append_operand(result, *source, &mut next_numeric_key, values)?;
    }
    Ok(result)
}

/// Appends one source array to an `array_merge()` result using PHP key handling.
pub(in crate::interpreter) fn eval_array_merge_append_operand(
    mut result: RuntimeCellHandle,
    source: RuntimeCellHandle,
    next_numeric_key: &mut i64,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let len = values.array_len(source)?;
    for position in 0..len {
        let source_key = values.array_iter_key(source, position)?;
        let source_value = values.array_get(source, source_key)?;
        // `array_set` borrows its operands, so every temporary is released after it.
        if values.type_tag(source_key)? == EVAL_TAG_STRING {
            result = values.array_set(result, source_key, source_value)?;
        } else {
            let target_key = values.int(*next_numeric_key)?;
            *next_numeric_key = (*next_numeric_key)
                .checked_add(1)
                .ok_or(EvalStatus::RuntimeFatal)?;
            result = values.array_set(result, target_key, source_value)?;
            values.release(target_key)?;
        }
        values.release(source_value)?;
        values.release(source_key)?;
    }
    Ok(result)
}
