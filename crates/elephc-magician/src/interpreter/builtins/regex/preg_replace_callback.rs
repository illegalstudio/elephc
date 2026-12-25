//! Purpose:
//! Eval registry entry and implementation for `preg_replace_callback`.
//!
//! Called from:
//! - `crate::interpreter::builtins::hooks` and special by-ref call handling.
//!
//! Key details:
//! - This file owns registry metadata, direct dispatch, by-value dispatch,
//!   `$count` writeback, and callback invocation for `preg_replace_callback()`.
//! - The same callback serves every pattern when `$pattern` is an array.

use super::super::super::*;
use super::super::spec::EvalBuiltinDefaultValue;
use super::super::*;
use super::*;

eval_builtin! {
    name: "preg_replace_callback",
    area: Regex,
    params: [
        pattern,
        callback,
        subject,
        limit = EvalBuiltinDefaultValue::Int(-1),
        count: by_ref = EvalBuiltinDefaultValue::Null,
        flags = EvalBuiltinDefaultValue::Int(0),
    ],
    by_ref: [count],
    direct: PregReplaceCallback,
    values: PregReplaceCallback,
}

/// Evaluates PHP `preg_replace_callback()` over eval expressions.
pub(in crate::interpreter) fn eval_builtin_preg_replace_callback(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match args {
        [pattern, callback, subject] => {
            let pattern = eval_expr(pattern, context, scope, values)?;
            let callback = eval_expr(callback, context, scope, values)?;
            let subject = eval_expr(subject, context, scope, values)?;
            eval_preg_replace_callback_full(
                pattern, callback, subject, None, None, None, context, Some(scope), values,
            )
            .map(|(result, _)| result)
        }
        [pattern, callback, subject, limit] => {
            let pattern = eval_expr(pattern, context, scope, values)?;
            let callback = eval_expr(callback, context, scope, values)?;
            let subject = eval_expr(subject, context, scope, values)?;
            let limit = eval_expr(limit, context, scope, values)?;
            eval_preg_replace_callback_full(
                pattern, callback, subject, Some(limit), None, None, context, Some(scope), values,
            )
            .map(|(result, _)| result)
        }
        [pattern, callback, subject, limit, count] => {
            let pattern = eval_expr(pattern, context, scope, values)?;
            let callback = eval_expr(callback, context, scope, values)?;
            let subject = eval_expr(subject, context, scope, values)?;
            let limit = eval_expr(limit, context, scope, values)?;
            let count_target = eval_preg_matches_target(count, context, scope, values)?;
            let (result, total) = eval_preg_replace_callback_full(
                pattern, callback, subject, Some(limit), None, None, context, Some(scope), values,
            )?;
            let count_value = values.int(i64::try_from(total).map_err(|_| EvalStatus::RuntimeFatal)?)?;
            eval_write_preg_matches_target(&count_target, count_value, context, values)?;
            Ok(result)
        }
        [pattern, callback, subject, limit, count, flags] => {
            let pattern = eval_expr(pattern, context, scope, values)?;
            let callback = eval_expr(callback, context, scope, values)?;
            let subject = eval_expr(subject, context, scope, values)?;
            let limit = eval_expr(limit, context, scope, values)?;
            let flags = eval_expr(flags, context, scope, values)?;
            let count_target = eval_preg_matches_target(count, context, scope, values)?;
            let (result, total) = eval_preg_replace_callback_full(
                pattern, callback, subject, Some(limit), Some(flags), None, context, Some(scope), values,
            )?;
            let count_value = values.int(i64::try_from(total).map_err(|_| EvalStatus::RuntimeFatal)?)?;
            eval_write_preg_matches_target(&count_target, count_value, context, values)?;
            Ok(result)
        }
        _ => Err(EvalStatus::RuntimeFatal),
    }
}

