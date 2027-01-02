//! Purpose:
//! Declarative eval registry entry for `rename`.
//!
//! Called from:
//! - `crate::interpreter::builtins::filesystem`.
//!
//! Key details:
//! - Runtime dispatch is declared here and delegated through the binary path operation helper.

eval_builtin! {
    contract: "rename",
    area: Filesystem,
    direct: Filesystem,
    values: Filesystem,
}

use super::path_context::{eval_path_arguments, eval_with_path_context};
use super::super::super::*;

/// Dispatches direct eval calls for the `rename` filesystem builtin through the area dispatcher.
pub(in crate::interpreter) fn eval_rename_declared_call(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let args = eval_path_arguments(args, context, scope, values)?;
    eval_rename_declared_values_result(&args, context, values)
}

/// Dispatches evaluated-argument calls for the `rename` filesystem builtin through the area dispatcher.
pub(in crate::interpreter) fn eval_rename_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_with_path_context("rename", 3, evaluated_args, context, values, |args, context, values| match args {
        [from, to] => super::copy::eval_binary_path_bool_result("rename", *from, *to, context, values),
        _ => Err(EvalStatus::RuntimeFatal),
    })
}
