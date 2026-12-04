//! Purpose:
//! Keeps unpacked call arguments alive through invocation and reference writeback.
//! Releases their independent owners at the call boundary, including failures.
//!
//! Called from:
//! - Callable dispatch when preparing an argument array.
//!
//! Key details:
//! - A copied array value stabilizes traversal while preserving PHP references.
//! - Reference owners must not survive the call and alter later COW decisions.

use super::*;
use super::argument_value_owners::release_eval_argument_owner;
use crate::runtime_hooks::owner_frames::{
    RuntimeOwnerSlot, StagedRuntimeOwners, with_runtime_owners,
};
use elephc_memoir::runtime_owners::{finish_owner_cleanup, CleanupErrorPolicy};

/// Invokes a callable with owned array reads and releases every temporary after writeback.
pub(in crate::interpreter) fn with_array_call_arguments<V: RuntimeValueOps>(
    array: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut V,
    invoke: impl FnOnce(Vec<EvaluatedCallArg>, &mut ElephcEvalContext, &mut V) -> Result<RuntimeCellHandle, EvalStatus>,
) -> Result<RuntimeCellHandle, EvalStatus> {
    with_array_call_argument_result(
        array,
        context,
        values,
        invoke,
        |value, values| {
            let value = promote_borrowed_result(value, values)?;
            Ok((value, Some(value)))
        },
        |value, context, values| eval_release_value(context, values, value),
    )
}

/// Shares argument acquisition and cleanup across ordinary and optional invocation results.
fn with_array_call_argument_result<R, V: RuntimeValueOps>(
    array: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut V,
    invoke: impl FnOnce(Vec<EvaluatedCallArg>, &mut ElephcEvalContext, &mut V) -> Result<R, EvalStatus>,
    preserve_result: impl FnOnce(
        R,
        &mut V,
    ) -> Result<(R, Option<RuntimeCellHandle>), EvalStatus>,
    release_result: impl FnOnce(R, &mut ElephcEvalContext, &mut V) -> Result<(), EvalStatus>,
) -> Result<R, EvalStatus> {
    if !values.is_array_like(array)? { return Err(EvalStatus::RuntimeFatal); }
    let copy = values.copy_value(array)?;
    context.copy_array_metadata(array, copy);
    let owners = StagedRuntimeOwners::default();
    owners.stage(copy);
    let mut arguments = Vec::new();
    let mut saw_named = false;
    let preserved = RuntimeOwnerSlot::empty();
    let prepared = with_runtime_owners(&owners, || {
        append_unpacked_arguments(
            copy, &mut arguments, &mut saw_named, context, values, &owners, true,
            "Cannot use positional argument after named argument",
        )
    });
    let owners = own_unpacked_call_argument_owners(&mut arguments, owners.take_all());
    with_runtime_owners(&(&owners, &preserved), || {
        let result = prepared.and_then(|()| {
            let arguments = arguments
                .into_iter()
                .map(|argument| EvaluatedCallArg {
                    value: argument.value.borrowed(),
                    ..argument
                })
                .collect();
            invoke(arguments, context, values)
        })
        .and_then(|result| {
            let (result, value) = preserve_result(result, values)?;
            preserved.replace(value);
            Ok(result)
        });
        if preserved.borrowed().as_ptr() != copy.as_ptr() {
            context.clear_array_metadata(copy);
        }
        let result = finish_owner_cleanup(
            result,
            owners.iter().rev(),
            CleanupErrorPolicy::Last,
            &mut (context, values),
            |(context, values), owner| release_eval_argument_owner(owner, context, *values),
            |(context, values), value| {
                preserved.take();
                let _ = release_result(value, context, *values);
            },
        );
        preserved.take();
        result
    })
}

/// Expands PHP array arguments while optionally tracking reference-preserving read owners.
pub(in crate::interpreter) fn append_unpacked_call_arg_values_with_owners(
    array: RuntimeCellHandle,
    evaluated_args: &mut Vec<EvaluatedCallArg>,
    saw_named: &mut bool,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
    owners: &StagedRuntimeOwners,
) -> Result<(), EvalStatus> {
    append_unpacked_arguments(array, evaluated_args, saw_named, context, values, owners, true,
        "Cannot use positional argument after named argument during unpacking")
}

