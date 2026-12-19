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
    let mut evaluated_args = Vec::with_capacity(args.len());
    for arg in args {
        evaluated_args.push(eval_expr(arg, context, scope, values)?);
    }
    eval_gzdecode_result(&evaluated_args, context, values)
}

/// Applies PHP `gzdecode(...)` to already evaluated arguments.
pub(in crate::interpreter) fn eval_gzdecode_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if let [_, max_length] = evaluated_args {
        if eval_int_value(*max_length, values)? < 0 {
            return eval_throw_builtin_value_error(
                "gzdecode(): Argument #2 ($max_length) must be greater than or equal to 0",
                context,
                values,
            );
        }
    }
    super::gzcompress::eval_gzip_named_result("gzdecode", evaluated_args, values)
}
