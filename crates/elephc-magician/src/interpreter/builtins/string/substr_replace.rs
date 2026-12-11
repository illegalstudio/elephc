//! Purpose:
//! Declarative eval registry entry for `substr_replace`.
//!
//! Called from:
//! - `crate::interpreter::builtins::string`.
//!
//! Key details:
//! - Runtime dispatch is declared here and implemented through the substring-replace hook.

eval_builtin! {
    contract: "substr_replace",
    area: String,
    direct: SubstrReplace,
    values: SubstrReplace,
}

use super::super::super::*;

/// Evaluates PHP's `substr_replace(...)` over eval scalar byte strings.
pub(in crate::interpreter) fn eval_builtin_substr_replace(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match args {
        [value, replace, offset] => {
            with_eval_operands(&[value, replace, offset], context, scope, values, |operands, _, _, values| {
                let value = operands[0];
                let replace = operands[1];
                let offset = operands[2];
                eval_substr_replace_result(value, replace, offset, None, values)
            })
        }
        [value, replace, offset, length] => {
            with_eval_operands(&[value, replace, offset, length], context, scope, values, |operands, _, _, values| {
                let value = operands[0];
                let replace = operands[1];
                let offset = operands[2];
                let length = operands[3];
                eval_substr_replace_result(value, replace, offset, Some(length), values)
            })
        }
        _ => Err(EvalStatus::RuntimeFatal),
    }
}

/// Replaces the byte range selected by PHP `substr_replace()` scalar rules.
pub(in crate::interpreter) fn eval_substr_replace_result(
    value: RuntimeCellHandle,
    replace: RuntimeCellHandle,
    offset: RuntimeCellHandle,
    length: Option<RuntimeCellHandle>,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let bytes = values.string_bytes(value)?;
    let replacement = values.string_bytes(replace)?;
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
                (total + length).max(start)
            } else {
                start.saturating_add(length).min(total)
            }
        }
    };
    let start = usize::try_from(start).map_err(|_| EvalStatus::RuntimeFatal)?;
    let end = usize::try_from(end).map_err(|_| EvalStatus::RuntimeFatal)?;
    let mut output = Vec::with_capacity(bytes.len() + replacement.len());
    output.extend_from_slice(&bytes[..start]);
    output.extend_from_slice(&replacement);
    output.extend_from_slice(&bytes[end..]);
    values.string_bytes_value(&output)
}
