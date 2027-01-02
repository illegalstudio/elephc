//! Purpose:
//! Binds and runs array mutator builtins for direct and dynamic calls.
//!
//! Called from:
//! - Direct source calls through `eval_builtin_array_mutating_declared_call()`.
//! - `crate::interpreter::builtins::registry::dynamic_mutation` for callable dispatch.
//!
//! Key details:
//! - The shared argument boundary owns every operand until the write-back has finished.
//! - Mutators only borrow bound arguments and hand their replacement array to the target.
//! - `Ok(None)` means the array operand has no caller storage to write to.

use super::array_pointer::eval_array_pointer_move;
use super::array_pop::eval_array_pop_shift_replacement;
use super::array_push::eval_array_push_unshift_replacement;
use super::array_splice::eval_array_splice_removed_and_replacement;
use super::array_walk::eval_array_walk_ref_result;
use super::sort::eval_array_sort_replacement;
use super::usort::eval_user_sort_replacement;
use super::super::super::*;

/// Runs a direct source-sensitive array mutator call against the caller's lvalue.
pub(in crate::interpreter) fn eval_builtin_array_mutating_declared_call(
    name: &str,
    args: &[EvalCallArg],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if name == "settype" {
        return eval_builtin_settype_call(args, context, scope, values);
    }
    with_eval_call_arguments(args, context, scope, values, |args, context, scope, values| {
        let array = args
            .iter()
            .enumerate()
            .find(|(index, arg)| arg.name.as_deref().map_or(*index == 0, |name| name == "array"))
            .map(|(_, arg)| arg.value)
            .ok_or(EvalStatus::RuntimeFatal)?;
        if !matches!(values.type_tag(array)?, EVAL_TAG_ARRAY | EVAL_TAG_ASSOC) {
            return Err(EvalStatus::RuntimeFatal);
        }
        eval_array_mutating_builtin(name, &args, Some(scope), context, values)?
            .ok_or(EvalStatus::RuntimeFatal)
    })
}

/// Runs one array mutator over borrowed evaluated arguments, or `None` without a writable array.
///
/// `lexical_scope` resolves callback names for direct calls; callable dispatch has none.
pub(in crate::interpreter) fn eval_array_mutating_builtin(
    name: &str,
    evaluated_args: &[EvaluatedCallArg],
    lexical_scope: Option<&ElephcEvalScope>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    match name {
        "array_walk" => eval_array_walk_mutation(evaluated_args, lexical_scope, context, values),
        "array_pop" | "array_shift" => {
            eval_array_pop_shift_mutation(name, evaluated_args, context, values)
        }
        "array_push" | "array_unshift" => {
            eval_array_push_unshift_mutation(name, evaluated_args, context, values)
        }
        "array_splice" => eval_array_splice_mutation(evaluated_args, context, values),
        "end" | "next" | "prev" | "reset" => {
            eval_array_pointer_mutation(name, evaluated_args, context, values)
        }
        "arsort" | "asort" | "krsort" | "ksort" | "natcasesort" | "natsort" | "rsort"
        | "shuffle" | "sort" => eval_array_sort_mutation(name, evaluated_args, context, values),
        "uasort" | "uksort" | "usort" => {
            eval_user_sort_mutation(name, evaluated_args, lexical_scope, context, values)
        }
        _ => Err(EvalStatus::RuntimeFatal),
    }
}

/// Evaluates an `array_walk()` call when the array argument is writable.
fn eval_array_walk_mutation(
    evaluated_args: &[EvaluatedCallArg],
    lexical_scope: Option<&ElephcEvalScope>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let (bound, _) =
        bind_evaluated_ref_builtin_args(&["array", "callback"], evaluated_args, false)?;
    let array = required_evaluated_ref_arg(&bound, 0)?;
    let callback = required_evaluated_ref_arg(&bound, 1)?;
    let Some(target) = array.ref_target.clone() else {
        return Ok(None);
    };
    eval_array_walk_ref_result(array.value, target, callback.value, lexical_scope, context, values).map(Some)
}

/// Evaluates an `array_pop()` or `array_shift()` call against a writable array.
fn eval_array_pop_shift_mutation(
    name: &str,
    evaluated_args: &[EvaluatedCallArg],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let (bound, _) = bind_evaluated_ref_builtin_args(&["array"], evaluated_args, false)?;
    let array = required_evaluated_ref_arg(&bound, 0)?;
    let Some(target) = array.ref_target.as_ref() else {
        return Ok(None);
    };
    let (result, replacement) = eval_array_pop_shift_replacement(name, array.value, values)?;
    let written = eval_consume_direct_ref_target(target, replacement, context, values);
    if written.is_err() {
        let _ = release_expr_result(result, context, values);
    }
    written.map(|()| Some(result))
}

