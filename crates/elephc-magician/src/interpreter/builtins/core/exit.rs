//! Purpose:
//! Eval registry entry and implementation for `exit`.
//!
//! Called from:
//! - `crate::interpreter::builtins::core`.
//!
//! Key details:
//! - The helper terminates the host process to match elephc's compiled behavior.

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
        [] => 0,
        [status] => {
            let status = eval_expr(status, context, scope, values)?;
            eval_exit_status_value(&[status], values)?
        }
        _ => return Err(EvalStatus::RuntimeFatal),
    };
    eval_process_exit(status)
}

/// Evaluates by-value `exit` calls from already materialized arguments.
pub(in crate::interpreter) fn eval_exit_values_result(
    evaluated_args: &[RuntimeCellHandle],
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let status = eval_exit_status_value(evaluated_args, values)?;
    eval_process_exit(status)
}

/// Reads the optional PHP integer process status for `exit` and `die`.
pub(in crate::interpreter) fn eval_exit_status_value(
    evaluated_args: &[RuntimeCellHandle],
    values: &mut impl RuntimeValueOps,
) -> Result<i64, EvalStatus> {
    match evaluated_args {
        [] => Ok(0),
        [status] => {
            let tag = values.type_tag(*status)?;
            if tag == EVAL_TAG_STRING {
                values.echo(*status)?;
                Ok(0)
            } else if tag == EVAL_TAG_NULL {
                // PHP 8's `string|int` status deprecates a null before exiting with 0.
                values.warning(
                    "Deprecated: exit(): Passing null to parameter #1 ($status) of type string|int is deprecated\n",
                )?;
                Ok(0)
            } else {
                eval_int_value(*status, values)
            }
        }
        _ => Err(EvalStatus::RuntimeFatal),
    }
}

/// Set to 1 by a `--web` handler's prologue (the compiled program stores it through the C
/// name): there `exit()` ends the request, so the interpreter hands it back to the host as
/// [`EvalStatus::Exit`] instead of ending the process. Zero everywhere else.
#[no_mangle]
#[allow(non_upper_case_globals)]
pub static mut elephc_eval_exit_unwinds: u64 = 0;

/// Terminates the current process with the PHP integer status clamped to `i32`, or, when the
/// host ends requests on exit, returns [`EvalStatus::Exit`] so it can unwind the request.
pub(in crate::interpreter) fn eval_process_exit(
    status: i64,
) -> Result<RuntimeCellHandle, EvalStatus> {
    // SAFETY: a plain word read; the host stores it once, before any eval runs.
    if unsafe { elephc_memoir::runtime_pointer::read_volatile_i64(core::ptr::addr_of!(elephc_eval_exit_unwinds).cast()) } != 0 {
        return Err(EvalStatus::Exit);
    }
    let status = i32::try_from(status).unwrap_or_else(|_| {
        if status.is_negative() {
            i32::MIN
        } else {
            i32::MAX
        }
    });
    std::process::exit(status)
}
