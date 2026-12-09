//! Purpose:
//! Declarative eval registry entry for `parse_ini_string`.
//!
//! Called from:
//! - `crate::interpreter::builtins::filesystem`.
//!
//! Key details:
//! - Direct and values dispatch share one implementation in `super::parse_ini`.

eval_builtin! {
    contract: "parse_ini_string",
    area: Filesystem,
    direct: ParseIni,
    values: ParseIni,
}

use super::super::super::*;

/// Evaluates PHP's `parse_ini_string(...)` over source expressions.
pub(in crate::interpreter) fn eval_builtin_parse_ini_string(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    super::parse_ini::eval_parse_ini_named("parse_ini_string", args, context, scope, values)
}
