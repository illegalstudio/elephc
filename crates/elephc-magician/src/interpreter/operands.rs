//! Purpose:
//! Owns expression operands until their consumer has finished reading them.
//!
//! Called from:
//! - Core builtin adapters, property assignments, scalar expressions, and branch conditions.
//!
//! Key details:
//! - Storage reads acquire a retained lease; newly produced cells transfer their owner.
//! - Cleanup runs on failed argument evaluation and failed operations as well as success.

use super::*;
use crate::runtime_hooks::owner_frames::{
    RuntimeOwnerSlot, RuntimeOwners, StagedRuntimeOwners, host_owner_frame_hooks, with_consumed_runtime_cell,
    with_replaced_runtime_cell, with_runtime_owners,
};

use elephc_memoir::runtime_owner_frame::with_evaluated_runtime_operands;
use elephc_memoir::runtime_owners::{
    release_staged_cells, with_runtime_operand_owners,
};

/// Routes a pinned resource into its origin and reports exceptions to the caller.
pub(in crate::interpreter) fn with_eval_resource_origin<R, V: RuntimeValueOps>(
    id: i64,
    context: &mut ElephcEvalContext,
    values: &mut V,
    operation: impl FnOnce(&mut ElephcEvalContext, &mut V) -> Result<R, EvalStatus>,
) -> Result<R, EvalStatus> {
    let caller = std::ptr::from_mut(context);
    let origin = context.resource_context_mut(id);
    if std::ptr::eq(origin, caller) {
        return operation(origin, values);
    }

    let previous = RuntimeOwnerSlot::empty();
    previous.replace(origin.take_pending_throw());
    with_runtime_owners(&previous, || {
        let result = values.with_eval_context(origin, operation);
        let thrown = origin.take_pending_throw();
        if let Some(previous) = previous.take_optional() { origin.set_pending_throw(previous); }
        if let Some(thrown) = thrown { unsafe { &mut *caller }.set_pending_throw(thrown); }
        result
    })
}

/// Routes the primary resource argument without reevaluating any PHP operands.
pub(in crate::interpreter) fn with_primary_resource_origin<R, V: RuntimeValueOps>(
    arguments: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut V,
    operation: impl FnOnce(&mut ElephcEvalContext, &mut V) -> Result<R, EvalStatus>,
) -> Result<R, EvalStatus> {
    if let Some(first) = arguments.first().copied() {
        if values.type_tag(first)? == EVAL_TAG_RESOURCE {
            let id = values.raw_value_word(first)? as i64;
            return with_eval_resource_origin(id, context, values, operation);
        }
    }
    operation(context, values)
}

/// Prints a borrowed operand and releases its temporary owner and any separate string conversion.
pub(in crate::interpreter) fn eval_echo_expr(
    expr: &EvalExpr,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    with_eval_void_operands(&[expr], context, scope, values, |args, context, _, values| {
        let value = eval_string_context_value(args[0].borrowed(), context, values)?;
        if value == args[0] {
            values.echo(value)
        } else {
            with_eval_value_lease(value, context, values, |value, _, values| values.echo(value))
        }
    })
}

/// Applies a unary operation while consuming its source and any synthetic numeric operand.
pub(in crate::interpreter) fn eval_unary_expr(
    op: EvalUnaryOp,
    expr: &EvalExpr,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    with_eval_operands(&[expr], context, scope, values, |args, _, _, values| {
        eval_unary_value(op, args[0], values)
    })
}

