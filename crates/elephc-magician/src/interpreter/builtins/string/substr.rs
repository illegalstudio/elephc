//! Purpose:
//! Declarative eval registry entry for `substr`.
//!
//! Called from:
//! - `crate::interpreter::builtins::string`.
//!
//! Key details:
//! - Runtime dispatch is declared here and implemented through the substring hook.

eval_builtin! {
    contract: "substr",
    area: String,
    direct: Substr,
    values: Substr,
}

use super::super::super::*;

/// Evaluates PHP's `substr(...)` over one eval string, offset, and optional length.
pub(in crate::interpreter) fn eval_builtin_substr(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match args {
        [value, offset] => {
            with_eval_operands(&[value, offset], context, scope, values, |operands, _, _, values| {
                eval_substr_result(operands[0], operands[1], None, values)
            })
        }
        [value, offset, length] => {
            with_eval_operands(&[value, offset, length], context, scope, values, |operands, _, _, values| {
                let value = operands[0];
                let offset = operands[1];
                let length = operands[2];
                eval_substr_result(value, offset, Some(length), values)
            })
        }
        _ => Err(EvalStatus::RuntimeFatal),
    }
}

/// Slices a PHP byte string using PHP `substr()` offset and length rules.
pub(in crate::interpreter) fn eval_substr_result(
    value: RuntimeCellHandle,
    offset: RuntimeCellHandle,
    length: Option<RuntimeCellHandle>,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let bytes = values.string_bytes(value)?;
    let total = i64::try_from(bytes.len()).map_err(|_| EvalStatus::RuntimeFatal)?;
    let offset = eval_int_value(offset, values)?;
    let start = if offset < 0 {
        (total + offset).max(0)
    } else {
        offset.min(total)
    };
    let end = match length {
        None => total,
        Some(length) if values.is_null(length)? => total,
        Some(length) => {
            let length = eval_int_value(length, values)?;
            if length < 0 {
                (total + length).max(0)
            } else {
                start.saturating_add(length).min(total)
            }
        }
    };
    let end = end.max(start);
    let start = usize::try_from(start).map_err(|_| EvalStatus::RuntimeFatal)?;
    let end = usize::try_from(end).map_err(|_| EvalStatus::RuntimeFatal)?;
    values.string_bytes_value(&bytes[start..end])
}
