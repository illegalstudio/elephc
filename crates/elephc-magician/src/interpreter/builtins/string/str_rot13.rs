//! Purpose:
//! Evaluates PHP `str_rot13` over arbitrary byte strings in Magician.
//!
//! Called from:
//! - The declarative eval builtin registry and its direct/value hooks.
//!
//! Key details:
//! - ASCII letters rotate while NUL, punctuation, and non-ASCII bytes remain intact.

eval_builtin! {
    contract: "str_rot13",
    area: String,
    direct: StrRot13,
    values: StrRot13,
}

use super::super::super::*;

/// Evaluates a direct `str_rot13(...)` call after resolving its one argument.
pub(in crate::interpreter) fn eval_builtin_str_rot13(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [value] = args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    let value = eval_owned_expr(value, context, scope, values)?;
    with_eval_cell_replacement(value, context, values, |input, _, values| {
        eval_str_rot13_result(input, values).map(Some)
    })?.ok_or(EvalStatus::RuntimeFatal)
}

/// Rotates ASCII letters in one evaluated PHP value and returns a byte string.
pub(in crate::interpreter) fn eval_str_rot13_result(
    value: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let mut bytes = values.string_bytes(value)?;
    for byte in &mut bytes {
        *byte = match *byte {
            b'A'..=b'M' | b'a'..=b'm' => *byte + 13,
            b'N'..=b'Z' | b'n'..=b'z' => *byte - 13,
            other => other,
        };
    }
    values.string_bytes_value(&bytes)
}
