//! Purpose:
//! Eval registry entry and implementation for `preg_grep`.
//!
//! Called from:
//! - `crate::interpreter::builtins::hooks`.
//!
//! Key details:
//! - Returns the input array's matching entries with keys preserved;
//!   `PREG_GREP_INVERT` selects the non-matching entries instead.
//! - A malformed pattern warns and yields `false`, like php-src.

use super::super::super::*;
use super::super::spec::EvalBuiltinDefaultValue;
use super::*;

eval_builtin! {
    name: "preg_grep",
    area: Regex,
    params: [
        pattern,
        array,
        flags = EvalBuiltinDefaultValue::Int(0),
    ],
    direct: PregGrep,
    values: PregGrep,
}

/// Evaluates PHP `preg_grep()` over eval expressions.
pub(in crate::interpreter) fn eval_builtin_preg_grep(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match args {
        [pattern, array] => {
            let pattern = eval_expr(pattern, context, scope, values)?;
            let array = eval_expr(array, context, scope, values)?;
            eval_preg_grep_result(pattern, array, None, context, values)
        }
        [pattern, array, flags] => {
            let pattern = eval_expr(pattern, context, scope, values)?;
            let array = eval_expr(array, context, scope, values)?;
            let flags = eval_expr(flags, context, scope, values)?;
            eval_preg_grep_result(pattern, array, Some(flags), context, values)
        }
        _ => Err(EvalStatus::RuntimeFatal),
    }
}

/// Returns the entries of one array that match (or, inverted, fail) the pattern.
pub(in crate::interpreter) fn eval_preg_grep_result(
    pattern: RuntimeCellHandle,
    array: RuntimeCellHandle,
    flags: Option<RuntimeCellHandle>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let Some(regex) = eval_preg_regex("preg_grep", pattern, values)? else {
        return values.bool_value(false);
    };
    eval_preg_array_subject("preg_grep", "Argument #2 ($array)", array, context, values)?;
    let flags = eval_preg_grep_flags(flags, values)?;
    let invert = flags & EVAL_PREG_GREP_INVERT != 0;
    let len = values.array_len(array)?;
    let mut result = values.assoc_new(len)?;
    for position in 0..len {
        let key = values.array_iter_key(array, position)?;
        let entry = values.array_get(array, key)?;
        let entry = if values.type_tag(entry)? == EVAL_TAG_STRING {
            entry
        } else {
            values.cast_string(entry)?
        };
        let entry_bytes = values.string_bytes(entry)?;
        values.release(entry)?;
        let matched = regex.is_match(&entry_bytes);
        if eval_preg_last_error() != PREG_CODE_NO_ERROR {
            values.release(result)?;
            return values.bool_value(false);
        }
        if matched != invert {
            let value = values.string_bytes_value(&entry_bytes)?;
            result = values.array_set(result, key, value)?;
        }
    }
    Ok(result)
}

/// Returns supported `preg_grep()` flags.
pub(in crate::interpreter) fn eval_preg_grep_flags(
    flags: Option<RuntimeCellHandle>,
    values: &mut impl RuntimeValueOps,
) -> Result<i64, EvalStatus> {
    let Some(flags) = flags else {
        return Ok(0);
    };
    let flags = eval_int_value(flags, values)?;
    // Like php-src, unknown flag bits are ignored rather than rejected.
    Ok(flags & EVAL_PREG_GREP_INVERT)
}

/// Dispatches by-value `preg_grep()` calls after argument binding.
pub(in crate::interpreter) fn eval_preg_grep_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match evaluated_args {
        [pattern, array] => eval_preg_grep_result(*pattern, *array, None, context, values),
        [pattern, array, flags] => {
            eval_preg_grep_result(*pattern, *array, Some(*flags), context, values)
        }
        _ => Err(EvalStatus::RuntimeFatal),
    }
}
