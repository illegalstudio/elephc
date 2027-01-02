//! Purpose:
//! Eval registry entry and implementation for `preg_quote`.
//!
//! Called from:
//! - `crate::interpreter::builtins::hooks`.
//!
//! Key details:
//! - Mirrors php-src's `preg_quote` switch byte-for-byte, so eval and compiled output stay
//!   identical for binary input: the 21 metacharacters take a backslash prefix, NUL bytes
//!   become the four bytes `\000`, and the first byte of a non-null delimiter takes a
//!   backslash prefix too.
//! - The switch order is php-src's — metacharacters, then NUL, then the delimiter — so a
//!   delimiter that is itself a metacharacter or NUL never double-escapes, and an absent,
//!   `null`, or empty delimiter escapes nothing extra.

use super::super::super::*;

/// Bytes PHP's `preg_quote` prefixes with a backslash (php-src's switch verbatim).
const PREG_QUOTE_ESCAPED: &[u8] = b".\\+*?[^]$(){}=!<>|:-#";

eval_builtin! {
    contract: "preg_quote",
    area: Regex,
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
    let evaluated = args
        .iter()
        .map(|arg| eval_expr(arg, context, scope, values))
        .collect::<Result<Vec<_>, _>>()?;
    eval_preg_quote_values_result(&evaluated, values)
}

/// Dispatches by-value `preg_quote()` calls after argument binding.
pub(in crate::interpreter) fn eval_preg_quote_values_result(
    evaluated_args: &[RuntimeCellHandle],
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let (subject, delimiter) = match evaluated_args {
        [subject] => (*subject, None),
        [subject, delimiter] => (*subject, Some(*delimiter)),
        _ => return Err(EvalStatus::RuntimeFatal),
    };
    // php-src reads only the first delimiter byte; a null or empty delimiter reads NUL and
    // therefore escapes nothing extra.
    let delimiter_byte = match delimiter {
        Some(value) if values.type_tag(value)? != EVAL_TAG_NULL => {
            values.string_bytes(value)?.first().copied()
        }
        _ => None,
    };
    let subject_bytes = values.string_bytes(subject)?;
    values.string_bytes_value(&eval_preg_quote_bytes(&subject_bytes, delimiter_byte))
}

/// Escapes `bytes` the way php-src's `preg_quote` does, plus the optional delimiter byte.
pub(in crate::interpreter) fn eval_preg_quote_bytes(bytes: &[u8], delimiter: Option<u8>) -> Vec<u8> {
    let mut output = Vec::with_capacity(bytes.len());
    for &byte in bytes {
        if PREG_QUOTE_ESCAPED.contains(&byte) {
            output.push(b'\\');
            output.push(byte);
        } else if byte == 0 {
            output.extend_from_slice(b"\\000");
        } else if Some(byte) == delimiter {
            output.push(b'\\');
            output.push(byte);
        } else {
            output.push(byte);
        }
    }
    output
}
