//! Purpose:
//! Eval registry entry and implementation for `exit`.
//!
//! Called from:
//! - `crate::interpreter::builtins::core`.
//!
//! Key details:
//! - The helper ends the program as compiled `exit` does: see `eval_process_exit`.

use super::super::super::*;
eval_builtin! {
    contract: "exit",
    area: Core,
    direct: Core,
    values: Core,
}

/// Evaluates direct `exit` calls from unevaluated EvalIR arguments.
pub(in crate::interpreter) fn eval_builtin_exit(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let status = match args {
        [] => Some(0),
        [status] => {
            let status = eval_expr(status, context, scope, values)?;
            eval_exit_status_value(&[status], values)?
        }
        _ => return Err(EvalStatus::RuntimeFatal),
    };
    eval_process_exit(status, values)
}

/// Evaluates by-value `exit` calls from already materialized arguments.
pub(in crate::interpreter) fn eval_exit_values_result(
    evaluated_args: &[RuntimeCellHandle],
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let status = eval_exit_status_value(evaluated_args, values)?;
    eval_process_exit(status, values)
}

/// Reads the PHP process status of `exit` and `die`, or `None` for a string, which is printed and
/// leaves the status as it is.
pub(in crate::interpreter) fn eval_exit_status_value(
    evaluated_args: &[RuntimeCellHandle],
    values: &mut impl RuntimeValueOps,
) -> Result<Option<i64>, EvalStatus> {
    match evaluated_args {
        [] => Ok(Some(0)),
        [status] => {
            let tag = values.type_tag(*status)?;
            if tag == EVAL_TAG_STRING {
                values.echo(*status)?;
                Ok(None)
            } else if tag == EVAL_TAG_NULL {
                // PHP 8's `string|int` status deprecates a null before exiting with 0.
                values.warning(
                    "Deprecated: exit(): Passing null to parameter #1 ($status) of type string|int is deprecated\n",
                )?;
                Ok(Some(0))
            } else {
                eval_int_value(*status, values).map(Some)
            }
        }
        _ => Err(EvalStatus::RuntimeFatal),
    }
}

/// Set to 1 by a `--web` handler's prologue (the compiled program stores it through the C
/// name): there `exit()` ends the request, so the interpreter hands it back to the host as
/// [`EvalStatus::Exit`] instead of ending the program. Zero everywhere else.
#[no_mangle]
#[allow(non_upper_case_globals)]
pub static mut elephc_eval_exit_unwinds: u64 = 0;

/// Ends the program with `status`, `None` leaving the exit status as it is.
///
/// A `--web` host gets [`EvalStatus::Exit`]. An executable unwinds like an exception that no
/// `catch` or `finally` handles, so its variables run their destructors. Elsewhere the process
/// ends here, with the status clamped to `i32`.
pub(in crate::interpreter) fn eval_process_exit(
    status: Option<i64>,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    // SAFETY: a plain word read; the host stores it once, before any eval runs.
    if unsafe { core::ptr::read_volatile(core::ptr::addr_of!(elephc_eval_exit_unwinds)) } != 0 {
        return Err(EvalStatus::Exit);
    }
    values.throw_exit_marker(status)?;
    let status = status.unwrap_or(0).clamp(i64::from(i32::MIN), i64::from(i32::MAX));
    std::process::exit(status as i32)
}
