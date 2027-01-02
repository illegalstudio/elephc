//! Purpose:
//! Declarative eval registry entry for `vfprintf`.
//!
//! Called from:
//! - `crate::interpreter::builtins::filesystem`.
//!
//! Key details:
//! - Runtime dispatch is declared here and delegated through the vprintf-family stream write helper.

eval_builtin! {
    contract: "vfprintf",
    area: Filesystem,
    direct: Filesystem,
    values: Filesystem,
}

use super::super::super::*;

/// Dispatches direct eval calls for the `vfprintf` filesystem builtin through the area dispatcher.
pub(in crate::interpreter) fn eval_vfprintf_declared_call(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_builtin_vfprintf(args, context, scope, values)
}

/// Dispatches evaluated-argument calls for the `vfprintf` filesystem builtin through the area dispatcher.
pub(in crate::interpreter) fn eval_vfprintf_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match evaluated_args {
        [stream, format, array] => eval_vfprintf_result(*stream, *format, *array, context, values),
        _ => Err(EvalStatus::RuntimeFatal),
    }
}

/// Evaluates PHP `vfprintf($stream, $format, $values)` over eval expressions.
pub(in crate::interpreter) fn eval_builtin_vfprintf(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [stream, format, array] = args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    let stream = eval_expr(stream, context, scope, values)?;
    let format = eval_expr(format, context, scope, values)?;
    let array = eval_expr(array, context, scope, values)?;
    // The evaluated argument handles are owned by this dispatcher (borrow-marked
    // reads no-op on release) and are retired once the call no longer needs them.
    let result = eval_vfprintf_result(stream, format, array, context, values);
    let released = release_expr_result(stream, context, values)
        .and_then(|()| release_expr_result(format, context, values))
        .and_then(|()| release_expr_result(array, context, values));
    result.and_then(|result| released.map(|()| result))
}

/// Formats and writes `vfprintf()` array arguments to a materialized stream resource.
pub(in crate::interpreter) fn eval_vfprintf_result(
    stream: RuntimeCellHandle,
    format: RuntimeCellHandle,
    array: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let format_args = eval_sprintf_argument_array_values(array, context, values)?;
    // The argument reads are owned by this call; the fprintf path borrows them.
    let result = super::fprintf::eval_fprintf_result("vfprintf", stream, format, &format_args, context, values);
    let mut cleanup = Ok(());
    for arg in format_args {
        let released = release_expr_result(arg, context, values);
        if cleanup.is_ok() {
            cleanup = released;
        }
    }
    result.and_then(|result| cleanup.map(|()| result))
}
