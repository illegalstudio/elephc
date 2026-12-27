//! Purpose:
//! Eval registry entry and implementation for `preg_filter`.
//!
//! Called from:
//! - `crate::interpreter::builtins::hooks` and special by-ref call handling.
//!
//! Key details:
//! - Behaves like `preg_replace()` but only returns subjects that had at least
//!   one match: a string subject with no match yields `null`, and array
//!   subjects keep only matched entries with their keys.

use super::super::super::*;
use super::super::spec::EvalBuiltinDefaultValue;
use super::*;

eval_builtin! {
    name: "preg_filter",
    area: Regex,
    params: [
        pattern,
        replacement,
        subject,
        limit = EvalBuiltinDefaultValue::Int(-1),
        count: by_ref = EvalBuiltinDefaultValue::Null,
    ],
    by_ref: [count],
    direct: PregFilter,
    values: PregFilter,
}

/// Evaluates PHP `preg_filter()` over eval expressions.
pub(in crate::interpreter) fn eval_builtin_preg_filter(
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
            eval_preg_filter_full(pattern, replacement, subject, None, context, values)
                .map(|(result, _)| result)
        }
        [pattern, replacement, subject, limit] => {
            let pattern = eval_expr(pattern, context, scope, values)?;
            let replacement = eval_expr(replacement, context, scope, values)?;
            let subject = eval_expr(subject, context, scope, values)?;
            let limit = eval_expr(limit, context, scope, values)?;
            eval_preg_filter_full(pattern, replacement, subject, Some(limit), context, values)
                .map(|(result, _)| result)
        }
        [pattern, replacement, subject, limit, count] => {
            let pattern = eval_expr(pattern, context, scope, values)?;
            let replacement = eval_expr(replacement, context, scope, values)?;
            let subject = eval_expr(subject, context, scope, values)?;
            let limit = eval_expr(limit, context, scope, values)?;
            let count_target = eval_preg_matches_target(count, context, scope, values)?;
            let (result, total) =
                eval_preg_filter_full(pattern, replacement, subject, Some(limit), context, values)?;
            let count_value = values.int(i64::try_from(total).map_err(|_| EvalStatus::RuntimeFatal)?)?;
            eval_write_preg_matches_target(&count_target, count_value, context, values)?;
            Ok(result)
        }
        _ => Err(EvalStatus::RuntimeFatal),
    }
}

/// Filters single or array subjects down to the ones with at least one match.
pub(in crate::interpreter) fn eval_preg_filter_full(
    pattern: RuntimeCellHandle,
    replacement: RuntimeCellHandle,
    subject: RuntimeCellHandle,
    limit: Option<RuntimeCellHandle>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(RuntimeCellHandle, usize), EvalStatus> {
    let patterns = eval_preg_pattern_bodies(pattern, values)?;
    let replacements = eval_preg_replacement_bodies(replacement, patterns.len(), values)?;
    let limit = eval_preg_replace_limit(limit, values)?;
    let mut total = 0usize;
    if values.is_array_like(subject)? {
        let len = values.array_len(subject)?;
        let mut result = values.assoc_new(0)?;
        for position in 0..len {
            let key = values.array_iter_key(subject, position)?;
            let entry = values.array_get(subject, key)?;
            let entry = values.cast_string(entry)?;
            let entry_bytes = values.string_bytes(entry)?;
            values.release(entry)?;
            match eval_preg_replace_literal_subject(
                &patterns, &replacements, &entry_bytes, limit, "preg_filter", values,
            )? {
                Some((rewritten, count)) if count > 0 => {
                    total += count;
                    let value = values.string_bytes_value(&rewritten)?;
                    result = values.array_set(result, key, value)?;
                }
                Some(_) => {}
                None => return Ok((values.null()?, total)),
            }
        }
        Ok((result, total))
    } else {
        // php-src accepts string|array subjects for preg_filter() (null when nothing matches).
        let subject_bytes = eval_preg_subject_bytes(
            "preg_filter",
            "Argument #3 ($subject)",
            "array|string",
            subject,
            context,
            values,
        )?;
        match eval_preg_replace_literal_subject(
            &patterns, &replacements, &subject_bytes, limit, "preg_filter", values,
        )? {
            Some((rewritten, count)) if count > 0 => {
                total += count;
                Ok((values.string_bytes_value(&rewritten)?, total))
            }
            Some(_) => Ok((values.null()?, total)),
            None => Ok((values.null()?, total)),
        }
    }
}

/// Dispatches by-value `preg_filter()` calls after argument binding.
pub(in crate::interpreter) fn eval_preg_filter_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match evaluated_args {
        [pattern, replacement, subject] => {
            eval_preg_filter_full(*pattern, *replacement, *subject, None, context, values)
                .map(|(result, _)| result)
        }
        [pattern, replacement, subject, limit] => {
            eval_preg_filter_full(*pattern, *replacement, *subject, Some(*limit), context, values)
                .map(|(result, _)| result)
        }
        [pattern, replacement, subject, limit, _count] => {
            eval_preg_filter_full(*pattern, *replacement, *subject, Some(*limit), context, values)
                .map(|(result, _)| result)
        }
        _ => Err(EvalStatus::RuntimeFatal),
    }
}
