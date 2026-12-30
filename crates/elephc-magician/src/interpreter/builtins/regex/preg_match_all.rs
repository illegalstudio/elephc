//! Purpose:
//! Eval registry entry and implementation for `preg_match_all`.
//!
//! Called from:
//! - `crate::interpreter::builtins::hooks` and special by-ref call handling.
//!
//! Key details:
//! - This file owns registry metadata, direct dispatch, by-value dispatch, and
//! - capture-matrix assembly for `preg_match_all()`.
use super::super::super::*;
use super::super::*;
use super::*;

eval_builtin! {
    contract: "preg_match_all",
    area: Regex,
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
    let args = args.iter().cloned().map(EvalCallArg::positional).collect::<Vec<_>>();
    eval_builtin_preg_match_all_call(&args, context, scope, values)
}

/// Evaluates PHP `preg_match_all()` over full eval call metadata.
pub(in crate::interpreter) fn eval_builtin_preg_match_all_call(
    args: &[EvalCallArg],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    // Releasing the previous `$matches` (at the write, or when the argument owners drop after
    // the call) can run a destructor whose nested `preg_*` call resets the error state. php-src
    // empties `$matches` before matching, so the call's own outcome is restored last.
    let mut outcome = None;
    let result = with_eval_call_arguments(args, context, scope, values, |evaluated_args, context, _, values| {
        let (bound, _) = bind_evaluated_ref_builtin_args(
            &["pattern", "subject", "matches", "flags", "offset"],
            &evaluated_args,
            false,
        )?;
        let pattern = required_evaluated_ref_arg(&bound, 0)?;
        let subject = required_evaluated_ref_arg(&bound, 1)?;
        let flags = optional_evaluated_ref_arg(&bound, 3).map(|arg| arg.value);
        let offset = optional_evaluated_ref_arg(&bound, 4).map(|arg| arg.value);
        let offset = eval_preg_offset_value(offset, values)?;
        let Some(matches) = optional_evaluated_ref_arg(&bound, 2) else {
            eval_preg_match_all_require_supported_flags(flags, context, values)?;
            return eval_preg_match_all_result(pattern.value, subject.value, offset, context, values);
        };
        let target = matches
            .ref_target
            .clone()
            .ok_or(EvalStatus::RuntimeFatal)?;
        let flags = eval_preg_match_all_require_supported_flags(flags, context, values)?;
        let (result, matches_array) = eval_preg_match_all_capture_result(
            pattern.value, subject.value, flags, offset, context, values,
        )?;
        outcome = Some(eval_preg_last_error_code());
        eval_write_preg_matches_target(&target, matches_array, context, values)?;
        Ok(result)
    });
    if let (Some(code), Ok(_)) = (outcome, &result) {
        eval_preg_set_last_error(code);
    }
    result
}

/// Counts all non-overlapping regex matches from the PHP `$offset` without building captures.
///
/// An offset past the end returns `false`, as PHP does.
pub(in crate::interpreter) fn eval_preg_match_all_result(
    pattern: RuntimeCellHandle,
    subject: RuntimeCellHandle,
    offset: i64,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let Some(regex) = eval_preg_regex_or_false(pattern, values)? else {
        return values.bool_value(false);
    };
    let subject = eval_preg_subject_bytes(subject, values)?;
    eval_preg_check_offset(offset, subject.len(), "preg_match_all", context, values)?;
    let Some(start) = eval_preg_start_offset(offset, subject.len()) else {
        return values.bool_value(false);
    };
    let count = regex.captures_iter_from(&subject, start).count();
    if eval_preg_failed() {
        return values.bool_value(false);
    }
    values.int(i64::try_from(count).map_err(|_| EvalStatus::RuntimeFatal)?)
}

