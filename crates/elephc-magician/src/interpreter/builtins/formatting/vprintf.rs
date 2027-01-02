//! Purpose:
//! Eval registry entry and implementation for `vprintf`.
//!
//! Called from:
//! - `crate::interpreter::builtins::hooks`.
//!
//! Key details:
//! - `vprintf()` reuses `sprintf` byte formatting and `vsprintf` argument-array
//!   expansion, then echoes the result and returns its byte count.

use super::super::super::*;

eval_builtin! {
    contract: "vprintf",
    area: Formatting,
    direct: Vprintf,
    values: Vprintf,
}

/// Evaluates direct positional `vprintf()` calls in source order.
pub(in crate::interpreter) fn eval_builtin_vprintf(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let mut evaluated_args = Vec::with_capacity(args.len());
    for arg in args {
        evaluated_args.push(eval_expr(arg, context, scope, values)?);
    }
    // The evaluated argument handles are owned by this dispatcher (borrow-marked
    // reads no-op on release) and are retired once the call no longer needs them.
    let result = eval_vprintf_result(&evaluated_args, context, values);
    let mut cleanup = Ok(());
    for handle in evaluated_args {
        let released = release_expr_result(handle, context, values);
        if cleanup.is_ok() {
            cleanup = released;
        }
    }
    result.and_then(|result| cleanup.map(|()| result))
}

/// Formats `vprintf()` array arguments, echoes the result, and returns its byte count.
pub(in crate::interpreter) fn eval_vprintf_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [format, array] = evaluated_args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    let format = values.string_bytes(*format)?;
    let format_args = super::vsprintf::eval_sprintf_argument_array_values(*array, context, values)?;
    // The argument reads are owned by this call; eval_sprintf_bytes borrows them.
    let result = (|| {
        let output = super::sprintf::eval_sprintf_bytes(&format, &format_args, context, values)?;
        let len = i64::try_from(output.len()).map_err(|_| EvalStatus::RuntimeFatal)?;
        let output = values.string_bytes_value(&output)?;
        values.echo(output)?;
        values.int(len)
    })();
    let mut cleanup = Ok(());
    for arg in format_args {
        let released = release_expr_result(arg, context, values);
        if cleanup.is_ok() {
            cleanup = released;
        }
    }
    result.and_then(|result| cleanup.map(|()| result))
}