/// Replaces regex matches by invoking a callback with `$matches` for each pattern/subject.
pub(in crate::interpreter) fn eval_preg_replace_callback_full(
    pattern: RuntimeCellHandle,
    callback: RuntimeCellHandle,
    subject: RuntimeCellHandle,
    limit: Option<RuntimeCellHandle>,
    flags: Option<RuntimeCellHandle>,
    _unused: Option<RuntimeCellHandle>,
    context: &mut ElephcEvalContext,
    lexical_scope: Option<&ElephcEvalScope>,
    values: &mut impl RuntimeValueOps,
) -> Result<(RuntimeCellHandle, usize), EvalStatus> {
    let patterns = eval_preg_pattern_bodies(pattern, values)?;
    let callback = eval_callable_with_optional_scope(callback, context, lexical_scope, values)?;
    let callbacks = vec![callback];
    let limit = eval_preg_replace_limit(limit, values)?;
    let flags = eval_preg_replace_callback_flags(flags, values)?;
    let mut total = 0usize;
    if values.is_array_like(subject)? {
        let len = values.array_len(subject)?;
        let mut result = values.assoc_new(len)?;
        for position in 0..len {
            let key = values.array_iter_key(subject, position)?;
            let entry = values.array_get(subject, key)?;
            let entry = values.cast_string(entry)?;
            let entry_bytes = values.string_bytes(entry)?;
            values.release(entry)?;
            match eval_preg_replace_callback_subject(
                &patterns,
                &callbacks,
                &entry_bytes,
                limit,
                flags,
                "preg_replace_callback",
                context,
                values,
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
            "preg_replace_callback",
            "Argument #3 ($subject)",
            "string|array",
            subject,
            context,
            values,
        )?;
        match eval_preg_replace_callback_subject(
            &patterns,
            &callbacks,
            &subject_bytes,
            limit,
            flags,
            "preg_replace_callback",
            context,
            values,
        )? {
            Some((rewritten, count)) => {
                total += count;
                Ok((values.string_bytes_value(&rewritten)?, total))
            }
            None => Ok((values.null()?, total)),
        }
    }
}

/// Replaces every regex match by invoking an eval-supported callback with `$matches`.
pub(in crate::interpreter) fn eval_preg_replace_callback_result(
    pattern: RuntimeCellHandle,
    callback: RuntimeCellHandle,
    subject: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_preg_replace_callback_result_from_scope(pattern, callback, subject, None, context, values)
}

/// Replaces regex matches with optional lexical scope for callback names.
fn eval_preg_replace_callback_result_from_scope(
    pattern: RuntimeCellHandle,
    callback: RuntimeCellHandle,
    subject: RuntimeCellHandle,
    lexical_scope: Option<&ElephcEvalScope>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let Some(regex) = eval_preg_regex("preg_replace_callback", pattern, values)? else {
        return values.null();
    };
    let callback = eval_callable_with_optional_scope(callback, context, lexical_scope, values)?;
    let subject = values.string_bytes(subject)?;
    let (result, _count) =
        eval_preg_replace_callback_bytes_flags(&regex, &callback, &subject, None, 0, context, values)?;
    let Some(result) = result else {
        return values.null();
    };
    values.string_bytes_value(&result)
}

/// Dispatches by-value `preg_replace_callback()` calls after argument binding.
pub(in crate::interpreter) fn eval_preg_replace_callback_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match evaluated_args {
        [pattern, callback, subject] => eval_preg_replace_callback_result(
            *pattern, *callback, *subject, context, values,
        ),
        [pattern, callback, subject, limit] => eval_preg_replace_callback_full(
            *pattern, *callback, *subject, Some(*limit), None, None, context, None, values,
        )
        .map(|(result, _)| result),
        [pattern, callback, subject, limit, _count] => eval_preg_replace_callback_full(
            *pattern, *callback, *subject, Some(*limit), None, None, context, None, values,
        )
        .map(|(result, _)| result),
        [pattern, callback, subject, limit, _count, flags] => eval_preg_replace_callback_full(
            *pattern, *callback, *subject, Some(*limit), Some(*flags), None, context, None, values,
        )
        .map(|(result, _)| result),
        _ => Err(EvalStatus::RuntimeFatal),
    }
}

