//! Purpose:
//! Eval registry entry and implementation for `preg_match_all`.
//!
//! Called from:
//! - `crate::interpreter::builtins::hooks` and special by-ref call handling.
//!
//! Key details:
//! - This file owns registry metadata, direct dispatch, by-value dispatch, and
//! - capture-matrix assembly for `preg_match_all()`.
//! - `$offset` counts negative values from the subject end and clamps them to zero;
//!   positive overflow returns `false`, while `PHP_INT_MIN` throws `ValueError`.
use super::super::super::*;
use super::super::spec::EvalBuiltinDefaultValue;
use super::super::*;
use super::*;

eval_builtin! {
    name: "preg_match_all",
    area: Regex,
    params: [
        pattern,
        subject,
        matches: by_ref = EvalBuiltinDefaultValue::EmptyArray,
        flags = EvalBuiltinDefaultValue::Int(0),
        offset = EvalBuiltinDefaultValue::Int(0),
    ],
    by_ref: [matches],
    direct: PregMatchAll,
    values: PregMatchAll,
}


/// Evaluates PHP `preg_match_all()` over eval expressions.
pub(in crate::interpreter) fn eval_builtin_preg_match_all(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match args {
        [pattern, subject] => {
            let pattern = eval_expr(pattern, context, scope, values)?;
            let subject = eval_expr(subject, context, scope, values)?;
            eval_preg_match_all_result(pattern, subject, None, None, context, values)
        }
        [pattern, subject, matches] => {
            let pattern = eval_expr(pattern, context, scope, values)?;
            let subject = eval_expr(subject, context, scope, values)?;
            let matches_target = eval_preg_matches_target(matches, context, scope, values)?;
            let (result, matches_array) =
                eval_preg_match_all_capture_result(pattern, subject, None, None, context, values)?;
            eval_write_preg_matches_target(&matches_target, matches_array, context, values)?;
            Ok(result)
        }
        [pattern, subject, matches, flags] => {
            let pattern = eval_expr(pattern, context, scope, values)?;
            let subject = eval_expr(subject, context, scope, values)?;
            let matches_target = eval_preg_matches_target(matches, context, scope, values)?;
            let flags = eval_expr(flags, context, scope, values)?;
            let (result, matches_array) = eval_preg_match_all_capture_result(
                pattern, subject, Some(flags), None, context, values,
            )?;
            eval_write_preg_matches_target(&matches_target, matches_array, context, values)?;
            Ok(result)
        }
        [pattern, subject, matches, flags, offset] => {
            let pattern = eval_expr(pattern, context, scope, values)?;
            let subject = eval_expr(subject, context, scope, values)?;
            let matches_target = eval_preg_matches_target(matches, context, scope, values)?;
            let flags = eval_expr(flags, context, scope, values)?;
            let offset = eval_expr(offset, context, scope, values)?;
            let (result, matches_array) = eval_preg_match_all_capture_result(
                pattern, subject, Some(flags), Some(offset), context, values,
            )?;
            eval_write_preg_matches_target(&matches_target, matches_array, context, values)?;
            Ok(result)
        }
        _ => Err(EvalStatus::RuntimeFatal),
    }
}

/// Evaluates PHP `preg_match_all()` over full eval call metadata.
pub(in crate::interpreter) fn eval_builtin_preg_match_all_call(
    args: &[EvalCallArg],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let evaluated_args = eval_call_arg_values(args, context, scope, values)?;
    let (bound, _) = bind_evaluated_ref_builtin_args(
        &["pattern", "subject", "matches", "flags", "offset"],
        &evaluated_args,
        false,
    )?;
    let pattern = required_evaluated_ref_arg(&bound, 0)?;
    let subject = required_evaluated_ref_arg(&bound, 1)?;
    let flags = optional_evaluated_ref_arg(&bound, 3).map(|arg| arg.value);
    let offset = optional_evaluated_ref_arg(&bound, 4).map(|arg| arg.value);
    let Some(matches) = optional_evaluated_ref_arg(&bound, 2) else {
        return eval_preg_match_all_result(pattern.value, subject.value, flags, offset, context, values);
    };
    let target = matches
        .ref_target
        .clone()
        .ok_or(EvalStatus::RuntimeFatal)?;
    let (result, matches_array) = eval_preg_match_all_capture_result(
        pattern.value, subject.value, flags, offset, context, values,
    )?;
    eval_write_preg_matches_target(&target, matches_array, context, values)?;
    Ok(result)
}

