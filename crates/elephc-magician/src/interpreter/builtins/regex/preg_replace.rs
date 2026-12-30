//! Purpose:
//! Eval registry entry and implementation for `preg_replace`.
//!
//! Called from:
//! - `crate::interpreter::builtins::hooks`.
//!
//! Key details:
//! - This file owns registry metadata, direct dispatch, by-value dispatch, and
//!   backreference replacement expansion for `preg_replace()`.
//! - Pattern, replacement, and subject may each be a string or an array, like php-src:
//!   an array replacement requires an array pattern (`TypeError` otherwise), a
//!   non-string non-array replacement is a `TypeError`, array patterns apply in order
//!   over the running result, and an array subject returns an array with keys kept.

use super::super::super::*;
use super::*;

eval_builtin! {
    contract: "preg_replace",
    area: Regex,
    direct: PregReplace,
    values: PregReplace,
}

/// Evaluates PHP `preg_replace()` over eval expressions.
pub(in crate::interpreter) fn eval_builtin_preg_replace(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [pattern, replacement, subject] = args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    let pattern = eval_expr(pattern, context, scope, values)?;
    let replacement = eval_expr(replacement, context, scope, values)?;
    let subject = eval_expr(subject, context, scope, values)?;
    eval_preg_replace_result(pattern, replacement, subject, context, values)
}

/// Replaces every regex match with a PHP-style backreference-expanded replacement.
pub(in crate::interpreter) fn eval_preg_replace_result(
    pattern: RuntimeCellHandle,
    replacement: RuntimeCellHandle,
    subject: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let pattern_array = is_eval_array_tag(values.type_tag(pattern)?)?;
    let replacement_tag = values.type_tag(replacement)?;
    let replacement_array = is_eval_array_tag(replacement_tag)?;
    // php-src checks the replacement kind first: an array replacement with a string
    // pattern is a TypeError on argument #1, anything else non-string/non-array on #2.
    if replacement_array && !pattern_array {
        return eval_throw_type_error(
            "preg_replace(): Argument #1 ($pattern) must be of type array when argument #2 ($replacement) is an array, string given",
            context,
            values,
        );
    }
    // php-src's weak mode coerces a scalar replacement to string; only non-scalars
    // (objects, resources, arrays handled above) raise the TypeError.
    let replacement = if !replacement_array && replacement_tag != EVAL_TAG_STRING {
        if matches!(replacement_tag, EVAL_TAG_INT | EVAL_TAG_FLOAT | EVAL_TAG_BOOL) {
            values.cast_string(replacement)?
        } else {
            let given = eval_given_type_name(replacement, context, values)?;
            return eval_throw_type_error(
                &format!(
                    "preg_replace(): Argument #2 ($replacement) must be of type array|string, {given} given"
                ),
                context,
                values,
            );
        }
    } else {
        replacement
    };
    if is_eval_array_tag(values.type_tag(subject)?)? {
        return eval_preg_replace_array_subject(
            pattern,
            replacement,
            subject,
            pattern_array,
            replacement_array,
            context,
            values,
        );
    }
    let subject = eval_preg_subject_bytes(subject, values)?;
    eval_preg_replace_subject(
        pattern,
        replacement,
        &subject,
        pattern_array,
        replacement_array,
        context,
        values,
    )
}

/// Returns whether a type tag is one of the array tags.
fn is_eval_array_tag(tag: u64) -> Result<bool, EvalStatus> {
    Ok(tag == EVAL_TAG_ARRAY || tag == EVAL_TAG_ASSOC)
}

/// Applies the pattern/replacement pair(s) to one string subject.
fn eval_preg_replace_subject(
    pattern: RuntimeCellHandle,
    replacement: RuntimeCellHandle,
    subject: &[u8],
    pattern_array: bool,
    replacement_array: bool,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if !pattern_array {
        let Some(regex) = eval_preg_regex_or_false(pattern, values)? else {
            return values.null();
        };
        let replacement = values.string_bytes(replacement)?;
        return eval_preg_replace_one(&regex, &replacement, subject, values);
    }
    let mut current = subject.to_vec();
    let len = values.array_len(pattern)?;
    for position in 0..len {
        let key = values.array_iter_key(pattern, position)?;
        with_eval_value_lease(key, context, values, |key, context, values| {
            let entry = values.array_get(pattern, key)?;
            with_eval_value_lease(entry, context, values, |entry, context, values| {
                // php-src warns and skips a pattern entry that is not a valid regex.
                if values.type_tag(entry)? != EVAL_TAG_STRING {
                    return Ok(());
                }
                let Some(regex) = eval_preg_regex_or_false(entry, values)? else {
                    eval_preg_set_last_error(0);
                    return Ok(());
                };
                let replacement = if replacement_array {
                    let replacement_entry = values.array_get(replacement, key)?;
                    let mut bytes = Vec::new();
                    with_eval_value_lease(replacement_entry, context, values, |entry, _, values| {
                        bytes = values.string_bytes(entry)?;
                        Ok(())
                    })?;
                    bytes
                } else {
                    values.string_bytes(replacement)?
                };
                let replaced = eval_preg_replace_one(&regex, &replacement, &current, values)?;
                current = values.string_bytes(replaced)?;
                let _ = values.release(replaced);
                Ok(())
            })
        })?;
    }
    if eval_preg_failed() {
        return values.null();
    }
    values.string_bytes_value(&current)
}

/// Applies the pattern/replacement pair(s) to each entry of an array subject.
fn eval_preg_replace_array_subject(
    pattern: RuntimeCellHandle,
    replacement: RuntimeCellHandle,
    subject: RuntimeCellHandle,
    pattern_array: bool,
    replacement_array: bool,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let len = values.array_len(subject)?;
    let mut result = values.assoc_new(len)?;
    for position in 0..len {
        let key = values.array_iter_key(subject, position)?;
        with_eval_value_lease(key, context, values, |key, context, values| {
            let entry = values.array_get(subject, key)?;
            with_eval_value_lease(entry, context, values, |entry, context, values| {
                let bytes = eval_preg_subject_bytes(entry, values)?;
                let replaced = eval_preg_replace_subject(
                    pattern,
                    replacement,
                    &bytes,
                    pattern_array,
                    replacement_array,
                    context,
                    values,
                )?;
                // A null result (no match error) drops the entry, like php-src.
                if !values.is_null(replaced)? {
                    result = values.array_set(result, key, replaced)?;
                } else {
                    let _ = values.release(replaced);
                }
                Ok(())
            })
        })?;
    }
    Ok(result)
}

/// Applies one regex with a backreference-expanded replacement to one subject.
fn eval_preg_replace_one(
    regex: &Regex,
    replacement: &[u8],
    subject: &[u8],
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let mut result = Vec::with_capacity(subject.len());
    let mut cursor = 0;
    for captures in regex.captures_iter(subject) {
        let Some(matched) = captures.get(0) else {
            continue;
        };
        result.extend_from_slice(&subject[cursor..matched.start()]);
        eval_preg_expand_replacement(replacement, subject, &captures, &mut result);
        cursor = matched.end();
    }
    if eval_preg_failed() {
        return values.null();
    }
    result.extend_from_slice(&subject[cursor..]);
    values.string_bytes_value(&result)
}

/// Dispatches by-value `preg_replace()` calls after argument binding.
pub(in crate::interpreter) fn eval_preg_replace_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [pattern, replacement, subject] = evaluated_args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    eval_preg_replace_result(*pattern, *replacement, *subject, context, values)
}