/// Applies a unary operation to an already evaluated operand without releasing it.
pub(in crate::interpreter) fn eval_unary_value(
    op: EvalUnaryOp,
    value: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match op {
        EvalUnaryOp::Plus | EvalUnaryOp::Negate => {
            if op == EvalUnaryOp::Negate {
                let tag = values.type_tag(value)?;
                if tag == EVAL_TAG_FLOAT {
                    let bits = values.raw_value_word(value)? ^ (1_u64 << 63);
                    return values.raw_word_value(EVAL_TAG_FLOAT, bits);
                }
                if tag == EVAL_TAG_OBJECT {
                    if let Some(result) = runtime_ops::object_operators::negate(values, value)? {
                        return Ok(result);
                    }
                }
            }
            let owners = StagedRuntimeOwners::default();
            let result = RuntimeOwnerSlot::empty();
            with_runtime_owners(&(&owners, &result), || {
                let operation = (|| {
                    let zero = owners.stage(values.int(0)?);
                    let value = if op == EvalUnaryOp::Plus {
                        values.add(zero.borrowed(), value)?
                    } else {
                        values.sub(zero.borrowed(), value)?
                    };
                    result.replace(Some(value));
                    Ok(())
                })();
                owners.finish(operation, &result, |cell| values.release(cell))
            })
        }
        EvalUnaryOp::LogicalNot => {
            let truthy = values.truthy(value)?;
            values.bool_value(!truthy)
        }
        EvalUnaryOp::BitNot => values.bit_not_dispatch(value),
    }
}

/// Applies binary operations with source-order leases and lazy boolean right-hand operands.
pub(in crate::interpreter) fn eval_binary_expr(
    op: EvalBinOp,
    left: &EvalExpr,
    right: &EvalExpr,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if matches!(op, EvalBinOp::LogicalAnd | EvalBinOp::LogicalOr) {
        let left = eval_condition(left, context, scope, values)?;
        let result = if (op == EvalBinOp::LogicalAnd && !left)
            || (op == EvalBinOp::LogicalOr && left)
        {
            left
        } else {
            eval_condition(right, context, scope, values)?
        };
        return values.bool_value(result);
    }
    with_eval_operands(&[left, right], context, scope, values, |args, context, _, values| {
        eval_binary_result(op, args[0], args[1], context, values)
    })
}

/// Releases an expression result only when it carries an owner rather than a storage borrow.
pub(in crate::interpreter) fn release_expr_result(
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    if value.is_borrowed() { Ok(()) } else { eval_release_value(context, values, value) }
}

