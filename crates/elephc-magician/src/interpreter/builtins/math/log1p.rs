//! Purpose:
//! Eval registry entry and implementation for `log1p`.
//!
//! Called from:
//! - `crate::interpreter::builtins::hooks`.
//!
//! Key details:
//! - The argument is coerced through eval numeric semantics.
//! - The value comes from libm `log1p`, the routine compiled code calls, so both
//!   backends return the same bits.

use super::super::super::*;

eval_builtin! {
    contract: "log1p",
    area: Math,
    direct: Log1p,
    values: Log1p,
}

/// Evaluates PHP `log1p()` over one eval expression.
pub(in crate::interpreter) fn eval_builtin_log1p(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [num] = args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    let num = eval_expr(num, context, scope, values)?;
    eval_log1p_result(num, values)
}

/// Applies PHP `log1p()` to one already evaluated value.
pub(in crate::interpreter) fn eval_log1p_result(
    num: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let num = eval_float_value(num, values)?;
    values.float(num.ln_1p())
}
