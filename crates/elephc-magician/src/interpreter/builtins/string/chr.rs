//! Purpose:
//! Declarative eval registry entry for `chr`.
//!
//! Called from:
//! - `crate::interpreter::builtins::string`.
//!
//! Key details:
//! - Runtime dispatch is declared here and implemented through the existing byte-string hook.

eval_builtin! {
    contract: "chr",
    area: String,
    direct: Chr,
    values: Chr,
}

use super::super::super::*;

/// Evaluates PHP's `chr(...)` over one eval expression.
pub(in crate::interpreter) fn eval_builtin_chr(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [value] = args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    with_eval_operands(&[value], context, scope, values, |operands, _, _, values| {
        eval_chr_result(operands[0], values)
    })
}

/// Converts one eval value to a PHP integer and returns the low byte as a string.
pub(in crate::interpreter) fn eval_chr_result(
    value: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let value = eval_int_value(value, values)?;
    values.string_bytes_value(&[value as u8])
}