/// Retires synthesized caller operands after a borrowing method binder has finished.
pub(in crate::interpreter) fn finish_synthesized_method_arguments<I>(
    result: Result<RuntimeCellHandle, EvalStatus>, owners: I,
    context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus>
where I: IntoIterator<Item = RuntimeCellHandle>, I::IntoIter: DoubleEndedIterator,
{
    finish_eval_argument_values(result, owners.into_iter().rev(), context, values)
}

/// Compares borrowed values and releases the comparison cell after reading its truthiness.
pub(in crate::interpreter) fn eval_comparison_condition(
    op: EvalBinOp,
    left: RuntimeCellHandle,
    right: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    let owners = StagedRuntimeOwners::default();
    with_runtime_owners(&owners, || {
        let comparison = owners.stage(values.compare(op, left, right)?);
        let result = values.truthy(comparison.borrowed());
        owners.complete(result, |cell| values.release(cell))
    })
}

/// Reads a temporary runtime result as a predicate and retires it even if conversion fails.
pub(in crate::interpreter) fn consume_eval_truthiness<V: RuntimeValueOps>(
    value: RuntimeCellHandle, values: &mut V,
) -> Result<bool, EvalStatus> {
    with_consumed_runtime_cell(value, values, V::truthy, V::release)
}

/// Reads a temporary through a native owner frame, preserving cleanup-first error precedence.
pub(in crate::interpreter) fn read_and_release_eval_cell<R, V: RuntimeValueOps>(
    value: RuntimeCellHandle,
    values: &mut V,
    read: impl FnOnce(&mut V, RuntimeCellHandle) -> Result<R, EvalStatus>,
) -> Result<R, EvalStatus> {
    with_consumed_runtime_cell(value, values, |values, value| Ok(read(values, value)), V::release)?
}

/// Lends an eval result to a read and retires it with the interpreter's destructor policy.
pub(in crate::interpreter) fn with_consumed_eval_cell<R, V: RuntimeValueOps>(
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut V,
    read: impl FnOnce(RuntimeCellHandle, &mut ElephcEvalContext, &mut V) -> Result<R, EvalStatus>,
) -> Result<R, EvalStatus> {
    with_consumed_runtime_cell(value, &mut (context, values),
        |(context, values), value| read(value, context, values),
        |(context, values), value| eval_release_value(context, *values, value))
}

/// Keeps a partially initialized eval cell rooted until it can be returned or retired.
pub(in crate::interpreter) fn with_initialized_eval_cell<V: RuntimeValueOps>(
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut V,
    initialize: impl FnOnce(RuntimeCellHandle, &mut ElephcEvalContext, &mut V) -> Result<(), EvalStatus>,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let owner = RuntimeOwnerSlot::new(value);
    with_runtime_owners(&owner, || {
        let initialized = initialize(owner.borrowed(), context, values);
        owner.finish(initialized, |cell| eval_release_value(context, values, cell))
    })
}

/// Keeps an eval receiver and its optional successor visible through invocation and retirement.
pub(in crate::interpreter) fn with_eval_cell_replacement<V: RuntimeValueOps>(
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut V,
    transform: impl FnOnce(RuntimeCellHandle, &mut ElephcEvalContext, &mut V)
        -> Result<Option<RuntimeCellHandle>, EvalStatus>,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    with_replaced_runtime_cell(
        value, &mut (context, values),
        |(context, values), value| transform(value, context, *values),
        |(_, values), value| promote_borrowed_result(value, *values),
        |(context, values), value| eval_release_value(context, *values, value),
    )
}

/// Retains a borrowed result before its source owner is released.
pub(in crate::interpreter) fn promote_borrowed_result(
    value: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if value.is_borrowed() { values.retain(value) } else { Ok(value) }
}

/// Keeps source-order argument owners alive through dispatch and reference writeback.
/// Borrowed returns acquire an owner before cleanup, including identity calls and constructors.
pub(in crate::interpreter) fn with_eval_call_arguments<V: RuntimeValueOps>(
    args: &[EvalCallArg],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut V,
    consume: impl FnOnce(
        Vec<EvaluatedCallArg>, &mut ElephcEvalContext, &mut ElephcEvalScope, &mut V,
    ) -> Result<RuntimeCellHandle, EvalStatus>,
) -> Result<RuntimeCellHandle, EvalStatus> {
    with_eval_call_arguments_with_modes(args, &CallArgumentModes::default(), context, scope, values, consume)
}

/// Applies resolved parameter passing modes without changing source-order argument ownership.
pub(in crate::interpreter) fn with_eval_call_arguments_with_modes<V: RuntimeValueOps>(
    args: &[EvalCallArg], modes: &CallArgumentModes,
    context: &mut ElephcEvalContext, scope: &mut ElephcEvalScope, values: &mut V,
    consume: impl FnOnce(Vec<EvaluatedCallArg>, &mut ElephcEvalContext, &mut ElephcEvalScope, &mut V)
        -> Result<RuntimeCellHandle, EvalStatus>,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let (arguments, receiver_owners) = eval_owned_call_arg_values(args, modes, context, scope, values)?;
    let (borrowed_arguments, argument_owners) = own_evaluated_call_arguments(arguments,
        |argument, index| modes.by_reference(argument.name.as_deref(), index));
    with_runtime_owners(&(&argument_owners, &receiver_owners), || {
        let result = consume(borrowed_arguments, context, scope, values);
        let result = finish_eval_argument_owners(result, &argument_owners, context, values);
        let result = result.and_then(|value| promote_borrowed_result(value, values));
        super::scope_cells::finish_eval_owner_batch(
            &receiver_owners,
            result,
            elephc_memoir::runtime_owners::ReleaseOrder::Reverse,
            elephc_memoir::runtime_owners::CleanupErrorPolicy::First,
            context,
            values,
        )
    })
}

/// Retains borrowed returns before releasing argument owners, preserving the original call error.
pub(in crate::interpreter) fn finish_eval_argument_values(
    result: Result<RuntimeCellHandle, EvalStatus>,
    arguments: impl IntoIterator<Item = RuntimeCellHandle>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let result = result.and_then(|value| promote_borrowed_result(value, values))
        .map(RuntimeOwnerSlot::new);
    with_runtime_operand_owners(arguments, |owners| {
        finish_eval_argument_slots(result, owners, context, values, |owner, context, values| {
            release_expr_result(owner.take(), context, values)
        })
    })
}

/// Publishes a surviving result and its arguments until the shared cleanup completes.
pub(super) fn finish_eval_argument_slots<T: RuntimeOwners, V: RuntimeValueOps>(
    result: Result<RuntimeOwnerSlot, EvalStatus>,
    arguments: &[T],
    context: &mut ElephcEvalContext,
    values: &mut V,
    mut release: impl FnMut(&T, &mut ElephcEvalContext, &mut V) -> Result<(), EvalStatus>,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if arguments.is_empty() {
        return result.map(|owner| owner.take());
    }
    let inventory = (arguments, result.as_ref().ok());
    with_runtime_owners(&inventory, || {
        elephc_memoir::runtime_owners::finish_argument_cleanup(
            &result, arguments, &mut (context, values),
            |(context, values), owner| release(owner, context, &mut **values),
            |(context, values), value| { let _ = eval_release_value(context, &mut **values, value); },
        )
    })
}

#[cfg(test)]
pub(in crate::interpreter) use with_eval_call_arguments as with_eval_method_arguments;

/// Uses the selected instance method's flags for discarded calls and nullsafe chain steps.
pub(in crate::interpreter) fn with_eval_object_method_arguments<V: RuntimeValueOps>(
    args: &[EvalCallArg], object: RuntimeCellHandle, method: &str,
    context: &mut ElephcEvalContext, scope: &mut ElephcEvalScope, values: &mut V,
    consume: impl FnOnce(Vec<EvaluatedCallArg>, &mut ElephcEvalContext, &mut ElephcEvalScope, &mut V)
        -> Result<RuntimeCellHandle, EvalStatus>,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_abstract_instance_method_guard(object, method, context, values)?;
    let modes = CallArgumentModes::for_method(object, method, context, values).unwrap_or_default();
    with_eval_call_arguments_with_modes(args, &modes, context, scope, values, consume)
}

/// Owns extracted call-array values until dispatch and reference writeback have completed.
pub(in crate::interpreter) fn with_eval_array_call_arguments<V: RuntimeValueOps>(
    array: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut V,
    consume: impl FnOnce(
        Vec<EvaluatedCallArg>, &mut ElephcEvalContext, &mut V,
    ) -> Result<RuntimeCellHandle, EvalStatus>,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let arguments = eval_array_call_arg_values(array, context, values)?;
    let (borrowed_arguments, argument_owners) = own_evaluated_call_arguments(arguments,
        |argument, _| argument.ref_target.is_some());
    with_runtime_owners(&argument_owners, || {
        let result = consume(borrowed_arguments, context, values);
        finish_eval_argument_owners(result, &argument_owners, context, values)
    })
}

/// Evaluates a condition and consumes its temporary owner after reading PHP truthiness.
pub(in crate::interpreter) fn eval_condition(
    expr: &EvalExpr,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    let value = eval_owned_expr(expr, context, scope, values)?;
    with_consumed_runtime_cell(
        value,
        &mut (context, values),
        |(_, values), value| values.truthy(value),
        |(context, values), value| eval_release_value(context, *values, value),
    )
}

/// Keeps a quiet probe's receiver alive and retires its lease on success or failure.
pub(in crate::interpreter) fn with_eval_probe_operand<V: RuntimeValueOps>(
    expr: &EvalExpr,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut V,
    probe: impl FnOnce(
        RuntimeCellHandle, &mut ElephcEvalContext, &mut ElephcEvalScope, &mut V,
    ) -> Result<bool, EvalStatus>,
) -> Result<bool, EvalStatus> {
    let value = eval_owned_expr(expr, context, scope, values)?;
    with_consumed_runtime_cell(
        value,
        &mut (context, scope, values),
        |(context, scope, values), value| probe(value, context, scope, *values),
        |(context, _, values), value| eval_release_value(context, *values, value),
    )
}

/// Runs a consumer of borrowed operands and returns its independent result after releasing leases.
pub(in crate::interpreter) fn with_eval_operands<V: RuntimeValueOps>(
    args: &[&EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut V,
    consume: impl FnOnce(
        &[RuntimeCellHandle], &mut ElephcEvalContext, &mut ElephcEvalScope, &mut V,
    ) -> Result<RuntimeCellHandle, EvalStatus>,
) -> Result<RuntimeCellHandle, EvalStatus> {
    with_eval_operand_iter(None, args.iter().copied(), context, scope, values, consume)
}

/// Runs a consumer of source operands with an optional transferred callback owner first.
pub(in crate::interpreter) fn with_eval_operand_iter<'a, V: RuntimeValueOps>(
    leading: Option<RuntimeCellHandle>,
    args: impl ExactSizeIterator<Item = &'a EvalExpr>,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut V,
    consume: impl FnOnce(
        &[RuntimeCellHandle], &mut ElephcEvalContext, &mut ElephcEvalScope, &mut V,
    ) -> Result<RuntimeCellHandle, EvalStatus>,
) -> Result<RuntimeCellHandle, EvalStatus> {
    // The host hooks visit only while eval is suspended. The shared finish adapter consumes
    // each initialized operand, including a transferred leading owner on a partial failure.
    unsafe {
        with_evaluated_runtime_operands(
            args, leading, host_owner_frame_hooks(), &mut (context, scope, values),
            |(context, scope, values), arg| eval_owned_expr(arg, context, scope, *values),
            |(context, scope, values), args| consume(args, context, scope, *values),
            |(context, _, values), result, args| {
                finish_eval_argument_values(result, args.iter().copied(), context, *values)
            },
        )
    }
}

/// Keeps operands alive through a statement and releases every lease on success or failure.
pub(in crate::interpreter) fn with_eval_void_operands<V: RuntimeValueOps>(
    args: &[&EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut V,
    consume: impl FnOnce(
        &[RuntimeCellHandle], &mut ElephcEvalContext, &mut ElephcEvalScope, &mut V,
    ) -> Result<(), EvalStatus>,
) -> Result<(), EvalStatus> {
    // The host hooks visit only while eval is suspended. Statement cleanup consumes the
    // initialized prefix even if a later operand could not be evaluated.
    unsafe {
        with_evaluated_runtime_operands(
            args.iter().copied(), None, host_owner_frame_hooks(), &mut (context, scope, values),
            |(context, scope, values), arg| eval_owned_expr(arg, context, scope, *values),
            |(context, scope, values), args| consume(args, context, scope, *values),
            |(context, _, values), result, args| {
                if args.is_empty() { return result; }
                with_runtime_operand_owners(args.iter().copied(), |owners| {
                    with_runtime_owners(&owners, || {
                        release_staged_cells(result, owners.iter().map(RuntimeOwnerSlot::take), |cell| {
                            eval_release_value(context, *values, cell)
                        })
                    })
                })
            },
        )
    }
}

/// Gives a statement consumer one owned lease for a materialized value and releases it on every exit.
pub(in crate::interpreter) fn with_eval_value_lease<V: RuntimeValueOps>(
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut V,
    consume: impl FnOnce(RuntimeCellHandle, &mut ElephcEvalContext, &mut V) -> Result<(), EvalStatus>,
) -> Result<(), EvalStatus> {
    let value = if value.is_borrowed() { values.retain(value)? } else { value };
    let owner = RuntimeOwnerSlot::new(value);
    with_runtime_owners(&owner, || {
        let result = consume(value, context, values);
        let released = eval_release_value(context, values, owner.take());
        result.and(released)
    })
}
