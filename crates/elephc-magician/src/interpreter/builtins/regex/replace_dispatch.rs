//! Purpose:
//! Shared pattern/replacement/subject normalization for eval preg replace
//! builtins (`preg_replace`, `preg_filter`, `preg_replace_callback`,
//! `preg_replace_callback_array`).
//!
//! Called from:
//! - `crate::interpreter::builtins::regex` replace entrypoint modules.
//!
//! Key details:
//! - PHP accepts a single pattern string or an array of patterns, a single
//!   replacement or an array aligned by position, and a single subject or an
//!   array of subjects whose keys are preserved in the result.

use super::super::super::*;
use super::*;

/// Returns pattern bodies: one entry for a string pattern, one per entry for an array.
pub(in crate::interpreter) fn eval_preg_pattern_bodies(
    pattern: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<Vec<Vec<u8>>, EvalStatus> {
    if values.is_array_like(pattern)? {
        let len = values.array_len(pattern)?;
        let mut bodies = Vec::with_capacity(len);
        for position in 0..len {
            let key = values.array_iter_key(pattern, position)?;
            let entry = values.array_get(pattern, key)?;
            let entry = values.cast_string(entry)?;
            bodies.push(values.string_bytes(entry)?);
            values.release(entry)?;
        }
        Ok(bodies)
    } else {
        let pattern = values.cast_string(pattern)?;
        let body = values.string_bytes(pattern)?;
        values.release(pattern)?;
        Ok(vec![body])
    }
}

/// Returns replacement bodies aligned by position with the pattern list.
pub(in crate::interpreter) fn eval_preg_replacement_bodies(
    replacement: RuntimeCellHandle,
    pattern_count: usize,
    values: &mut impl RuntimeValueOps,
) -> Result<Vec<Vec<u8>>, EvalStatus> {
    if values.is_array_like(replacement)? {
        let len = values.array_len(replacement)?;
        let mut bodies = Vec::with_capacity(pattern_count);
        for position in 0..pattern_count.max(len) {
            if position < len {
                let key = values.array_iter_key(replacement, position)?;
                let entry = values.array_get(replacement, key)?;
                let entry = values.cast_string(entry)?;
                bodies.push(values.string_bytes(entry)?);
                values.release(entry)?;
            } else {
                bodies.push(Vec::new());
            }
        }
        Ok(bodies)
    } else {
        let replacement = values.cast_string(replacement)?;
        let body = values.string_bytes(replacement)?;
        values.release(replacement)?;
        Ok(vec![body; pattern_count])
    }
}

/// Applies literal pattern/replacement lists to one subject string.
///
/// Returns `None` when any pattern fails to compile (the caller already warned).
pub(in crate::interpreter) fn eval_preg_replace_literal_subject(
    patterns: &[Vec<u8>],
    replacements: &[Vec<u8>],
    subject: &[u8],
    limit: Option<usize>,
    caller: &str,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<(Vec<u8>, usize)>, EvalStatus> {
    let mut current = subject.to_vec();
    let mut total = 0usize;
    for (index, body) in patterns.iter().enumerate() {
        let (body, modifiers) = match eval_preg_pattern_parts(body) {
            Ok(parts) => parts,
            Err(message) => {
                values.warning(&format!("{caller}(): {message}"))?;
                eval_preg_set_last_error(PREG_CODE_INTERNAL_ERROR);
                return Ok(None);
            }
        };
        let regex = match eval_preg_compile_cached(&body, &modifiers) {
            Ok(regex) => regex,
            Err(error) => {
                values.warning(&format!(
                    "{caller}(): Compilation failed: {} at offset {}",
                    error.message, error.offset
                ))?;
                eval_preg_set_last_error(PREG_CODE_INTERNAL_ERROR);
                return Ok(None);
            }
        };
        let replacement = replacements.get(index).map(Vec::as_slice).unwrap_or(&[]);
        let remaining = limit.map(|limit| limit.saturating_sub(total));
        let (next, count) = eval_preg_replace_bytes(&regex, replacement, &current, remaining);
        total += count;
        let Some(next) = next else {
            return Ok(None);
        };
        current = next;
    }
    Ok(Some((current, total)))
}

/// Applies a callback pattern list to one subject string.
///
/// `callbacks[index]` is the callable paired with `patterns[index]`.
pub(in crate::interpreter) fn eval_preg_replace_callback_subject(
    patterns: &[Vec<u8>],
    callbacks: &[EvaluatedCallable],
    subject: &[u8],
    limit: Option<usize>,
    flags: i64,
    caller: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<(Vec<u8>, usize)>, EvalStatus> {
    let mut current = subject.to_vec();
    let mut total = 0usize;
    for (index, body) in patterns.iter().enumerate() {
        let (body, modifiers) = match eval_preg_pattern_parts(body) {
            Ok(parts) => parts,
            Err(message) => {
                values.warning(&format!("{caller}(): {message}"))?;
                eval_preg_set_last_error(PREG_CODE_INTERNAL_ERROR);
                return Ok(None);
            }
        };
        let regex = match eval_preg_compile_cached(&body, &modifiers) {
            Ok(regex) => regex,
            Err(error) => {
                values.warning(&format!(
                    "{caller}(): Compilation failed: {} at offset {}",
                    error.message, error.offset
                ))?;
                eval_preg_set_last_error(PREG_CODE_INTERNAL_ERROR);
                return Ok(None);
            }
        };
        let Some(callback) = callbacks.get(index).or_else(|| callbacks.first()) else {
            return Ok(None);
        };
        let remaining = limit.map(|limit| limit.saturating_sub(total));
        let (next, count) = eval_preg_replace_callback_bytes_flags(
            &regex,
            callback,
            &current,
            remaining,
            flags,
            context,
            values,
        )?;
        total += count;
        let Some(next) = next else {
            return Ok(None);
        };
        current = next;
    }
    Ok(Some((current, total)))
}

/// Returns whether one subject string contains at least one match of the pattern list.
#[allow(dead_code)]
pub(in crate::interpreter) fn eval_preg_any_match(
    patterns: &[Vec<u8>],
    subject: &[u8],
    caller: &str,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<bool>, EvalStatus> {
    for body in patterns {
        let (body, modifiers) = match eval_preg_pattern_parts(body) {
            Ok(parts) => parts,
            Err(message) => {
                values.warning(&format!("{caller}(): {message}"))?;
                eval_preg_set_last_error(PREG_CODE_INTERNAL_ERROR);
                return Ok(None);
            }
        };
        let regex = match eval_preg_compile_cached(&body, &modifiers) {
            Ok(regex) => regex,
            Err(error) => {
                values.warning(&format!(
                    "{caller}(): Compilation failed: {} at offset {}",
                    error.message, error.offset
                ))?;
                eval_preg_set_last_error(PREG_CODE_INTERNAL_ERROR);
                return Ok(None);
            }
        };
        if regex.is_match(subject) {
            return Ok(Some(true));
        }
    }
    Ok(Some(false))
}
