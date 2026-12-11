//! Purpose:
//! Eval registry entry and implementation for `atanh`.
//!
//! Called from:
//! - `crate::interpreter::builtins::hooks`.
//!
//! Key details:
//! - The argument is coerced through eval numeric semantics.
//! - The value comes from libm `atanh`, the routine compiled code calls, so both
//!   backends return the same bits.

use super::super::super::*;

eval_builtin! {
    contract: "atanh",
    area: Math,
    direct: Atanh,
    values: Atanh,
}

/// Evaluates PHP `atanh()` over one eval expression.
pub(in crate::interpreter) fn eval_builtin_atanh(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [num] = args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    let num = eval_expr(num, context, scope, values)?;
    eval_atanh_result(num, values)
}

/// Applies PHP `atanh()` to one already evaluated value.
pub(in crate::interpreter) fn eval_atanh_result(
    num: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let num = eval_float_value(num, values)?;
    // SAFETY: libm `atanh` is a pure function of one `f64` with no preconditions.
    values.float(unsafe { libm_atanh(num) })
}
