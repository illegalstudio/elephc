//! Purpose:
//! Declarative eval registry entry for `iterator_count`.
//!
//! Called from:
//! - `crate::interpreter::builtins::array`.
//!
//! Key details:
//! - Runtime behavior stays delegated to the non-mutating array hook.

use super::super::super::*;

eval_builtin! {
    contract: "iterator_count",
    area: Array,
    direct: Array,
    values: Array,
}
/// Dispatches direct eval calls for the `iterator_count` array builtin.
pub(in crate::interpreter) fn eval_iterator_count_declared_call(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_builtin_iterator_count(args, context, scope, values)
}

/// Dispatches evaluated-argument eval calls for the `iterator_count` array builtin.
pub(in crate::interpreter) fn eval_iterator_count_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [iterator] = evaluated_args else { return Err(EvalStatus::RuntimeFatal); };
    eval_iterator_count_result(*iterator, context, values)
}

/// Evaluates PHP `iterator_count()` for eval-supported array iterator inputs.
pub(in crate::interpreter) fn eval_builtin_iterator_count(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [iterator] = args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    let iterator = eval_expr(iterator, context, scope, values)?;
    eval_iterator_count_result(iterator, context, values)
}

/// Returns the element count for eval-supported array iterator inputs.
pub(in crate::interpreter) fn eval_iterator_count_result(
    iterator: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if values.type_tag(iterator)? == EVAL_TAG_OBJECT {
        let mut count = 0_i64;
        super::traversable::eval_each_traversable(iterator, context, values, |_, _, _| {
            count += 1;
            Ok(())
        })?;
        return values.int(count);
    }
    if !matches!(values.type_tag(iterator)?, EVAL_TAG_ARRAY | EVAL_TAG_ASSOC) {
        return Err(EvalStatus::RuntimeFatal);
    }
    let len = values.array_len(iterator)?;
    values.int(i64::try_from(len).map_err(|_| EvalStatus::RuntimeFatal)?)
}
