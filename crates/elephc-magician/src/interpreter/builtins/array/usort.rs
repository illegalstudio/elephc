//! Purpose:
//! Declarative eval registry entry for `usort`.
//!
//! Called from:
//! - `crate::interpreter::builtins::array`.
//!
//! Key details:
//! - Direct calls stay on the source-sensitive by-reference path.

use super::super::super::*;
use crate::runtime_hooks::owner_frames::with_runtime_owners;

eval_builtin! {
    contract: "usort",
    area: Array,
    direct: none,
    values: ArrayMutating,
}
/// Dispatches by-value callable eval calls for the `usort` array mutator.
pub(in crate::interpreter) fn eval_usort_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [array, callback] = evaluated_args else { return Err(EvalStatus::RuntimeFatal); };
    super::array_pop::eval_warn_array_by_value("usort", values)?;
    eval_user_sort_value_result("usort", *array, *callback, context, values)
}

/// Returns the dynamic callable result for by-value user-comparator sort calls.
pub(in crate::interpreter) fn eval_user_sort_value_result(
    name: &str,
    array: RuntimeCellHandle,
    callback: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if !matches!(values.type_tag(array)?, EVAL_TAG_ARRAY | EVAL_TAG_ASSOC) {
        return Err(EvalStatus::RuntimeFatal);
    }
    let replacement = eval_user_sort_replacement(name, array, callback, None, context, values)?;
    values.release(replacement)?;
    values.bool_value(true)
}

/// Builds the sorted replacement array with optional lexical scope for callback names.
pub(in crate::interpreter) fn eval_user_sort_replacement(
    name: &str,
    array: RuntimeCellHandle,
    callback: RuntimeCellHandle,
    lexical_scope: Option<&ElephcEvalScope>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let callback = eval_callable_with_optional_scope(callback, context, lexical_scope, values)?;
    callback.with_values(context, values, |callback, context, values| {
        // Iteration position `p` owns its key at `2 * p` and its value at `2 * p + 1`. The
        // owners stay in place while only positions are ordered, so callbacks that suspend or
        // collect always see the same inventory.
        let mut owners = Vec::new();
        let collected = eval_user_sort_owners(array, &mut owners, values);
        let result = with_runtime_owners(&owners, || {
            collected?;
            let order = eval_user_sort_order(name, callback, &owners, context, values)?;
            let element = |position: usize| owners[2 * position + 1];
            if name == "usort" {
                let elements = order.into_iter().map(element).collect::<Vec<_>>();
                return super::sort::eval_array_from_values(&elements, values);
            }
            let entries = order.into_iter().map(|position| (owners[2 * position], element(position)));
            super::sort::eval_array_from_entries(entries, values)
        });
        finish_eval_argument_values(result, owners, context, values)
    })
}

/// Collects each source key and value in iteration order, leaving partial owners to the caller.
fn eval_user_sort_owners(
    array: RuntimeCellHandle,
    owners: &mut Vec<RuntimeCellHandle>,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let len = values.array_len(array)?;
    owners.reserve_exact(len.saturating_mul(2));
    for position in 0..len {
        owners.push(values.array_iter_key(array, position)?);
        owners.push(values.array_iter_value(array, position)?);
    }
    Ok(())
}

/// Orders source positions by repeatedly invoking the PHP comparator callback.
fn eval_user_sort_order(
    name: &str,
    callback: &EvaluatedCallable,
    owners: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Vec<usize>, EvalStatus> {
    let compared = |position: usize| owners[2 * position + usize::from(name != "uksort")];
    let mut order = (0..owners.len() / 2).collect::<Vec<_>>();
    for pass in 0..order.len() {
        let upper = order.len().saturating_sub(pass + 1);
        for index in 0..upper {
            let (left, right) = (compared(order[index]), compared(order[index + 1]));
            if eval_user_sort_compare(callback, left, right, context, values)? > 0 {
                order.swap(index, index + 1);
            }
        }
    }
    Ok(order)
}

/// Invokes one user-sort comparator, retires its result and returns the integer ordering.
fn eval_user_sort_compare(
    callback: &EvaluatedCallable,
    left: RuntimeCellHandle,
    right: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<i64, EvalStatus> {
    let args = vec![left.borrowed(), right.borrowed()];
    let result = eval_evaluated_callable_with_values(callback, args, context, values)?;
    let comparison = eval_int_value(result, values);
    let released = release_expr_result(result, context, values);
    comparison.and_then(|comparison| released.map(|()| comparison))
}
