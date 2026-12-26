//! Purpose:
//! Declarative eval registry entry for `array_walk`.
//!
//! Called from:
//! - `crate::interpreter::builtins::array`.
//!
//! Key details:
//! - Direct calls stay on the source-sensitive by-reference path.

use super::super::super::*;
use super::mutation::*;

eval_builtin! {
    contract: "array_walk",
    area: Array,
    direct: none,
    values: ArrayMutating,
}
/// Dispatches by-value callable eval calls for the `array_walk` array mutator.
pub(in crate::interpreter) fn eval_array_walk_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [array, callback] = evaluated_args else { return Err(EvalStatus::RuntimeFatal); };
    values.warning("array_walk(): Argument #1 ($array) must be passed by reference, value given")?;
    eval_array_walk_result(*array, *callback, context, values)
}

/// Evaluates direct PHP `array_walk()` calls and preserves element by-ref targets.
pub(in crate::interpreter) fn eval_builtin_array_walk_call(
    args: &[EvalCallArg],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    with_eval_array_mutator_arguments("array_walk", args, context, scope, values, |arguments, context, scope, values| {
        let EvalArrayMutatorArguments { array, target, rest, .. } = arguments;
        let callback = rest.first().copied().flatten().ok_or(EvalStatus::RuntimeFatal)?;
        eval_array_walk_ref_result_from_scope(array, target, callback, Some(scope), context, values)
    })
}

/// Walks one writable eval array by invoking a callable with element ref targets.
pub(in crate::interpreter) fn eval_array_walk_ref_result(
    array: RuntimeCellHandle,
    array_target: EvalReferenceTarget,
    callback: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_array_walk_ref_result_from_scope(array, array_target, callback, None, context, values)
}

/// Walks one writable eval array with optional lexical scope for callback names.
fn eval_array_walk_ref_result_from_scope(
    array: RuntimeCellHandle,
    array_target: EvalReferenceTarget,
    callback: RuntimeCellHandle,
    lexical_scope: Option<&ElephcEvalScope>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let callback = eval_callable_with_optional_scope(callback, context, lexical_scope, values)?;
    callback.with_values(context, values, |callback, context, values| {
        let len = values.array_len(array)?;
        for position in 0..len {
            let current_array = eval_reference_target_value(&array_target, context, values)?;
            let key = values.array_iter_key(current_array, position)?;
            let value = values.array_get(current_array, key)?;
            let ref_target = EvalReferenceTarget::NestedArrayElement {
                array_target: Box::new(array_target.clone()),
                index: key,
            };
            let args = vec![
                EvaluatedCallArg {
                    evaluation_owner: None,
                    name: None,
                    value,
                    ref_target: Some(ref_target),
                },
                EvaluatedCallArg {
                    evaluation_owner: None,
                    name: None,
                    value: key,
                    ref_target: None,
                },
            ];
            let returned = eval_evaluated_callable_with_call_array_args(&callback, args, context, values);
            let released = values.release(key).and(values.release(value));
            release_expr_result(returned?, context, values)?;
            released?;
        }
        values.bool_value(true)
    })
}

/// Walks one eval array by invoking a callable with value and key cells.
pub(in crate::interpreter) fn eval_array_walk_result(
    array: RuntimeCellHandle,
    callback: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_array_walk_result_from_scope(array, callback, None, context, values)
}

/// Walks one eval array with optional lexical scope for callback names.
fn eval_array_walk_result_from_scope(
    array: RuntimeCellHandle,
    callback: RuntimeCellHandle,
    lexical_scope: Option<&ElephcEvalScope>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let callback = eval_callable_with_optional_scope(callback, context, lexical_scope, values)?;
    callback.with_values(context, values, |callback, context, values| {
        let len = values.array_len(array)?;
        for position in 0..len {
            let key = values.array_iter_key(array, position)?;
            let value = values.array_get(array, key)?;
            let returned = eval_evaluated_callable_with_values(&callback, vec![value, key], context, values);
            let released = values.release(key).and(values.release(value));
            release_expr_result(returned?, context, values)?;
            released?;
        }
        values.bool_value(true)
    })
}
