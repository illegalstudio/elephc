//! Purpose:
//! Eval registry entry and implementation for `fpow` (PHP 8.4).
//!
//! Called from:
//! - `crate::interpreter::builtins::hooks`.
//!
//! Key details:
//! - Both arguments are coerced through eval numeric semantics.
//! - The value comes from libm `pow`, the routine compiled code calls: IEEE 754 results,
//!   never a `DivisionByZeroError`.

use super::super::super::*;

eval_builtin! {
    contract: "fpow",
    area: Math,
    direct: Fpow,
    values: Fpow,
}

/// Evaluates PHP `fpow()` over two eval expressions.
pub(in crate::interpreter) fn eval_builtin_fpow(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [num, exponent] = args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    let num = eval_expr(num, context, scope, values)?;
    let exponent = eval_expr(exponent, context, scope, values)?;
    eval_fpow_result(num, exponent, values)
}

/// Applies PHP `fpow()` to two already evaluated values.
pub(in crate::interpreter) fn eval_fpow_result(
    num: RuntimeCellHandle,
    exponent: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let num = eval_float_value(num, values)?;
    let exponent = eval_float_value(exponent, values)?;
    // SAFETY: libm `pow` is a pure function of two `f64` values with no preconditions.
    values.float(unsafe { libm_pow(num, exponent) })
}
