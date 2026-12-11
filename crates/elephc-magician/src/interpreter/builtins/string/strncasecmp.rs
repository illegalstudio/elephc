//! Purpose:
//! Eval registry entry and implementation for PHP `strncasecmp`.
//!
//! Called from:
//! - `crate::interpreter::builtins::hooks` for direct and callable eval dispatch.
//!
//! Key details:
//! - Comparison folds ASCII bytes only and delegates length validation to the
//!   shared bounded string-comparison implementation.

use super::super::super::*;

eval_builtin! {
    contract: "strncasecmp",
    area: String,
    direct: StringCompare,
    values: StringCompare,
}

/// Evaluates PHP `strncasecmp(...)` arguments in source order.
pub(in crate::interpreter) fn eval_builtin_strncasecmp(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [left, right, length] = args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    with_eval_operands(&[left, right, length], context, scope, values, |operands, context, _, values| {
        let left = operands[0];
        let right = operands[1];
        let length = operands[2];
        eval_strncasecmp_result(left, right, length, context, values)
    })
}

/// Applies PHP `strncasecmp(...)` to already evaluated values.
pub(in crate::interpreter) fn eval_strncasecmp_result(
    left: RuntimeCellHandle,
    right: RuntimeCellHandle,
    length: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    super::strncmp::eval_string_ncompare_named_result(
        "strncasecmp",
        left,
        right,
        length,
        context,
        values,
    )
}
