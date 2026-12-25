//! Purpose:
//! Eval registry entry and implementation for `preg_replace`.
//!
//! Called from:
//! - `crate::interpreter::builtins::hooks` and special by-ref call handling.
//!
//! Key details:
//! - This file owns registry metadata, direct dispatch, by-value dispatch,
//!   `$count` writeback, and backreference replacement expansion for
//!   `preg_replace()`.
//! - Patterns, replacements, and subjects may each be a single string or an
//!   array, following PHP's parallel-array semantics.

use super::super::super::*;
use super::super::spec::EvalBuiltinDefaultValue;
use super::*;

eval_builtin! {
    name: "preg_replace",
    area: Regex,
    params: [
        pattern,
        replacement,
        subject,
        limit = EvalBuiltinDefaultValue::Int(-1),
        count: by_ref = EvalBuiltinDefaultValue::Null,
    ],
    by_ref: [count],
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
    match args {
        [pattern, replacement, subject] => {
            let pattern = eval_expr(pattern, context, scope, values)?;
            let replacement = eval_expr(replacement, context, scope, values)?;
            let subject = eval_expr(subject, context, scope, values)?;
            eval_preg_replace_full(pattern, replacement, subject, None, None, context, values)
                .map(|(result, _)| result)
        }
        [pattern, replacement, subject, limit] => {
            let pattern = eval_expr(pattern, context, scope, values)?;
            let replacement = eval_expr(replacement, context, scope, values)?;
            let subject = eval_expr(subject, context, scope, values)?;
            let limit = eval_expr(limit, context, scope, values)?;
            eval_preg_replace_full(pattern, replacement, subject, Some(limit), None, context, values)
                .map(|(result, _)| result)
        }
        [pattern, replacement, subject, limit, count] => {
            let pattern = eval_expr(pattern, context, scope, values)?;
            let replacement = eval_expr(replacement, context, scope, values)?;
            let subject = eval_expr(subject, context, scope, values)?;
            let limit = eval_expr(limit, context, scope, values)?;
            let count_target = eval_preg_matches_target(count, context, scope, values)?;
            let (result, total) =
                eval_preg_replace_full(pattern, replacement, subject, Some(limit), None, context, values)?;
            let count_value = values.int(i64::try_from(total).map_err(|_| EvalStatus::RuntimeFatal)?)?;
            eval_write_preg_matches_target(&count_target, count_value, context, values)?;
            Ok(result)
        }
        _ => Err(EvalStatus::RuntimeFatal),
    }
}

/// Replaces regex matches across single or array patterns/subjects with `$count` totals.
pub(in crate::interpreter) fn eval_preg_replace_full(
    pattern: RuntimeCellHandle,
    replacement: RuntimeCellHandle,
    subject: RuntimeCellHandle,
    limit: Option<RuntimeCellHandle>,
    flags_unused: Option<RuntimeCellHandle>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(RuntimeCellHandle, usize), EvalStatus> {
    let _ = flags_unused;
    let patterns = eval_preg_pattern_bodies(pattern, values)?;
    let replacements = eval_preg_replacement_bodies(replacement, patterns.len(), values)?;
    let limit = eval_preg_replace_limit(limit, values)?;
    let subject_is_array = values.is_array_like(subject)?;
    let mut total = 0usize;
    if subject_is_array {
        let len = values.array_len(subject)?;
        let mut result = values.assoc_new(len)?;
        for position in 0..len {
            let key = values.array_iter_key(subject, position)?;
            let entry = values.array_get(subject, key)?;
            let entry = values.cast_string(entry)?;
            let entry_bytes = values.string_bytes(entry)?;
            values.release(entry)?;
            match eval_preg_replace_literal_subject(
                &patterns, &replacements, &entry_bytes, limit, "preg_replace", values,
            )? {
                Some((rewritten, count)) => {
                    total += count;
                    let value = values.string_bytes_value(&rewritten)?;
                    result = values.array_set(result, key, value)?;
                }
                None => return Ok((values.null()?, total)),
            }
        }
        Ok((result, total))
    } else {
        let subject_bytes = eval_preg_subject_bytes(
            "preg_replace",
            "Argument #3 ($subject)",
            "string|array",
            subject,
            context,
            values,
        )?;
        match eval_preg_replace_literal_subject(
            &patterns, &replacements, &subject_bytes, limit, "preg_replace", values,
        )? {
            Some((rewritten, count)) => {
                total += count;
                Ok((values.string_bytes_value(&rewritten)?, total))
            }
            None => Ok((values.null()?, total)),
        }
    }
}

/// Replaces every regex match with a PHP-style backreference-expanded replacement.
pub(in crate::interpreter) fn eval_preg_replace_result(
    pattern: RuntimeCellHandle,
    replacement: RuntimeCellHandle,
    subject: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let Some(regex) = eval_preg_regex("preg_replace", pattern, values)? else {
        return values.null();
    };
    let replacement = values.string_bytes(replacement)?;
    let subject = values.string_bytes(subject)?;
    let (result, _count) = eval_preg_replace_bytes(&regex, &replacement, &subject, None);
    let Some(result) = result else {
        return values.null();
    };
    values.string_bytes_value(&result)
}

/// Dispatches by-value `preg_replace()` calls after argument binding.
pub(in crate::interpreter) fn eval_preg_replace_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match evaluated_args {
        [pattern, replacement, subject] => {
            let (result, _) =
                eval_preg_replace_full(*pattern, *replacement, *subject, None, None, context, values)?;
            Ok(result)
        }
        [pattern, replacement, subject, limit] => {
            let (result, _) = eval_preg_replace_full(
                *pattern, *replacement, *subject, Some(*limit), None, context, values,
            )?;
            Ok(result)
        }
        [pattern, replacement, subject, limit, _count] => {
            let (result, _) = eval_preg_replace_full(
                *pattern, *replacement, *subject, Some(*limit), None, context, values,
            )?;
            Ok(result)
        }
        _ => Err(EvalStatus::RuntimeFatal),
    }
}
