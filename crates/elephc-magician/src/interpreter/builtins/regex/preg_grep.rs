//! Purpose:
//! Eval registry entry and implementation for `preg_grep`.
//!
//! Called from:
//! - `crate::interpreter::builtins::hooks`.
//!
//! Key details:
//! - Mirrors the AOT prelude (`crate::pcre_prelude` in the compiler): the pattern is
//!   compiled once, each entry is matched as its string value and keeps its key, and a
//!   match error stops the scan. Before PHP 8.6 the call returns the entries collected so
//!   far; from 8.6 (php-src GH-11936) any error left in `preg_last_error()` makes it `false`.
//! - Each match runs against a cleared error slot, so a nested `preg_*` error raised by an
//!   entry's `__toString()` neither stops the scan nor counts as this call's own error; it
//!   is put back afterwards and stays visible through `preg_last_error()`, like php-src.
//! - An entry's string value is PHP's string conversion: an object runs `__toString()` (or
//!   throws PHP's conversion `Error`), and an array warns and matches as `"Array"`.
//! - Entry keys and values are leased temporaries, and a throwing `__toString()` releases
//!   the partial result before the exception propagates.
//! - A pattern php rejects warns and answers `false` (with `PREG_INTERNAL_ERROR`), like the
//!   compiled `preg_grep()`; every PHP modifier is implemented, so none is refused here.

use super::super::super::*;
use super::*;

/// `PREG_GREP_INVERT`: keep the entries that do not match.
const EVAL_PREG_GREP_INVERT: i64 = 1;

eval_builtin! {
    contract: "preg_grep",
    area: Regex,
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
    let evaluated = args
        .iter()
        .map(|arg| eval_expr(arg, context, scope, values))
        .collect::<Result<Vec<_>, _>>()?;
    eval_preg_grep_values_result(&evaluated, context, values)
}

/// Dispatches by-value `preg_grep()` calls after argument binding.
pub(in crate::interpreter) fn eval_preg_grep_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let (pattern, array, flags) = match evaluated_args {
        [pattern, array] => (*pattern, *array, None),
        [pattern, array, flags] => (*pattern, *array, Some(*flags)),
        _ => return Err(EvalStatus::RuntimeFatal),
    };
    if !eval_preg_is_array(array, values)? {
        return eval_throw_type_error(
            "preg_grep(): Argument #2 ($array) must be of type array",
            context,
            values,
        );
    }
    let flags = flags.map_or(Ok(0), |flags| eval_int_value(flags, values))?;
    eval_preg_grep_result(pattern, array, flags & EVAL_PREG_GREP_INVERT != 0, context, values)
}

/// Returns the entries of `array` whose string value matches (or, inverted, does not).
pub(in crate::interpreter) fn eval_preg_grep_result(
    pattern: RuntimeCellHandle,
    array: RuntimeCellHandle,
    invert: bool,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let pattern = values.cast_string(pattern)?;
    let regex = eval_preg_regex(pattern, "preg_grep", values);
    // The cast box is this call's own; the compiled regex no longer needs it.
    values.release(pattern)?;
    // A pattern php rejects warned already: false, with `PREG_INTERNAL_ERROR` recorded.
    let Some(regex) = regex? else {
        return values.bool_value(false);
    };
    let len = values.array_len(array)?;
    let mut result = values.assoc_new(len)?;
    match eval_preg_grep_fill(&regex, array, len, invert, &mut result, context, values) {
        // PHP 8.6 (php-src GH-11936) returns `false`, not the partial result, whenever the
        // scan leaves an error in `preg_last_error()`.
        Ok(()) if eval_preg_last_error_code() != 0
            && crate::eval_php_profile::eval_php_version_id() >= 80600 =>
        {
            eval_release_value(context, values, result)?;
            values.bool_value(false)
        }
        Ok(()) => Ok(result),
        // A throwing `__toString()` (or a failed runtime op) abandons the partial result; the
        // release keeps the original status, so the pending exception stays the one thrown.
        Err(status) => {
            let _ = eval_release_value(context, values, result);
            Err(status)
        }
    }
}

/// Copies the matching entries of `array` into `result`, stopping at a match error.
///
/// Each key and value read is a leased temporary released on every exit; `array_set`
/// retains what it stores.
fn eval_preg_grep_fill(
    regex: &Regex,
    array: RuntimeCellHandle,
    len: usize,
    invert: bool,
    result: &mut RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    for position in 0..len {
        let key = values.array_iter_key(array, position)?;
        let mut failed = false;
        with_eval_value_lease(key, context, values, |key, context, values| {
            let value = values.array_get(array, key)?;
            with_eval_value_lease(value, context, values, |value, context, values| {
                let subject = eval_preg_grep_subject(value.borrowed(), context, values)?;
                // `__toString()` may have run a failing `preg_*` call: match against a
                // cleared slot and put that nested error back unless this match fails.
                let nested_error = eval_preg_last_error_code();
                eval_preg_set_last_error(0);
                let matched = regex.is_match(&subject);
                failed = eval_preg_failed();
                if !failed {
                    eval_preg_set_last_error(nested_error);
                }
                if !failed && matched != invert {
                    *result = values.array_set(*result, key, value)?;
                }
                Ok(())
            })
        })?;
        if failed {
            break;
        }
    }
    Ok(())
}

/// Converts one entry to the bytes PHP matches: `__toString()` for objects (PHP's `Error`
/// without one), `"Array"` with PHP's warning for arrays, the scalar string otherwise.
fn eval_preg_grep_subject(
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Vec<u8>, EvalStatus> {
    let tag = values.type_tag(value)?;
    if matches!(tag, EVAL_TAG_ARRAY | EVAL_TAG_ASSOC) {
        values.warning("Warning: Array to string conversion\n")?;
        return Ok(b"Array".to_vec());
    }
    if tag == EVAL_TAG_CALLABLE {
        return eval_throw_error(
            "Object of class Closure could not be converted to string",
            context,
            values,
        );
    }
    if tag == EVAL_TAG_STRING {
        return values.string_bytes(value);
    }
    // Both the `__toString()` result and the scalar cast are temporaries this call owns.
    let converted = if tag == EVAL_TAG_OBJECT {
        eval_string_context_value(value, context, values)?
    } else {
        values.cast_string(value)?
    };
    let bytes = values.string_bytes(converted);
    values.release(converted)?;
    bytes
}
