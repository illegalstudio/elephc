//! Purpose:
//! Eval registry entry and implementation for `min`.
//!
//! Called from:
//! - `crate::interpreter::builtins::hooks`.
//!
//! Key details:
//! - Variadic inputs are evaluated in PHP source order before runtime comparison.

use super::super::super::*;

eval_builtin! {
    contract: "min",
    area: Math,
    direct: Min,
    values: Min,
}

/// Evaluates PHP `min()` over two or more eval expressions.
pub(in crate::interpreter) fn eval_builtin_min(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if args.len() < 2 {
        return Err(EvalStatus::RuntimeFatal);
    }
    let operands = args.iter().collect::<Vec<_>>();
    with_eval_operands(
        &operands,
        context,
        scope,
        values,
        |args, context, _, values| eval_min_result(args, context, values),
    )
}

/// Applies PHP `min()` to already evaluated values.
pub(in crate::interpreter) fn eval_min_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_min_max_selected(evaluated_args, EvalBinOp::Lt, context, values)
}