/// Counts all non-overlapping regex matches in one subject string.
pub(in crate::interpreter) fn eval_preg_match_all_result(
    pattern: RuntimeCellHandle,
    subject: RuntimeCellHandle,
    flags: Option<RuntimeCellHandle>,
    offset: Option<RuntimeCellHandle>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let Some(regex) = eval_preg_regex("preg_match_all", pattern, values)? else {
        return values.bool_value(false);
    };
    let subject = eval_preg_subject_bytes("preg_match_all", "Argument #2 ($subject)", "string", subject, context, values)?;
    let Some(offset) = eval_preg_match_all_offset("preg_match_all", offset, &subject, context, values)? else {
        return values.bool_value(false);
    };
    let _ = flags;
    let captures: Vec<Captures<'_>> = regex.captures_iter_from(&subject, offset).collect();
    if eval_preg_last_error() != PREG_CODE_NO_ERROR {
        return values.bool_value(false);
    }
    values.int(i64::try_from(captures.len()).map_err(|_| EvalStatus::RuntimeFatal)?)
}

/// Returns the match count plus PHP's default `PREG_PATTERN_ORDER` `$matches` array.
pub(in crate::interpreter) fn eval_preg_match_all_capture_result(
    pattern: RuntimeCellHandle,
    subject: RuntimeCellHandle,
    flags: Option<RuntimeCellHandle>,
    offset: Option<RuntimeCellHandle>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(RuntimeCellHandle, RuntimeCellHandle), EvalStatus> {
    let Some(regex) = eval_preg_regex("preg_match_all", pattern, values)? else {
        let empty = values.array_new(0)?;
        return Ok((values.bool_value(false)?, empty));
    };
    let capture_count = regex.captures_len();
    let subject = eval_preg_subject_bytes("preg_match_all", "Argument #2 ($subject)", "string", subject, context, values)?;
    let Some(offset) = eval_preg_match_all_offset("preg_match_all", offset, &subject, context, values)? else {
        let empty = values.array_new(0)?;
        return Ok((values.bool_value(false)?, empty));
    };
    let captures: Vec<Captures<'_>> = regex.captures_iter_from(&subject, offset).collect();
    if eval_preg_last_error() != PREG_CODE_NO_ERROR {
        let empty = values.array_new(0)?;
        return Ok((values.bool_value(false)?, empty));
    }
    let count = values.int(i64::try_from(captures.len()).map_err(|_| EvalStatus::RuntimeFatal)?)?;
    let flags = eval_preg_match_all_flags_checked(flags, context, values)?;
    let matches = if flags & EVAL_PREG_SET_ORDER != 0 {
        eval_preg_match_all_set_order_array(&subject, &captures, capture_count, regex.named_captures(), flags, values)?
    } else {
        eval_preg_match_all_pattern_order_array(&subject, &captures, capture_count, regex.named_captures(), flags, values)?
    };
    Ok((count, matches))
}

/// Resolves `preg_match_all()`'s `$offset`, returning `None` for php-src's false path.
pub(in crate::interpreter) fn eval_preg_match_all_offset(
    caller: &str,
    offset: Option<RuntimeCellHandle>,
    subject: &[u8],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<usize>, EvalStatus> {
    let Some(offset) = offset else {
        return Ok(Some(0));
    };
    let offset = eval_int_value(offset, values)?;
    if offset == i64::MIN {
        let message = format!(
            "{caller}(): Argument #5 ($offset) must be greater than {offset}"
        );
        let exception = values.new_object("ValueError")?;
        let message = values.string(&message)?;
        let code = values.int(0)?;
        values.construct_object(exception, vec![message, code])?;
        context.set_pending_throw(exception);
        return Err(EvalStatus::UncaughtThrowable);
    }
    if offset < 0 {
        // Negative offsets count from the end of the subject, like PHP 8.
        let from_end = (-offset) as usize;
        return Ok(Some(if from_end <= subject.len() {
            subject.len() - from_end
        } else {
            0
        }));
    }
    if offset as usize > subject.len() {
        eval_preg_set_last_error(PREG_CODE_INTERNAL_ERROR);
        return Ok(None);
    }
    Ok(Some(offset as usize))
}

/// Validates `preg_match_all()` flags like PHP 8 and throws `ValueError` on bad flags.
pub(in crate::interpreter) fn eval_preg_match_all_flags_checked(
    flags: Option<RuntimeCellHandle>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<i64, EvalStatus> {
    let Some(flags) = flags else {
        return Ok(EVAL_PREG_PATTERN_ORDER);
    };
    let flags = eval_int_value(flags, values)?;
    let order = flags & 0xff;
    let supported = EVAL_PREG_PATTERN_ORDER
        | EVAL_PREG_SET_ORDER
        | EVAL_PREG_OFFSET_CAPTURE
        | EVAL_PREG_UNMATCHED_AS_NULL;
    // flags=0 keeps the default PREG_PATTERN_ORDER, like php-src.
    let order_ok = order == 0 || order == EVAL_PREG_PATTERN_ORDER || order == EVAL_PREG_SET_ORDER;
    if flags & !supported != 0 || !order_ok {
        let message = "preg_match_all(): Argument #4 ($flags) must be a PREG_* constant";
        let exception = values.new_object("ValueError")?;
        let message = values.string(message)?;
        let code = values.int(0)?;
        values.construct_object(exception, vec![message, code])?;
        context.set_pending_throw(exception);
        return Err(EvalStatus::UncaughtThrowable);
    }
    Ok(flags)
}

/// Builds PHP's default `preg_match_all()` pattern-order capture matrix.
pub(in crate::interpreter) fn eval_preg_match_all_pattern_order_array(
    subject: &[u8],
    captures: &[Captures<'_>],
    capture_count: usize,
    names: &[(Vec<u8>, usize)],
    flags: i64,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let offset_capture = flags & EVAL_PREG_OFFSET_CAPTURE != 0;
    let unmatched_as_null = flags & EVAL_PREG_UNMATCHED_AS_NULL != 0;
    let mut outer = values.array_new(capture_count)?;
    for capture_index in 0..capture_count {
        let mut row = values.array_new(captures.len())?;
        for (match_index, capture) in captures.iter().enumerate() {
            let key =
                values.int(i64::try_from(match_index).map_err(|_| EvalStatus::RuntimeFatal)?)?;
            let value = eval_preg_capture_value(
                subject,
                capture,
                capture_index,
                offset_capture,
                unmatched_as_null,
                values,
            )?;
            row = values.array_set(row, key, value)?;
        }
        let key =
            values.int(i64::try_from(capture_index).map_err(|_| EvalStatus::RuntimeFatal)?)?;
        outer = values.array_set(outer, key, row)?;
        if let Some((name, _)) = names.iter().find(|(_, group)| *group == capture_index) {
            let name_key = values.string_bytes_value(name)?;
            let named_row = values.array_clone_shallow(row)?;
            outer = values.array_set(outer, name_key, named_row)?;
        }
    }
    // php-src appends a "MARK" row when any match carried a (*MARK:name).
    if captures.iter().any(|capture| capture.mark().is_some()) {
        let mut marks = values.array_new(captures.len())?;
        for (match_index, capture) in captures.iter().enumerate() {
            let key =
                values.int(i64::try_from(match_index).map_err(|_| EvalStatus::RuntimeFatal)?)?;
            let value = values.string_bytes_value(capture.mark().unwrap_or(b""))?;
            marks = values.array_set(marks, key, value)?;
        }
        let mark_key = values.string_bytes_value(b"MARK")?;
        outer = values.array_set(outer, mark_key, marks)?;
    }
    Ok(outer)
}

/// Builds PHP's `preg_match_all(..., PREG_SET_ORDER)` match-order capture matrix.
pub(in crate::interpreter) fn eval_preg_match_all_set_order_array(
    subject: &[u8],
    captures: &[Captures<'_>],
    capture_count: usize,
    names: &[(Vec<u8>, usize)],
    flags: i64,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let offset_capture = flags & EVAL_PREG_OFFSET_CAPTURE != 0;
    let unmatched_as_null = flags & EVAL_PREG_UNMATCHED_AS_NULL != 0;
    let mut outer = values.array_new(captures.len())?;
    for (match_index, capture) in captures.iter().enumerate() {
        let mut row = values.array_new(capture_count)?;
        for capture_index in 0..capture_count {
            let key =
                values.int(i64::try_from(capture_index).map_err(|_| EvalStatus::RuntimeFatal)?)?;
            let value = eval_preg_capture_value(
                subject,
                capture,
                capture_index,
                offset_capture,
                unmatched_as_null,
                values,
            )?;
            row = values.array_set(row, key, value)?;
            if let Some((name, _)) = names.iter().find(|(_, group)| *group == capture_index) {
                let name_key = values.string_bytes_value(name)?;
                let named = eval_preg_capture_value(
                    subject,
                    capture,
                    capture_index,
                    offset_capture,
                    unmatched_as_null,
                    values,
                )?;
                row = values.array_set(row, name_key, named)?;
            }
        }
        if let Some(mark) = capture.mark() {
            let mark_key = values.string_bytes_value(b"MARK")?;
            let mark_value = values.string_bytes_value(mark)?;
            row = values.array_set(row, mark_key, mark_value)?;
        }
        let key = values.int(i64::try_from(match_index).map_err(|_| EvalStatus::RuntimeFatal)?)?;
        outer = values.array_set(outer, key, row)?;
    }
    Ok(outer)
}

/// Dispatches by-value `preg_match_all()` calls after argument binding.
pub(in crate::interpreter) fn eval_preg_match_all_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match evaluated_args {
        [pattern, subject] => {
            eval_preg_match_all_result(*pattern, *subject, None, None, context, values)
        }
        [pattern, subject, _matches] => {
            values.warning(
                "preg_match_all(): Argument #3 ($matches) must be passed by reference, value given",
            )?;
            let (count, matches) = eval_preg_match_all_capture_result(
                *pattern, *subject, None, None, context, values,
            )?;
            values.release(matches)?;
            Ok(count)
        }
        [pattern, subject, _matches, flags] => {
            values.warning(
                "preg_match_all(): Argument #3 ($matches) must be passed by reference, value given",
            )?;
            let (count, matches) = eval_preg_match_all_capture_result(
                *pattern,
                *subject,
                Some(*flags),
                None,
                context,
                values,
            )?;
            values.release(matches)?;
            Ok(count)
        }
        [pattern, subject, _matches, flags, offset] => {
            values.warning(
                "preg_match_all(): Argument #3 ($matches) must be passed by reference, value given",
            )?;
            let (count, matches) = eval_preg_match_all_capture_result(
                *pattern,
                *subject,
                Some(*flags),
                Some(*offset),
                context,
                values,
            )?;
            values.release(matches)?;
            Ok(count)
        }
        _ => Err(EvalStatus::RuntimeFatal),
    }
}
