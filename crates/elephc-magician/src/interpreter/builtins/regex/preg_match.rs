//! Purpose:
//! Eval registry entry and implementation for `preg_match`.
//!
//! Called from:
//! - `crate::interpreter::builtins::hooks` and special by-ref call handling.
//!
//! Key details:
//! - This file owns registry metadata, direct dispatch, by-value dispatch, and
//! - `$matches` writeback for `preg_match()`.
//! - `$offset` counts negative values from the subject end and clamps them to zero;
//!   positive overflow returns `false`, while `PHP_INT_MIN` throws `ValueError`.
use super::super::super::*;
use super::super::spec::EvalBuiltinDefaultValue;
use super::super::*;
use super::*;

eval_builtin! {
    name: "preg_match",
    area: Regex,
    params: [
        pattern,
        subject,
        matches: by_ref = EvalBuiltinDefaultValue::EmptyArray,
        flags = EvalBuiltinDefaultValue::Int(0),
        offset = EvalBuiltinDefaultValue::Int(0),
    ],
    by_ref: [matches],
    direct: PregMatch,
    values: PregMatch,
}


/// Evaluates PHP `preg_match()` over eval expressions.
pub(in crate::interpreter) fn eval_builtin_preg_match(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match args {
        [pattern, subject] => {
            let pattern = eval_expr(pattern, context, scope, values)?;
            let subject = eval_expr(subject, context, scope, values)?;
            eval_preg_match_result(pattern, subject, context, values)
        }
        [pattern, subject, matches] => {
            let pattern = eval_expr(pattern, context, scope, values)?;
            let subject = eval_expr(subject, context, scope, values)?;
            let matches_target = eval_preg_matches_target(matches, context, scope, values)?;
            let (result, matches_array) =
                eval_preg_match_capture_result(pattern, subject, None, None, context, values)?;
            eval_write_preg_matches_target(&matches_target, matches_array, context, values)?;
            Ok(result)
        }
        [pattern, subject, matches, flags] => {
            let pattern = eval_expr(pattern, context, scope, values)?;
            let subject = eval_expr(subject, context, scope, values)?;
            let matches_target = eval_preg_matches_target(matches, context, scope, values)?;
            let flags = eval_expr(flags, context, scope, values)?;
            let (result, matches_array) =
                eval_preg_match_capture_result(pattern, subject, Some(flags), None, context, values)?;
            eval_write_preg_matches_target(&matches_target, matches_array, context, values)?;
            Ok(result)
        }
        [pattern, subject, matches, flags, offset] => {
            let pattern = eval_expr(pattern, context, scope, values)?;
            let subject = eval_expr(subject, context, scope, values)?;
            let matches_target = eval_preg_matches_target(matches, context, scope, values)?;
            let flags = eval_expr(flags, context, scope, values)?;
            let offset = eval_expr(offset, context, scope, values)?;
            let (result, matches_array) = eval_preg_match_capture_result(
                pattern, subject, Some(flags), Some(offset), context, values,
            )?;
            eval_write_preg_matches_target(&matches_target, matches_array, context, values)?;
            Ok(result)
        }
        _ => Err(EvalStatus::RuntimeFatal),
    }
}

/// Evaluates PHP `preg_match()` over full eval call metadata.
pub(in crate::interpreter) fn eval_builtin_preg_match_call(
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
        return eval_preg_match_result_offset(pattern.value, subject.value, offset, context, values);
    };
    let target = matches
        .ref_target
        .clone()
        .ok_or(EvalStatus::RuntimeFatal)?;
    let (result, matches_array) =
        eval_preg_match_capture_result(pattern.value, subject.value, flags, offset, context, values)?;
    eval_write_preg_matches_target(&target, matches_array, context, values)?;
    Ok(result)
}

/// Returns whether one regex matches a subject after eval-aware argument validation.
pub(in crate::interpreter) fn eval_preg_match_result(
    pattern: RuntimeCellHandle,
    subject: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let subject = eval_preg_subject_bytes("preg_match", "Argument #2 ($subject)", "string", subject, context, values)?;
    eval_preg_match_result_bytes(pattern, &subject, values)
}

