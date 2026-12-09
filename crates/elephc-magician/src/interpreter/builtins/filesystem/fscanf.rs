//! Purpose:
//! Declarative eval registry entry for `fscanf`.
//!
//! Called from:
//! - `crate::interpreter::builtins::filesystem`.
//!
//! Key details:
//! - The current eval implementation returns parsed values and ignores output vars.

eval_builtin! {
    contract: "fscanf",
    area: Filesystem,
    direct: Filesystem,
    values: Filesystem,
}

use super::super::super::*;
use super::*;

/// Dispatches direct eval calls for the `fscanf` filesystem builtin through the area dispatcher.
pub(in crate::interpreter) fn eval_fscanf_declared_call(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_builtin_fscanf(args, context, scope, values)
}

/// Dispatches evaluated-argument calls for the `fscanf` filesystem builtin through the area dispatcher.
pub(in crate::interpreter) fn eval_fscanf_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if evaluated_args.len() < 2 {
        return Err(EvalStatus::RuntimeFatal);
    }
    eval_fscanf_result(evaluated_args[0], evaluated_args[1], context, values)
}

/// Evaluates PHP `fscanf($stream, $format, ...$vars)` over eval expressions.
pub(in crate::interpreter) fn eval_builtin_fscanf(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if args.len() < 2 {
        return Err(EvalStatus::RuntimeFatal);
    }
    let args: Vec<_> = args.iter().collect();
    with_eval_operands(&args, context, scope, values, |args, context, _, values| {
        eval_fscanf_declared_values_result(args, context, values)
    })
}

/// Reads one line from a stream and scans it with the eval `sscanf()` subset.
pub(in crate::interpreter) fn eval_fscanf_result(
    stream: RuntimeCellHandle,
    format: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let id = eval_stream_resource_id(stream, values)?;
    let Some(line) = context
        .stream_resources_mut()
        .read_line(id, usize::MAX, None, true, true)
    else {
        return values.bool_value(false);
    };
    eval_sscanf_bytes_result(&line, format, values)
}