/// Captures unpacked builtin values without keeping persistent references as mutable argument values.
pub(in crate::interpreter) fn append_unpacked_value_call_args(
    array: RuntimeCellHandle, evaluated_args: &mut Vec<EvaluatedCallArg>, saw_named: &mut bool,
    context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps, owners: &StagedRuntimeOwners,
) -> Result<(), EvalStatus> {
    append_unpacked_arguments(array, evaluated_args, saw_named, context, values, owners, false,
        "Cannot use positional argument after named argument during unpacking")
}

/// Shares array key order and marker handling while selecting reference-preserving or value reads.
fn append_unpacked_arguments(
    array: RuntimeCellHandle, evaluated_args: &mut Vec<EvaluatedCallArg>, saw_named: &mut bool,
    context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps,
    owners: &StagedRuntimeOwners, preserve_references: bool,
    order_error: &str,
) -> Result<(), EvalStatus> {
    let len = values.array_len(array)?;
    for position in 0..len {
        let key = RuntimeOwnerSlot::new(values.array_iter_key(array, position)?);
        with_runtime_owners(&key, || {
            let operation = (|| {
                let ref_target = eval_array_reference_key(key.borrowed(), values)?
                    .and_then(|key| context.array_element_alias(array, &key).cloned());
                let arg = match values.type_tag(key.borrowed())? {
                    EVAL_TAG_INT => {
                        if *saw_named {
                            return eval_throw_error(order_error, context, values);
                        }
                        let read = if preserve_references {
                            values.array_get_preserving_references(array, key.borrowed())
                        } else {
                            values.array_get(array, key.borrowed())
                        };
                        let value = owners.stage(read?);
                        let original = value;
                        let (value, ref_target) =
                            eval_invoker_ref_arg_value_and_target(value, ref_target, values)?;
                        if value != original {
                            owners.stage(value);
                        }
                        EvaluatedCallArg {
                            evaluation_owner: None,
                            name: None,
                            value,
                            ref_target,
                        }
                    }
                    EVAL_TAG_STRING => {
                        *saw_named = true;
                        let name = String::from_utf8(values.string_bytes(key.borrowed())?)
                            .map_err(|_| EvalStatus::RuntimeFatal)?;
                        let read = if preserve_references {
                            values.array_get_preserving_references(array, key.borrowed())
                        } else {
                            values.array_get(array, key.borrowed())
                        };
                        let value = owners.stage(read?);
                        let original = value;
                        let (value, ref_target) =
                            eval_invoker_ref_arg_value_and_target(value, ref_target, values)?;
                        if value != original {
                            owners.stage(value);
                        }
                        EvaluatedCallArg {
                            evaluation_owner: None,
                            name: Some(name),
                            value,
                            ref_target,
                        }
                    }
                    _ => {
                        return Err(EvalStatus::RuntimeFatal);
                    }
                };
                let arg = if preserve_references {
                    arg
                } else {
                    EvaluatedCallArg {
                        ref_target: None,
                        ..arg
                    }
                };
                evaluated_args.push(arg);
                Ok(())
            })();
            let cleanup = values.release(key.take());
            operation.and(cleanup)
        })?;
    }
    Ok(())
}

/// Converts a descriptor-invoker ref marker into an eval-visible value and writeback target.
fn eval_invoker_ref_arg_value_and_target(
    value: RuntimeCellHandle,
    ref_target: Option<EvalReferenceTarget>,
    values: &mut impl RuntimeValueOps,
) -> Result<(RuntimeCellHandle, Option<EvalReferenceTarget>), EvalStatus> {
    if values.is_reference(value)? {
        return Ok((value, ref_target.or(Some(EvalReferenceTarget::Cell { cell: value }))));
    }
    if values.type_tag(value)? != EVAL_TAG_INVOKER_REF_CELL {
        return Ok((value, ref_target));
    }
    let slot = values.raw_value_word(value)? as usize;
    let source_tag = values.raw_value_high_word(value)?;
    let value = eval_invoker_ref_slot_value(slot, source_tag, values)?;
    Ok((
        value,
        ref_target.or(Some(EvalReferenceTarget::InvokerSlot { slot, source_tag })),
    ))
}

/// Reads a marker accepted by the argument-unpacking boundary.
fn eval_invoker_ref_slot_value(
    slot: usize,
    source_tag: u64,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if source_tag == EVAL_INVOKER_TAGGED_SCALAR_SOURCE {
        return Err(EvalStatus::RuntimeFatal);
    }
    eval_invoker_slot_ref_target_value(slot, source_tag, values)
}
