//! Purpose:
//! Eval registry entry and implementation for `preg_replace_callback_array`.
//!
//! Called from:
//! - `crate::interpreter::builtins::hooks` and special by-ref call handling.
//!
//! Key details:
//! - Each entry of the `$pattern` array maps one pattern to its own callback;
//!   subjects may be a single string or an array whose keys are preserved.

use super::super::super::*;
use super::super::spec::EvalBuiltinDefaultValue;
use super::*;

eval_builtin! {
    name: "preg_replace_callback_array",
    area: Regex,
    params: [
        pattern,
        subject,
        limit = EvalBuiltinDefaultValue::Int(-1),
        count: by_ref = EvalBuiltinDefaultValue::Null,
        flags = EvalBuiltinDefaultValue::Int(0),
    ],
    by_ref: [count],
    direct: PregReplaceCallbackArray,
    values: PregReplaceCallbackArray,
}

/// Evaluates PHP `preg_replace_callback_array()` over eval expressions.
pub(in crate::interpreter) fn eval_builtin_preg_replace_callback_array(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match args {
        [pattern, subject] => {
            let pattern = eval_expr(pattern, context, scope, values)?;
            let subject = eval_expr(subject, context, scope, values)?;
            eval_preg_replace_callback_array_full(pattern, subject, None, None, None, context, Some(scope), values)
                .map(|(result, _)| result)
        }
        [pattern, subject, limit] => {
            let pattern = eval_expr(pattern, context, scope, values)?;
            let subject = eval_expr(subject, context, scope, values)?;
            let limit = eval_expr(limit, context, scope, values)?;
            eval_preg_replace_callback_array_full(pattern, subject, Some(limit), None, None, context, Some(scope), values)
                .map(|(result, _)| result)
        }
        [pattern, subject, limit, count] => {
            let pattern = eval_expr(pattern, context, scope, values)?;
            let subject = eval_expr(subject, context, scope, values)?;
            let limit = eval_expr(limit, context, scope, values)?;
            let count_target = eval_preg_matches_target(count, context, scope, values)?;
            let (result, total) = eval_preg_replace_callback_array_full(
                pattern, subject, Some(limit), None, None, context, Some(scope), values,
            )?;
            let count_value = values.int(i64::try_from(total).map_err(|_| EvalStatus::RuntimeFatal)?)?;
            eval_write_preg_matches_target(&count_target, count_value, context, values)?;
            Ok(result)
        }
        [pattern, subject, limit, count, flags] => {
            let pattern = eval_expr(pattern, context, scope, values)?;
            let subject = eval_expr(subject, context, scope, values)?;
            let limit = eval_expr(limit, context, scope, values)?;
            let flags = eval_expr(flags, context, scope, values)?;
            let count_target = eval_preg_matches_target(count, context, scope, values)?;
            let (result, total) = eval_preg_replace_callback_array_full(
                pattern, subject, Some(limit), Some(flags), None, context, Some(scope), values,
            )?;
            let count_value = values.int(i64::try_from(total).map_err(|_| EvalStatus::RuntimeFatal)?)?;
            eval_write_preg_matches_target(&count_target, count_value, context, values)?;
            Ok(result)
        }
        _ => Err(EvalStatus::RuntimeFatal),
    }
}

/// Applies the pattern=>callback map to a single or array subject.
pub(in crate::interpreter) fn eval_preg_replace_callback_array_full(
    pattern: RuntimeCellHandle,
    subject: RuntimeCellHandle,
    limit: Option<RuntimeCellHandle>,
    flags: Option<RuntimeCellHandle>,
    _unused: Option<RuntimeCellHandle>,
    context: &mut ElephcEvalContext,
    lexical_scope: Option<&ElephcEvalScope>,
    values: &mut impl RuntimeValueOps,
) -> Result<(RuntimeCellHandle, usize), EvalStatus> {
    let mut patterns = Vec::new();
    let mut callbacks = Vec::new();
    let len = values.array_len(pattern)?;
    for position in 0..len {
        let key = values.array_iter_key(pattern, position)?;
        let key_string = values.cast_string(key)?;
        patterns.push(values.string_bytes(key_string)?);
        values.release(key_string)?;
        let callback = values.array_get(pattern, key)?;
        let callback = eval_callable_with_optional_scope(callback, context, lexical_scope, values)?;
        callbacks.push(callback);
    }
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
                "preg_replace_callback_array",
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
            "preg_replace_callback_array",
            "Argument #2 ($subject)",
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
            "preg_replace_callback_array",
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

/// Returns supported `preg_replace_callback*()` flags.
pub(in crate::interpreter) fn eval_preg_replace_callback_flags(
    flags: Option<RuntimeCellHandle>,
    values: &mut impl RuntimeValueOps,
) -> Result<i64, EvalStatus> {
    let Some(flags) = flags else {
        return Ok(0);
    };
    let flags = eval_int_value(flags, values)?;
    let supported = EVAL_PREG_OFFSET_CAPTURE | EVAL_PREG_UNMATCHED_AS_NULL;
    if flags & !supported != 0 {
        return Err(EvalStatus::RuntimeFatal);
    }
    Ok(flags)
}

/// Dispatches by-value `preg_replace_callback_array()` calls after argument binding.
pub(in crate::interpreter) fn eval_preg_replace_callback_array_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match evaluated_args {
        [pattern, subject] => eval_preg_replace_callback_array_full(
            *pattern, *subject, None, None, None, context, None, values,
        )
        .map(|(result, _)| result),
        [pattern, subject, limit] => eval_preg_replace_callback_array_full(
            *pattern, *subject, Some(*limit), None, None, context, None, values,
        )
        .map(|(result, _)| result),
        [pattern, subject, limit, _count] => eval_preg_replace_callback_array_full(
            *pattern, *subject, Some(*limit), None, None, context, None, values,
        )
        .map(|(result, _)| result),
        [pattern, subject, limit, _count, flags] => eval_preg_replace_callback_array_full(
            *pattern, *subject, Some(*limit), Some(*flags), None, context, None, values,
        )
        .map(|(result, _)| result),
        _ => Err(EvalStatus::RuntimeFatal),
    }
}
