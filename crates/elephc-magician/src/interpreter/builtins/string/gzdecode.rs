//! Purpose:
//! Declarative eval registry entry for `gzdecode`.
//!
//! Called from:
//! - `crate::interpreter::builtins::string`.
//!
//! Key details:
//! - Runtime dispatch is declared here and implemented through the gzip/zlib hook.

eval_builtin! {
    contract: "gzdecode",
    area: String,
    direct: Gzip,
    values: Gzip,
}

use super::super::super::*;

/// Evaluates PHP `gzdecode(...)` over eval expressions.
pub(in crate::interpreter) fn eval_builtin_gzdecode(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    super::gzcompress::eval_builtin_gzip_named("gzdecode", args, context, scope, values)
}

/// Applies PHP `gzdecode(...)` to already evaluated arguments.
pub(in crate::interpreter) fn eval_gzdecode_result(
    evaluated_args: &[RuntimeCellHandle],
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    super::gzcompress::eval_gzip_named_result("gzdecode", evaluated_args, values)
}
