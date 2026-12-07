//! Purpose:
//! Eval registry entry and implementation for `acosh`.
//!
//! Called from:
//! - `crate::interpreter::builtins::hooks`.
//!
//! Key details:
//! - The argument is coerced through eval numeric semantics.
//! - The value comes from libm `acosh`, the routine compiled code calls, so both
//!   backends return the same bits.

use super::super::super::*;

eval_builtin! {
    contract: "acosh",
    area: Math,
    direct: Acosh,
    values: Acosh,
}

/// Evaluates PHP `acosh()` over one eval expression.
pub(in crate::interpreter) fn eval_builtin_acosh(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [num] = args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    let num = eval_expr(num, context, scope, values)?;
    eval_acosh_result(num, values)
}

/// Applies PHP `acosh()` to one already evaluated value.
pub(in crate::interpreter) fn eval_acosh_result(
    num: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let num = eval_float_value(num, values)?;
    // SAFETY: libm `acosh` is a pure function of one `f64` with no preconditions.
    values.float(unsafe { libm_acosh(num) })
}
