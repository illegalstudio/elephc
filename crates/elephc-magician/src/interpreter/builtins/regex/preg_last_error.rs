//! Purpose:
//! Eval registry entries and implementations for `preg_last_error` and
//! `preg_last_error_msg`.
//!
//! Called from:
//! - `crate::interpreter::builtins::hooks`.
//!
//! Key details:
//! - Both read the engine's thread-local preg error code, mirroring PHP's
//!   per-request `PCRE_G(error_code)`.

use super::super::super::*;
use super::*;

eval_builtin! {
    name: "preg_last_error",
    area: Regex,
    params: [],
    direct: PregLastError,
    values: PregLastError,
}

eval_builtin! {
    name: "preg_last_error_msg",
    area: Regex,
    params: [],
    direct: PregLastErrorMsg,
    values: PregLastErrorMsg,
}

/// Evaluates PHP `preg_last_error()` over eval expressions.
pub(in crate::interpreter) fn eval_builtin_preg_last_error(
    args: &[EvalExpr],
    _context: &mut ElephcEvalContext,
    _scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if !args.is_empty() {
        return Err(EvalStatus::RuntimeFatal);
    }
    eval_preg_last_error_result(values)
}

/// Evaluates PHP `preg_last_error_msg()` over eval expressions.
pub(in crate::interpreter) fn eval_builtin_preg_last_error_msg(
    args: &[EvalExpr],
    _context: &mut ElephcEvalContext,
    _scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if !args.is_empty() {
        return Err(EvalStatus::RuntimeFatal);
    }
    eval_preg_last_error_msg_result(values)
}

/// Returns the last preg error code as an int.
pub(in crate::interpreter) fn eval_preg_last_error_result(
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    values.int(i64::from(eval_preg_last_error()))
}

/// Returns PHP's message for the last preg error code.
pub(in crate::interpreter) fn eval_preg_last_error_msg_result(
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let message = eval_preg_error_message(eval_preg_last_error());
    values.string(message)
}

/// Dispatches by-value `preg_last_error()` calls after argument binding.
pub(in crate::interpreter) fn eval_preg_last_error_values_result(
    evaluated_args: &[RuntimeCellHandle],
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if !evaluated_args.is_empty() {
        return Err(EvalStatus::RuntimeFatal);
    }
    eval_preg_last_error_result(values)
}

/// Dispatches by-value `preg_last_error_msg()` calls after argument binding.
pub(in crate::interpreter) fn eval_preg_last_error_msg_values_result(
    evaluated_args: &[RuntimeCellHandle],
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if !evaluated_args.is_empty() {
        return Err(EvalStatus::RuntimeFatal);
    }
    eval_preg_last_error_msg_result(values)
}
