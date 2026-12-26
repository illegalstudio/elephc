//! Purpose:
//! Declarative eval registry entry for `array_walk`.
//!
//! Called from:
//! - `crate::interpreter::builtins::array`.
//!
//! Key details:
//! - Direct calls stay on the source-sensitive by-reference path.

use super::super::super::*;
use super::mutation::release_cells;
use crate::runtime_hooks::owner_frames::with_runtime_owners;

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

/// Walks one writable eval array with optional lexical scope for callback names.
pub(in crate::interpreter) fn eval_array_walk_ref_result(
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
            let mut array_owners = Vec::new();
            let entry = (|| {
                let array = eval_owned_reference_target_value(
                    &array_target, context, values, &mut array_owners,
                )?;
                array_owners.push(array);
                eval_array_walk_entry(array, position, values)
            })();
            let mut released = Ok(());
            for owner in array_owners.into_iter().rev() {
                released = released.and(release_expr_result(owner, context, values));
            }
            let (key, value) = entry?;
            if let Err(status) = released {
                return release_cells(Err(status), [key, value], values);
            }
            let ref_target = EvalReferenceTarget::NestedArrayElement {
                array_target: Box::new(array_target.clone()),
                index: key.borrowed(),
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
            let (args, owners) =
                own_evaluated_call_arguments(args, |argument, _| argument.ref_target.is_some());
            let result = with_runtime_owners(&owners, || {
                eval_evaluated_callable_with_call_array_args(callback, args, context, values)
            });
            let result = finish_eval_argument_owners(result, &owners, context, values)?;
            release_expr_result(result, context, values)?;
        }
        values.bool_value(true)
    })
}

/// Reads an owned key and value for one walk step.
fn eval_array_walk_entry(
    array: RuntimeCellHandle,
    position: usize,
    values: &mut impl RuntimeValueOps,
) -> Result<(RuntimeCellHandle, RuntimeCellHandle), EvalStatus> {
    let key = values.array_iter_key(array, position)?;
    match values.array_iter_value(array, position) {
        Ok(value) => Ok((key, value)),
        Err(status) => release_cells(Err(status), [key], values),
    }
}

/// Walks one eval array by invoking a callable with value and key cells.
fn eval_array_walk_result(
    array: RuntimeCellHandle,
    callback: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let callback = eval_callable_with_optional_scope(callback, context, None, values)?;
    callback.with_values(context, values, |callback, context, values| {
        let len = values.array_len(array)?;
        for position in 0..len {
            let (key, value) = eval_array_walk_entry(array, position, values)?;
            let owners = vec![value, key];
            let args = owners.iter().map(|owner| owner.borrowed()).collect();
            let result = with_runtime_owners(&owners, || {
                eval_evaluated_callable_with_values(callback, args, context, values)
            });
            let result = finish_eval_argument_values(result, owners, context, values)?;
            release_expr_result(result, context, values)?;
        }
        values.bool_value(true)
    })
}