/// Returns the match count plus PHP's `$matches` array in the requested order.
///
/// The search starts at the PHP `$offset`; an offset past the end returns `false` with
/// an empty array, as PHP does.
pub(in crate::interpreter) fn eval_preg_match_all_capture_result(
    pattern: RuntimeCellHandle,
    subject: RuntimeCellHandle,
    flags: i64,
    offset: i64,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(RuntimeCellHandle, RuntimeCellHandle), EvalStatus> {
    let Some(regex) = eval_preg_regex_or_false(pattern, values)? else {
        // php-src leaves `$matches` untouched when the pattern fails to compile.
        let matches = values.null()?;
        let result = values.bool_value(false)?;
        return Ok((result, matches));
    };
    let capture_count = regex.captures_len();
    let subject = eval_preg_subject_bytes(subject, values)?;
    eval_preg_check_offset(offset, subject.len(), "preg_match_all", context, values)?;
    let Some(start) = eval_preg_start_offset(offset, subject.len()) else {
        let matches = values.array_new(0)?;
        let result = values.bool_value(false)?;
        return Ok((result, matches));
    };
    let captures: Vec<Captures<'_>> = regex.captures_iter_from(&subject, start).collect();
    let count = if eval_preg_failed() {
        values.bool_value(false)?
    } else {
        values.int(i64::try_from(captures.len()).map_err(|_| EvalStatus::RuntimeFatal)?)?
    };
    let matches = if flags & EVAL_PREG_SET_ORDER != 0 {
        eval_preg_match_all_set_order_array(&subject, &captures, capture_count, flags, &regex, values)?
    } else {
        eval_preg_match_all_pattern_order_array(&subject, &captures, capture_count, flags, &regex, values)?
    };
    Ok((count, matches))
}

/// Reads the flag value before selecting the count-only or capture path.
pub(in crate::interpreter) fn eval_preg_match_all_flags(
    flags: Option<RuntimeCellHandle>,
    values: &mut impl RuntimeValueOps,
) -> Result<i64, EvalStatus> {
    let Some(flags) = flags else {
        return Ok(EVAL_PREG_PATTERN_ORDER);
    };
    eval_int_value(flags, values)
}

/// Validates an eval `preg_match_all()` flag set, raising PHP's exact `ValueError`.
pub(in crate::interpreter) fn eval_preg_match_all_require_supported_flags(
    flags: Option<RuntimeCellHandle>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<i64, EvalStatus> {
    let flags = eval_preg_match_all_flags(flags, values)?;
    if !eval_preg_match_all_flags_supported(flags) {
        return eval_throw_builtin_value_error(
            "preg_match_all(): Argument #4 ($flags) must be a PREG_* constant",
            context,
            values,
        );
    }
    Ok(flags)
}

/// Recognizes the `PREG_*` flag combinations PHP accepts for `preg_match_all()`.
fn eval_preg_match_all_flags_supported(flags: i64) -> bool {
    let supported = EVAL_PREG_PATTERN_ORDER
        | EVAL_PREG_SET_ORDER
        | EVAL_PREG_OFFSET_CAPTURE
        | EVAL_PREG_UNMATCHED_AS_NULL;
    flags & !supported == 0
        && flags & (EVAL_PREG_PATTERN_ORDER | EVAL_PREG_SET_ORDER)
            != (EVAL_PREG_PATTERN_ORDER | EVAL_PREG_SET_ORDER)
}

/// Builds PHP's default `preg_match_all()` pattern-order capture matrix.
///
/// Each outer row holds one capture group across all matches; named groups also get a
/// string key in front of their numeric key, like php-src's final assembly loop.
pub(in crate::interpreter) fn eval_preg_match_all_pattern_order_array(
    subject: &[u8],
    captures: &[Captures<'_>],
    capture_count: usize,
    flags: i64,
    regex: &Regex,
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
        if let Some((name, _)) = regex
            .names()
            .iter()
            .find(|(_, capture)| *capture == capture_index)
        {
            let key = values.string_bytes_value(name)?;
            outer = values.array_set(outer, key, row)?;
        }
        let key =
            values.int(i64::try_from(capture_index).map_err(|_| EvalStatus::RuntimeFatal)?)?;
        outer = values.array_set(outer, key, row)?;
    }
    Ok(outer)
}

/// Builds PHP's `preg_match_all(..., PREG_SET_ORDER)` match-order capture matrix.
pub(in crate::interpreter) fn eval_preg_match_all_set_order_array(
    subject: &[u8],
    captures: &[Captures<'_>],
    capture_count: usize,
    flags: i64,
    regex: &Regex,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let offset_capture = flags & EVAL_PREG_OFFSET_CAPTURE != 0;
    let unmatched_as_null = flags & EVAL_PREG_UNMATCHED_AS_NULL != 0;
    let mut outer = values.array_new(captures.len())?;
    for (match_index, capture) in captures.iter().enumerate() {
        // PHP trims trailing unmatched groups from each row unless they become nulls.
        let row_len = eval_preg_visible_capture_len(capture, unmatched_as_null).min(capture_count);
        let mut row = values.array_new(row_len)?;
        for capture_index in 0..row_len {
            let value = eval_preg_capture_value(
                subject,
                capture,
                capture_index,
                offset_capture,
                unmatched_as_null,
                values,
            )?;
            if let Some((name, _)) = regex
                .names()
                .iter()
                .find(|(_, capture)| *capture == capture_index)
            {
                let key = values.string_bytes_value(name)?;
                row = values.array_set(row, key, value)?;
            }
            let key =
                values.int(i64::try_from(capture_index).map_err(|_| EvalStatus::RuntimeFatal)?)?;
            row = values.array_set(row, key, value)?;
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
        [pattern, subject] => eval_preg_match_all_result(*pattern, *subject, 0, context, values),
        [pattern, subject, _matches] => {
            values.warning(
                "preg_match_all(): Argument #3 ($matches) must be passed by reference, value given",
            )?;
            let (count, matches) = eval_preg_match_all_capture_result(
                *pattern,
                *subject,
                EVAL_PREG_PATTERN_ORDER,
                0,
                context,
                values,
            )?;
            values.release(matches)?;
            Ok(count)
        }
        [pattern, subject, _matches, flags] => {
            values.warning(
                "preg_match_all(): Argument #3 ($matches) must be passed by reference, value given",
            )?;
            let flags = eval_preg_match_all_require_supported_flags(Some(*flags), context, values)?;
            let (count, matches) =
                eval_preg_match_all_capture_result(*pattern, *subject, flags, 0, context, values)?;
            values.release(matches)?;
            Ok(count)
        }
        [pattern, subject, _matches, flags, offset] => {
            values.warning(
                "preg_match_all(): Argument #3 ($matches) must be passed by reference, value given",
            )?;
            let flags = eval_preg_match_all_require_supported_flags(Some(*flags), context, values)?;
            let offset = eval_preg_offset_value(Some(*offset), values)?;
            let (count, matches) =
                eval_preg_match_all_capture_result(*pattern, *subject, flags, offset, context, values)?;
            values.release(matches)?;
            Ok(count)
        }
        _ => Err(EvalStatus::RuntimeFatal),
    }
}
