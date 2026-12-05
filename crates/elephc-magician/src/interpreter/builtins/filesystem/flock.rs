//! Purpose:
//! Declarative eval registry entry for `flock`.
//!
//! Called from:
//! - `crate::interpreter::builtins::filesystem`.
//!
//! Key details:
//! - Direct calls keep their source-sensitive by-reference path.

eval_builtin! {
    contract: "flock",
    area: Filesystem,
    direct: none,
    values: Filesystem,
}

use super::super::super::*;
use super::*;

/// Dispatches direct eval calls for the `flock` filesystem builtin through the area dispatcher.
pub(in crate::interpreter) fn eval_flock_declared_call(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if !(2..=3).contains(&args.len()) {
        return Err(EvalStatus::RuntimeFatal);
    }
    let operands: Vec<_> = args.iter().collect();
    with_eval_operands(&operands, context, scope, values, |args, context, _, values| {
        eval_flock_declared_values_result(args, context, values)
    })
}

/// Dispatches evaluated-argument calls for the `flock` filesystem builtin through the area dispatcher.
pub(in crate::interpreter) fn eval_flock_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if !(2..=3).contains(&evaluated_args.len()) {
        return Err(EvalStatus::RuntimeFatal);
    }
    if evaluated_args.len() >= 3 {
        values.warning("flock(): Argument #3 ($would_block) must be passed by reference, value given")?;
    }
    let (success, _) = eval_flock_result(evaluated_args[0], evaluated_args[1], context, values)?;
    values.bool_value(success)
}

/// Evaluates PHP `flock($stream, $operation, &$would_block = null)` over eval call args.
pub(in crate::interpreter) fn eval_builtin_flock(
    args: &[EvalCallArg],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    with_eval_call_arguments(args, context, scope, values, |evaluated, context, _, values| {
        let (bound, _) = bind_evaluated_ref_builtin_args(
            &["stream", "operation", "would_block"],
            &evaluated,
            false,
        )?;
        let stream = required_evaluated_ref_arg(&bound, 0)?;
        let operation = required_evaluated_ref_arg(&bound, 1)?;
        let target = optional_evaluated_ref_arg(&bound, 2)
            .map(|arg| arg.ref_target.as_ref().ok_or(EvalStatus::RuntimeFatal))
            .transpose()?;
        let (success, would_block) = eval_flock_result(stream.value, operation.value, context, values)?;
        if let Some(target) = target {
            let value = values.bool_value(would_block)?;
            eval_write_direct_ref_target(target, value, context, values, Some(ScopeCellOwnership::Owned))?;
        }
        values.bool_value(success)
    })
}

/// Applies a materialized PHP `flock()` operation to a local eval stream resource.
pub(in crate::interpreter) fn eval_flock_result(
    stream: RuntimeCellHandle,
    operation: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(bool, bool), EvalStatus> {
    let id = eval_stream_resource_id(stream, values)?;
    let operation = eval_int_value(operation, values)?;
    with_eval_resource_origin(id, context, values, |context, values| {
        if let Some(success) = eval_user_wrapper_flock_result(id, operation, context, values)? {
            return Ok((success, false));
        }
        Ok(context.stream_resources().flock(id, operation).unwrap_or((false, false)))
    })
}