/// Evaluates `array_push()` or `array_unshift()` calls against a writable array.
fn eval_array_push_unshift_mutation(
    name: &str,
    evaluated_args: &[EvaluatedCallArg],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let (bound, inserted) =
        bind_evaluated_ref_builtin_args(&["array", "values"], evaluated_args, true)?;
    let array = required_evaluated_ref_arg(&bound, 0)?;
    let Some(target) = array.ref_target.as_ref() else {
        return Ok(None);
    };
    if inserted.is_empty() {
        return Err(EvalStatus::RuntimeFatal);
    }
    let inserted_values = inserted.iter().map(|arg| arg.value).collect::<Vec<_>>();
    let replacement =
        eval_array_push_unshift_replacement(name, array.value, &inserted_values, values)?;
    let total = values.array_len(replacement);
    eval_consume_direct_ref_target(target, replacement, context, values)?;
    let total = i64::try_from(total?).map_err(|_| EvalStatus::RuntimeFatal)?;
    values.int(total).map(Some)
}

/// Evaluates an `array_splice()` call against a writable array.
fn eval_array_splice_mutation(
    evaluated_args: &[EvaluatedCallArg],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let (bound, _) = bind_evaluated_ref_builtin_args(
        &["array", "offset", "length", "replacement"],
        evaluated_args,
        false,
    )?;
    let array = required_evaluated_ref_arg(&bound, 0)?;
    let offset = required_evaluated_ref_arg(&bound, 1)?;
    let Some(target) = array.ref_target.as_ref() else {
        return Ok(None);
    };
    let length = optional_evaluated_ref_arg(&bound, 2).map(|arg| arg.value);
    let replacement_arg = optional_evaluated_ref_arg(&bound, 3).map(|arg| arg.value);
    let (removed, replacement) = eval_array_splice_removed_and_replacement(
        array.value,
        offset.value,
        length,
        replacement_arg,
        values,
    )?;
    let written = eval_consume_direct_ref_target(target, replacement, context, values);
    if written.is_err() {
        let _ = release_expr_result(removed, context, values);
    }
    written.map(|()| Some(removed))
}

/// Evaluates an internal array pointer call against a writable array.
fn eval_array_pointer_mutation(
    name: &str,
    evaluated_args: &[EvaluatedCallArg],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let (bound, _) = bind_evaluated_ref_builtin_args(&["array"], evaluated_args, false)?;
    let array = required_evaluated_ref_arg(&bound, 0)?;
    if array.ref_target.is_none() {
        return Ok(None);
    }
    let (cursor, result) = eval_array_pointer_move(name, array.value, context, values)?;
    context.set_array_cursor(array.value, cursor);
    Ok(Some(result))
}

/// Evaluates a standard array sort call against a writable array.
fn eval_array_sort_mutation(
    name: &str,
    evaluated_args: &[EvaluatedCallArg],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let params: &[&str] = if matches!(name, "ksort" | "krsort") {
        &["array", "flags"]
    } else {
        &["array"]
    };
    let (bound, _) = bind_evaluated_ref_builtin_args(params, evaluated_args, false)?;
    let array = required_evaluated_ref_arg(&bound, 0)?;
    let flags = match optional_evaluated_ref_arg(&bound, 1) {
        Some(flags) => eval_int_value(flags.value, values)?,
        None => 0,
    };
    let Some(target) = array.ref_target.as_ref() else {
        return Ok(None);
    };
    let replacement = eval_array_sort_replacement(name, array.value, flags, values)?;
    eval_consume_direct_ref_target(target, replacement, context, values)?;
    values.bool_value(true).map(Some)
}

/// Evaluates a user-comparator sort call against a writable array.
fn eval_user_sort_mutation(
    name: &str,
    evaluated_args: &[EvaluatedCallArg],
    lexical_scope: Option<&ElephcEvalScope>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let (bound, _) =
        bind_evaluated_ref_builtin_args(&["array", "callback"], evaluated_args, false)?;
    let array = required_evaluated_ref_arg(&bound, 0)?;
    let callback = required_evaluated_ref_arg(&bound, 1)?;
    let Some(target) = array.ref_target.as_ref() else {
        return Ok(None);
    };
    let replacement =
        eval_user_sort_replacement(name, array.value, callback.value, lexical_scope, context, values)?;
    eval_consume_direct_ref_target(target, replacement, context, values)?;
    values.bool_value(true).map(Some)
}