/// Executes one already-normalized subject against a pattern.
fn eval_preg_match_result_bytes(
    pattern: RuntimeCellHandle,
    subject: &[u8],
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let Some(regex) = eval_preg_regex("preg_match", pattern, values)? else {
        return values.bool_value(false);
    };
    values.int(i64::from(regex.is_match(subject)))
}

/// Converts a subject while rejecting arrays with PHP's parameter TypeError.
///
/// `arg` is the php-src argument description (e.g. `"Argument #2 ($subject)"`) and
/// `types` the accepted type list (e.g. `"string"`, `"string|array"`).
pub(in crate::interpreter) fn eval_preg_subject_bytes(
    caller: &str,
    arg: &str,
    types: &str,
    subject: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Vec<u8>, EvalStatus> {
    let tag = values.type_tag(subject)?;
    if matches!(tag, EVAL_TAG_ARRAY | EVAL_TAG_ASSOC) {
        return eval_throw_type_error(
            &format!("{caller}(): {arg} must be of type {types}, array given"),
            context,
            values,
        );
    }
    if tag == EVAL_TAG_OBJECT {
        let identity = values.object_identity(subject)?;
        let (class_name, has_tostring) = if let Some(class) = context.dynamic_object_class(identity) {
            let class_name = class.name().to_string();
            let has_tostring = context.class_method(&class_name, "__toString").is_some_and(
                |(_, method)| {
                    method.visibility() == EvalVisibility::Public
                        && !method.is_static()
                        && !method.is_abstract()
                        && method.params().is_empty()
                },
            );
            (class_name, has_tostring)
        } else {
            let class_name = runtime_object_class_name(subject, values)?;
            let normalized_name = class_name.trim_start_matches('\\');
            let has_reflection_tostring = context.eval_reflection_class_name(identity).is_some()
                || context.eval_reflection_function_name(identity).is_some()
                || context.eval_reflection_method(identity).is_some()
                || context.eval_reflection_property(identity).is_some()
                || context.eval_reflection_class_constant(identity).is_some()
                || [
                    "ReflectionParameter",
                    "ReflectionNamedType",
                    "ReflectionUnionType",
                    "ReflectionIntersectionType",
                ]
                .iter()
                .any(|name| normalized_name.eq_ignore_ascii_case(name));
            let has_tostring = has_reflection_tostring
                || eval_aot_method_dispatch_metadata_in_hierarchy(
                    &class_name,
                    "__toString",
                    context,
                    values,
                )?
                .is_some();
            (class_name, has_tostring)
        };
        if !has_tostring {
            return eval_throw_type_error(
                &format!(
                    "{caller}(): {arg} must be of type {types}, {} given",
                    class_name.trim_start_matches('\\')
                ),
                context,
                values,
            );
        }
        let subject = eval_string_context_value(subject, context, values)?;
        let bytes = values.string_bytes(subject)?;
        values.release(subject)?;
        return Ok(bytes);
    }
    values.string_bytes(subject)
}

/// Validates an argument that php-src requires to be an array (preg_grep/preg_filter).
pub(in crate::interpreter) fn eval_preg_array_subject(
    caller: &str,
    arg: &str,
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    if values.is_array_like(value)? {
        return Ok(());
    }
    let tag = values.type_tag(value)?;
    let type_name = eval_gettype_name(tag);
    eval_throw_type_error(
        &format!("{caller}(): {arg} must be of type array, {type_name} given"),
        context,
        values,
    )
}

/// Returns whether one regex matches the subject at or after `$offset`.
pub(in crate::interpreter) fn eval_preg_match_result_offset(
    pattern: RuntimeCellHandle,
    subject: RuntimeCellHandle,
    offset: Option<RuntimeCellHandle>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let Some(regex) = eval_preg_regex("preg_match", pattern, values)? else {
        return values.bool_value(false);
    };
    let subject = eval_preg_subject_bytes("preg_match", "Argument #2 ($subject)", "string", subject, context, values)?;
    let Some(offset) = eval_preg_match_offset(offset, &subject, context, values)? else {
        return values.bool_value(false);
    };
    let matched = regex.captures_from(&subject, offset).is_some();
    if matched {
        values.int(1)
    } else if eval_preg_last_error() == PREG_CODE_NO_ERROR {
        values.int(0)
    } else {
        values.bool_value(false)
    }
}

/// Returns the match flag plus PHP `$matches` capture array for one regex search.
pub(in crate::interpreter) fn eval_preg_match_capture_result(
    pattern: RuntimeCellHandle,
    subject: RuntimeCellHandle,
    flags: Option<RuntimeCellHandle>,
    offset: Option<RuntimeCellHandle>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(RuntimeCellHandle, RuntimeCellHandle), EvalStatus> {
    let Some(regex) = eval_preg_regex("preg_match", pattern, values)? else {
        let empty = values.array_new(0)?;
        return Ok((values.bool_value(false)?, empty));
    };
    let flags = eval_preg_match_flags_checked(flags, context, values)?;
    let offset_capture = flags & EVAL_PREG_OFFSET_CAPTURE != 0;
    let unmatched_as_null = flags & EVAL_PREG_UNMATCHED_AS_NULL != 0;
    let subject = eval_preg_subject_bytes("preg_match", "Argument #2 ($subject)", "string", subject, context, values)?;
    let Some(offset) = eval_preg_match_offset(offset, &subject, context, values)? else {
        let empty = values.array_new(0)?;
        return Ok((values.bool_value(false)?, empty));
    };
    if let Some(captures) = regex.captures_from(&subject, offset) {
        let matches = eval_preg_capture_array_named(
            &subject,
            Some(&captures),
            regex.named_captures(),
            offset_capture,
            unmatched_as_null,
            values,
        )?;
        let matched = values.int(1)?;
        return Ok((matched, matches));
    }
    if eval_preg_last_error() != PREG_CODE_NO_ERROR {
        let empty = values.array_new(0)?;
        return Ok((values.bool_value(false)?, empty));
    }
    let matches =
        eval_preg_capture_array(&subject, None, offset_capture, unmatched_as_null, values)?;
    let matched = values.int(0)?;
    Ok((matched, matches))
}

/// Resolves `preg_match()`'s `$offset`, returning `None` for php-src's false path.
pub(in crate::interpreter) fn eval_preg_match_offset(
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
            "preg_match(): Argument #5 ($offset) must be greater than {offset}"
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

/// Validates `preg_match()` flags like PHP 8 and throws `ValueError` on bad flags.
pub(in crate::interpreter) fn eval_preg_match_flags_checked(
    flags: Option<RuntimeCellHandle>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<i64, EvalStatus> {
    let Some(flags) = flags else {
        return Ok(0);
    };
    let flags = eval_int_value(flags, values)?;
    let supported = EVAL_PREG_OFFSET_CAPTURE | EVAL_PREG_UNMATCHED_AS_NULL;
    if flags & !supported != 0 {
        let message = "preg_match(): Argument #4 ($flags) must be a PREG_* constant";
        let exception = values.new_object("ValueError")?;
        let message = values.string(message)?;
        let code = values.int(0)?;
        values.construct_object(exception, vec![message, code])?;
        context.set_pending_throw(exception);
        return Err(EvalStatus::UncaughtThrowable);
    }
    Ok(flags)
}

/// Dispatches by-value `preg_match()` calls after argument binding.
pub(in crate::interpreter) fn eval_preg_match_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match evaluated_args {
        [pattern, subject] => eval_preg_match_result(*pattern, *subject, context, values),
        [pattern, subject, _matches] => {
            values.warning(
                "preg_match(): Argument #3 ($matches) must be passed by reference, value given",
            )?;
            let (matched, matches) =
                eval_preg_match_capture_result(*pattern, *subject, None, None, context, values)?;
            values.release(matches)?;
            Ok(matched)
        }
        [pattern, subject, _matches, flags] => {
            values.warning(
                "preg_match(): Argument #3 ($matches) must be passed by reference, value given",
            )?;
            let (matched, matches) = eval_preg_match_capture_result(
                *pattern,
                *subject,
                Some(*flags),
                None,
                context,
                values,
            )?;
            values.release(matches)?;
            Ok(matched)
        }
        [pattern, subject, _matches, flags, offset] => {
            values.warning(
                "preg_match(): Argument #3 ($matches) must be passed by reference, value given",
            )?;
            let (matched, matches) = eval_preg_match_capture_result(
                *pattern,
                *subject,
                Some(*flags),
                Some(*offset),
                context,
                values,
            )?;
            values.release(matches)?;
            Ok(matched)
        }
        _ => Err(EvalStatus::RuntimeFatal),
    }
}
