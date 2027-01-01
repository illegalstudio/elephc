//! Purpose:
//! Shared scalar type helpers used by eval builtins and dynamic conversions.
//!
//! Called from:
//! - `crate::interpreter::builtins::types` and dynamic value conversion paths.
//!
//! Key details:
//! - PHP-visible symbol/introspection builtins live in their focused symbol
//!   builtin files; this module keeps cross-domain scalar predicates only.

use super::super::super::*;

/// Returns the PHP-visible type name for a concrete eval runtime tag.
pub(in crate::interpreter) fn eval_gettype_name(tag: u64) -> &'static str {
    match tag {
        EVAL_TAG_INT => "integer",
        EVAL_TAG_FLOAT => "double",
        EVAL_TAG_STRING => "string",
        EVAL_TAG_BOOL => "boolean",
        EVAL_TAG_ARRAY | EVAL_TAG_ASSOC => "array",
        EVAL_TAG_OBJECT => "object",
        EVAL_TAG_RESOURCE => "resource",
        EVAL_TAG_NULL => "NULL",
        _ => "NULL",
    }
}

/// Returns whether PHP reads the whole byte string as a number.
///
/// PHP's grammar is an optional sign, decimal digits with an optional fraction, and an optional
/// exponent, with whitespace allowed on both sides.
pub(in crate::interpreter) fn eval_is_numeric_string(bytes: &[u8]) -> bool {
    let bytes = eval_trim_numeric_whitespace(bytes);
    let unsigned = match bytes {
        [b'+' | b'-', rest @ ..] => rest,
        _ => bytes,
    };
    let whole = leading_digits(unsigned);
    let mut rest = &unsigned[whole..];
    let mut fraction = 0;
    if let [b'.', tail @ ..] = rest {
        fraction = leading_digits(tail);
        rest = &tail[fraction..];
    }
    if whole + fraction == 0 {
        return false;
    }
    if let [b'e' | b'E', tail @ ..] = rest {
        let exponent = match tail {
            [b'+' | b'-', digits @ ..] => digits,
            _ => tail,
        };
        let digits = leading_digits(exponent);
        return digits > 0 && digits == exponent.len();
    }
    rest.is_empty()
}

/// Returns the value of a numeric string PHP reads as an int: no fraction, no exponent, in range.
pub(in crate::interpreter) fn eval_integer_string_value(bytes: &[u8]) -> Option<i64> {
    std::str::from_utf8(eval_trim_numeric_whitespace(bytes)).ok()?.parse().ok()
}

/// Removes the whitespace PHP allows around a numeric string.
pub(in crate::interpreter) fn eval_trim_numeric_whitespace(bytes: &[u8]) -> &[u8] {
    let is_space = |byte: &u8| matches!(byte, b' ' | b'\t'..=b'\r');
    let start = bytes.iter().position(|byte| !is_space(byte)).unwrap_or(bytes.len());
    let end = bytes.iter().rposition(|byte| !is_space(byte)).map_or(start, |last| last + 1);
    &bytes[start..end]
}

/// Counts the ASCII digits at the start of a byte string.
fn leading_digits(bytes: &[u8]) -> usize {
    bytes.iter().take_while(|byte| byte.is_ascii_digit()).count()
}
