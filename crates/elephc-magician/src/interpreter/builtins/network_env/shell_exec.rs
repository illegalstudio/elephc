//! Purpose:
//! Eval registry entry and implementation for `shell_exec`.
//!
//! Called from:
//! - `crate::interpreter::builtins::network_env` direct and by-value dispatch.
//!
//! Key details:
//! - Command execution delegates to the shell runner owned by `exec`.

use super::exec::{eval_shell_command_bytes, eval_shell_command_output};
use super::*;

eval_builtin! {
    contract: "shell_exec",
    area: NetworkEnv,
    direct: NetworkEnv,
    values: NetworkEnv,
}

/// Evaluates `shell_exec($command)` over one eval expression.
pub(in crate::interpreter) fn eval_builtin_shell_exec(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [command] = args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    let command = eval_expr(command, context, scope, values)?;
    eval_shell_exec_result(command, context, values)
}

/// Evaluates already materialized `shell_exec()` command arguments.
pub(in crate::interpreter) fn eval_shell_exec_result(
    command: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let command = eval_shell_command_bytes("shell_exec", command, context, values)?;
    eval_shell_exec_outcome_result(eval_shell_command_output(&command), values)
}

/// Returns the whole output, or `false` after a warning naming the operating-system error.
pub(in crate::interpreter) fn eval_shell_exec_outcome_result(
    outcome: EvalShellOutcome,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match outcome {
        EvalShellOutcome::Ran(output, _) => values.string_bytes_value(&output),
        EvalShellOutcome::SpawnFailed(error) => {
            values.warning(&format!("shell_exec(): Unable to start process: {error}"))?;
            values.bool_value(false)
        }
        EvalShellOutcome::OutputFailed(error) => {
            values.warning(&format!("shell_exec(): Unable to collect process output: {error}"))?;
            values.bool_value(false)
        }
    }
}
