//! Purpose:
//! Eval registry entry and implementation for `preg_quote`.
//!
//! Called from:
//! - `crate::interpreter::builtins::hooks`.
//!
//! Key details:
//! - Escapes exactly the metacharacter set php-src's `preg_quote()` escapes,
//!   plus the optional delimiter character.

use super::super::super::*;
use super::super::spec::EvalBuiltinDefaultValue;

eval_builtin! {
    name: "preg_quote",
    area: Regex,
    params: [
        string,
        delimiter = EvalBuiltinDefaultValue::Null,
    ],
    direct: PregQuote,
    values: PregQuote,
}

/// Evaluates PHP `preg_quote()` over eval expressions.
pub(in crate::interpreter) fn eval_builtin_preg_quote(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match args {
        [string] => {
            let string = eval_expr(string, context, scope, values)?;
            eval_preg_quote_result(string, None, values)
        }
        [string, delimiter] => {
            let string = eval_expr(string, context, scope, values)?;
            let delimiter = eval_expr(delimiter, context, scope, values)?;
            eval_preg_quote_result(string, Some(delimiter), values)
        }
        _ => Err(EvalStatus::RuntimeFatal),
    }
}

/// Escapes regex metacharacters in one string, optionally escaping a delimiter.
pub(in crate::interpreter) fn eval_preg_quote_result(
    string: RuntimeCellHandle,
    delimiter: Option<RuntimeCellHandle>,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let string = values.string_bytes(string)?;
    let delimiter = match delimiter {
        Some(delimiter) if !values.is_null(delimiter)? => Some(values.string_bytes(delimiter)?),
        _ => None,
    };
    let delimiter = delimiter.and_then(|bytes| bytes.first().copied());
    let mut result = Vec::with_capacity(string.len());
    for byte in &string {
        match *byte {
            b'.' | b'\\' | b'+' | b'*' | b'?' | b'[' | b'^' | b']' | b'$' | b'(' | b')'
            | b'{' | b'}' | b'=' | b'!' | b'>' | b'<' | b'|' | b':' | b'-' | b'#' => {
                result.push(b'\\');
                result.push(*byte);
            }
            0 => {
                result.extend_from_slice(b"\\000");
            }
            byte if Some(byte) == delimiter => {
                result.push(b'\\');
                result.push(byte);
            }
            byte => result.push(byte),
        }
    }
    values.string_bytes_value(&result)
}

/// Dispatches by-value `preg_quote()` calls after argument binding.
pub(in crate::interpreter) fn eval_preg_quote_values_result(
    evaluated_args: &[RuntimeCellHandle],
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match evaluated_args {
        [string] => eval_preg_quote_result(*string, None, values),
        [string, delimiter] => eval_preg_quote_result(*string, Some(*delimiter), values),
        _ => Err(EvalStatus::RuntimeFatal),
    }
}
