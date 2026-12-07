//! Purpose:
//! Eval registry entry and implementation for `expm1`.
//!
//! Called from:
//! - `crate::interpreter::builtins::hooks`.
//!
//! Key details:
//! - The argument is coerced through eval numeric semantics.
//! - The value comes from libm `expm1`, the routine compiled code calls, so both
//!   backends return the same bits.

use super::super::super::*;

eval_builtin! {
    contract: "expm1",
    area: Math,
    direct: Expm1,
    values: Expm1,
}

/// Evaluates PHP `expm1()` over one eval expression.
pub(in crate::interpreter) fn eval_builtin_expm1(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [num] = args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    let num = eval_expr(num, context, scope, values)?;
    eval_expm1_result(num, values)
}

/// Applies PHP `expm1()` to one already evaluated value.
pub(in crate::interpreter) fn eval_expm1_result(
    num: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let num = eval_float_value(num, values)?;
    values.float(num.exp_m1())
}
