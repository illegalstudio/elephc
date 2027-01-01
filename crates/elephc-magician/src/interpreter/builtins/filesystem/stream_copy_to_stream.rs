//! Purpose:
//! Declarative eval registry entry for `stream_copy_to_stream`.
//!
//! Called from:
//! - `crate::interpreter::builtins::filesystem`.
//!
//! Key details:
//! - Runtime dispatch is declared here and delegated through the stream copy helper.

eval_builtin! {
    contract: "stream_copy_to_stream",
    area: Filesystem,
    direct: Filesystem,
    values: Filesystem,
}

use super::super::super::*;
use super::super::host_streams::eval_read_host_stream_contents;
use super::*;

/// Dispatches direct eval calls for the `stream_copy_to_stream` filesystem builtin through the area dispatcher.
pub(in crate::interpreter) fn eval_stream_copy_to_stream_declared_call(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_builtin_stream_copy_to_stream(args, context, scope, values)
}

/// Dispatches evaluated-argument calls for the `stream_copy_to_stream` filesystem builtin through the area dispatcher.
pub(in crate::interpreter) fn eval_stream_copy_to_stream_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match evaluated_args {
        [from, to] => eval_stream_copy_to_stream_result(*from, *to, None, None, context, values),
        [from, to, length] => eval_stream_copy_to_stream_result(*from, *to, Some(*length), None, context, values),
        [from, to, length, offset] => eval_stream_copy_to_stream_result(*from, *to, Some(*length), Some(*offset), context, values),
        _ => Err(EvalStatus::RuntimeFatal),
    }
}

/// Evaluates PHP `stream_copy_to_stream($from, $to, $length = null, $offset = -1)`.
pub(in crate::interpreter) fn eval_builtin_stream_copy_to_stream(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if !(2..=4).contains(&args.len()) {
        return Err(EvalStatus::RuntimeFatal);
    }
    let from = eval_expr(&args[0], context, scope, values)?;
    let to = eval_expr(&args[1], context, scope, values)?;
    let length = match args.get(2) {
        Some(length) => Some(eval_expr(length, context, scope, values)?),
        None => None,
    };
    let offset = match args.get(3) {
        Some(offset) => Some(eval_expr(offset, context, scope, values)?),
        None => None,
    };
    eval_stream_copy_to_stream_result(from, to, length, offset, context, values)
}

/// Copies bytes between two materialized stream resources.
pub(in crate::interpreter) fn eval_stream_copy_to_stream_result(
    from: RuntimeCellHandle,
    to: RuntimeCellHandle,
    length: Option<RuntimeCellHandle>,
    offset: Option<RuntimeCellHandle>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let source = from;
    let from = eval_stream_resource_id(from, context, values)?;
    let to = eval_stream_resource_id(to, context, values)?;
    let length = eval_optional_stream_length(length, values)?;
    let offset = eval_optional_stream_offset(offset, values)?;
    if let Some(result) =
        eval_user_wrapper_stream_copy_to_stream_result(from, to, length, offset, context, values)?
    {
        return Ok(result);
    }
    let (bytes, _charge) = if crate::stream_resources::is_transformed_host_stream(from) {
        // Only the compiled reader applies the source's filter, TLS session and read-ahead.
        let length = match length {
            Some(length) => i64::try_from(length).map_err(|_| EvalStatus::RuntimeFatal)?,
            None => -1,
        };
        eval_read_host_stream_contents(source, length, offset.unwrap_or(-1), context, values)?
            .map_or((None, None), |(bytes, charge)| (Some(bytes), Some(charge)))
    } else {
        (context.stream_resources_mut().get_contents(from, length, offset), None)
    };
    let Some(bytes) = bytes else {
        return values.bool_value(false);
    };
    match eval_write_stream_bytes(to, &bytes, context, values)? {
        Some(Ok(written)) => values.int(i64::try_from(written).map_err(|_| EvalStatus::RuntimeFatal)?),
        _ => values.bool_value(false),
    }
}
