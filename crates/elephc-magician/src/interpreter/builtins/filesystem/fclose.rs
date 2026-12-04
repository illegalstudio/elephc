//! Purpose:
//! Declarative eval registry entry for `fclose`.
//!
//! Called from:
//! - `crate::interpreter::builtins::filesystem`.
//!
//! Key details:
//! - Runtime dispatch is declared here and delegated through the unary stream helper.

eval_builtin! {
    contract: "fclose",
    area: Filesystem,
    direct: Filesystem,
    values: Filesystem,
}

use super::super::super::*;
use super::*;
use super::user_wrapper_streams::{UserWrapperRetirement, eval_retire_user_wrapper_stream};

/// Dispatches direct eval calls for the `fclose` filesystem builtin through the area dispatcher.
pub(in crate::interpreter) fn eval_fclose_declared_call(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_builtin_fclose(args, context, scope, values)
}

/// Dispatches evaluated-argument calls for the `fclose` filesystem builtin through the area dispatcher.
pub(in crate::interpreter) fn eval_fclose_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match evaluated_args {
        [stream] => eval_fclose_result(*stream, context, values),
        _ => Err(EvalStatus::RuntimeFatal),
    }
}

/// Evaluates PHP `fclose($stream)` over one eval expression.
pub(in crate::interpreter) fn eval_builtin_fclose(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [stream] = args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    with_eval_operands(&[stream], context, scope, values, |args, context, _, values| {
        eval_fclose_result(args[0], context, values)
    })
}

/// Closes one materialized stream resource and returns whether it succeeded.
pub(in crate::interpreter) fn eval_fclose_result(
    stream: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let id = eval_stream_resource_id(stream, values)?;
    with_stream_origin(id, context, |context| {
        if context.stream_resources().wrapper_operation_blocks_close(id) {
            values.warning("fclose(): cannot close the provided stream, as it must not be manually closed")?;
            return values.bool_value(false);
        }
        if eval_retire_user_wrapper_stream(id, UserWrapperRetirement::ExplicitClose(stream), context, values)? {
            return values.bool_value(true);
        }
        let closed = context.stream_resources_mut().close(id);
        if closed { values.resource_closed(stream)?; }
        values.bool_value(closed)
    })
}
