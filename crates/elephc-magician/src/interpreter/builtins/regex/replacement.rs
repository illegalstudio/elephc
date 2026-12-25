//! Purpose:
//! Expands PHP preg replacement backreferences against one regex capture set.
//!
//! Called from:
//! - `crate::interpreter::builtins::regex::replace`.
//!
//! Key details:
//! - Supports `$n`, `${n}`, and `\n` capture references without allocating
//!   intermediate runtime cells.

use super::super::super::*;
use super::*;

/// Appends one replacement string after expanding `$n`, `${n}`, and `\n` captures.
pub(in crate::interpreter) fn eval_preg_expand_replacement(
    regex: &Regex,
    replacement: &[u8],
    subject: &[u8],
    captures: &Captures<'_>,
    result: &mut Vec<u8>,
) {
    let mut index = 0;
    while index < replacement.len() {
        match replacement[index] {
            b'$' => {
                if let Some((capture_index, next_index)) =
                    eval_preg_replacement_capture_index(regex, replacement, index + 1)
                {
                    if let Some(bytes) = eval_preg_capture_bytes(subject, captures, capture_index) {
                        result.extend_from_slice(bytes);
                    }
                    index = next_index;
                } else {
                    result.push(replacement[index]);
                    index += 1;
                }
            }
            b'\\' if index + 1 < replacement.len() && replacement[index + 1].is_ascii_digit() => {
                let (capture_index, next_index) =
                    eval_preg_decimal_capture_index(replacement, index + 1);
                if let Some(bytes) = eval_preg_capture_bytes(subject, captures, capture_index) {
                    result.extend_from_slice(bytes);
                }
                index = next_index;
            }
            byte => {
                result.push(byte);
                index += 1;
            }
        }
    }
}

/// Parses a dollar-style replacement capture reference.
pub(in crate::interpreter) fn eval_preg_replacement_capture_index(
    regex: &Regex,
    bytes: &[u8],
    index: usize,
) -> Option<(usize, usize)> {
    if bytes.get(index).copied() == Some(b'{') {
        let mut cursor = index + 1;
        let start = cursor;
        while cursor < bytes.len() && bytes[cursor] != b'}' {
            cursor += 1;
        }
        if cursor == start || bytes.get(cursor).copied() != Some(b'}') {
            return None;
        }
        let content = &bytes[start..cursor];
        let capture = if content.iter().all(u8::is_ascii_digit) {
            eval_preg_decimal_bytes_to_usize(content)?
        } else {
            regex.capture_index_by_name(content)?
        };
        return Some((capture, cursor + 1));
    }
    if bytes.get(index).is_some_and(u8::is_ascii_digit) {
        let (capture, next) = eval_preg_decimal_capture_index(bytes, index);
        return Some((capture, next));
    }
    None
}

/// Parses a one- or two-digit replacement capture reference.
pub(in crate::interpreter) fn eval_preg_decimal_capture_index(
    bytes: &[u8],
    index: usize,
) -> (usize, usize) {
    let mut cursor = index;
    let end = usize::min(bytes.len(), index + 2);
    while cursor < end && bytes[cursor].is_ascii_digit() {
        cursor += 1;
    }
    (
        eval_preg_decimal_bytes_to_usize(&bytes[index..cursor]).unwrap_or(0),
        cursor,
    )
}

/// Converts ASCII decimal bytes into a `usize` capture index.
pub(in crate::interpreter) fn eval_preg_decimal_bytes_to_usize(bytes: &[u8]) -> Option<usize> {
    let mut value = 0usize;
    for byte in bytes {
        value = value.checked_mul(10)?;
        value = value.checked_add(usize::from(byte - b'0'))?;
    }
    Some(value)
}

/// Applies one compiled pattern with a literal replacement, honoring `$limit`.
///
/// Returns the rewritten subject and the number of replacements made.
pub(in crate::interpreter) fn eval_preg_replace_bytes(
    regex: &Regex,
    replacement: &[u8],
    subject: &[u8],
    limit: Option<usize>,
) -> (Option<Vec<u8>>, usize) {
    let mut result = Vec::with_capacity(subject.len());
    let mut cursor = 0;
    let mut count = 0usize;
    for captures in regex.captures_iter(subject) {
        if matches!(limit, Some(limit) if count >= limit) {
            break;
        }
        let Some(matched) = captures.get(0) else {
            continue;
        };
        result.extend_from_slice(&subject[cursor..matched.start()]);
        eval_preg_expand_replacement(regex, replacement, subject, &captures, &mut result);
        cursor = matched.end();
        count += 1;
    }
    result.extend_from_slice(&subject[cursor..]);
    // php-src: a match-time error (e.g. malformed UTF-8 under /u) fails the call.
    if eval_preg_last_error() != PREG_CODE_NO_ERROR {
        return (None, count);
    }
    (Some(result), count)
}

/// Applies one compiled pattern with a callback replacement, honoring `$limit`.
///
/// Returns the rewritten subject and the number of replacements made.
pub(in crate::interpreter) fn eval_preg_replace_callback_bytes_flags(
    regex: &Regex,
    callback: &EvaluatedCallable,
    subject: &[u8],
    limit: Option<usize>,
    flags: i64,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(Option<Vec<u8>>, usize), EvalStatus> {
    let mut result = Vec::with_capacity(subject.len());
    let mut cursor = 0;
    let mut count = 0usize;
    for captures in regex.captures_iter(subject) {
        if matches!(limit, Some(limit) if count >= limit) {
            break;
        }
        let Some(matched) = captures.get(0) else {
            continue;
        };
        result.extend_from_slice(&subject[cursor..matched.start()]);
        let offset_capture = flags & EVAL_PREG_OFFSET_CAPTURE != 0;
        let unmatched_as_null = flags & EVAL_PREG_UNMATCHED_AS_NULL != 0;
        let matches = eval_preg_capture_array_named(
            subject,
            Some(&captures),
            regex.named_captures(),
            offset_capture,
            unmatched_as_null,
            values,
        )?;
        let callback_result =
            eval_evaluated_callable_with_values(callback, vec![matches], context, values)?;
        let callback_result = values.cast_string(callback_result)?;
        let callback_bytes = values.string_bytes(callback_result)?;
        values.release(callback_result)?;
        result.extend_from_slice(&callback_bytes);
        cursor = matched.end();
        count += 1;
    }
    result.extend_from_slice(&subject[cursor..]);
    // php-src: a match-time error (e.g. malformed UTF-8 under /u) fails the call.
    if eval_preg_last_error() != PREG_CODE_NO_ERROR {
        return Ok((None, count));
    }
    Ok((Some(result), count))
}

/// Normalizes a PHP `$limit` argument: values `<= 0` mean unlimited.
pub(in crate::interpreter) fn eval_preg_replace_limit(
    limit: Option<RuntimeCellHandle>,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<usize>, EvalStatus> {
    let Some(limit) = limit else {
        return Ok(None);
    };
    let limit = eval_int_value(limit, values)?;
    if limit <= 0 {
        return Ok(None);
    }
    usize::try_from(limit)
        .map(Some)
        .map_err(|_| EvalStatus::RuntimeFatal)
}
