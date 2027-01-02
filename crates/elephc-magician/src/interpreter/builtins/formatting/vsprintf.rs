//! Purpose:
//! Eval registry entry and implementation for `vsprintf`.
//!
//! Called from:
//! - `crate::interpreter::builtins::hooks`.
//!
//! Key details:
//! - `vsprintf()` owns array-to-argument expansion for printf-family vector
//!   calls. `vprintf()` reuses that expansion from this file.

use super::super::super::*;

eval_builtin! {
    contract: "vsprintf",
    area: Formatting,
    direct: Vsprintf,
    values: Vsprintf,
}

/// Evaluates direct positional `vsprintf()` calls in source order.
pub(in crate::interpreter) fn eval_builtin_vsprintf(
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
    let result = eval_vsprintf_result(&evaluated_args, context, values);
    let mut cleanup = Ok(());
    for handle in evaluated_args {
        let released = release_expr_result(handle, context, values);
        if cleanup.is_ok() {
            cleanup = released;
        }
    }
    result.and_then(|result| cleanup.map(|()| result))
}

/// Formats `vsprintf()` array arguments and returns the resulting PHP string.
pub(in crate::interpreter) fn eval_vsprintf_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [format, array] = evaluated_args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    let format = values.string_bytes(*format)?;
    let format_args = eval_sprintf_argument_array_values(*array, context, values)?;
    // The argument reads are owned by this call; eval_sprintf_bytes borrows them.
    let result = super::sprintf::eval_sprintf_bytes(&format, &format_args, context, values)
        .and_then(|output| values.string_bytes_value(&output));
    let mut cleanup = Ok(());
    for arg in format_args {
        let released = release_expr_result(arg, context, values);
        if cleanup.is_ok() {
            cleanup = released;
        }
    }
    result.and_then(|result| cleanup.map(|()| result))
}

/// Reads `vsprintf()` values in PHP array iteration order while ignoring keys.
///
/// The returned value handles are owned by the caller; the iteration keys are
/// retired here as pure temporaries.
pub(in crate::interpreter) fn eval_sprintf_argument_array_values(
    array: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Vec<RuntimeCellHandle>, EvalStatus> {
    if !values.is_array_like(array)? {
        return Err(EvalStatus::RuntimeFatal);
    }
    let len = values.array_len(array)?;
    let mut args = Vec::with_capacity(len);
    for position in 0..len {
        let key = values.array_iter_key(array, position)?;
        let value = values.array_get(array, key);
        let released = release_expr_result(key, context, values);
        args.push(value?);
        released?;
    }
    Ok(args)
}
