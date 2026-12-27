//! Purpose:
//! Eval registry entry and implementation wrapper for `system`.
//!
//! Called from:
//! - `crate::interpreter::builtins::network_env` direct and by-value dispatch.
//!
//! Key details:
//! - Command execution delegates to the shell runner owned by `exec`.

use super::*;

eval_builtin! {
    contract: "system",
    area: NetworkEnv,
    direct: none,
    values: NetworkEnv,
}


/// Evaluates already materialized `system()` command arguments.
pub(in crate::interpreter) fn eval_system_result(
    command: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_process_command_result("system", command, values)
}
