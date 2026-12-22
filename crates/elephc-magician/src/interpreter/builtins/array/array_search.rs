//! Purpose:
//! Declarative eval registry entry for `array_search`.
//!
//! Called from:
//! - `crate::interpreter::builtins::array`.
//!
//! Key details:
//! - Runtime behavior stays delegated to the array-search hook.
//! - A loose search converts an object compared with a string through `__toString()`.
//! - The scan owns each key, element read, and comparison result; only a matched
//!   `array_search()` key leaves it.
//! - `$strict` selects `===` over the default `==`, exactly as PHP's
//!   `array_search(mixed $needle, array $haystack, bool $strict = false)` does; `in_array()`
//!   shares the same scan.

use super::super::super::*;

eval_builtin! {
    contract: "array_search",
    area: Array,
    direct: ArraySearch,
    values: ArraySearch,
}
/// Dispatches direct eval calls for the `array_search` array builtin.
pub(in crate::interpreter) fn eval_array_search_declared_call(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_builtin_array_search("array_search", args, context, scope, values)
}

/// Dispatches evaluated-argument eval calls for the `array_search` array builtin.
pub(in crate::interpreter) fn eval_array_search_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let (needle, array, strict) = eval_array_search_value_args(evaluated_args, values)?;
    eval_array_search_result("array_search", needle, array, strict, context, values)
}

/// Splits evaluated `in_array()`/`array_search()` arguments into needle, haystack, and `$strict`.
///
/// A missing third argument is PHP's `false` default; any other arity is refused.
pub(in crate::interpreter) fn eval_array_search_value_args(
    evaluated_args: &[RuntimeCellHandle],
    values: &mut impl RuntimeValueOps,
) -> Result<(RuntimeCellHandle, RuntimeCellHandle, bool), EvalStatus> {
    match evaluated_args {
        [needle, array] => Ok((*needle, *array, false)),
        [needle, array, strict] => Ok((*needle, *array, values.truthy(*strict)?)),
        _ => Err(EvalStatus::RuntimeFatal),
    }
}

/// Evaluates PHP array search builtins over needle, haystack, and optional `$strict` expressions.
pub(in crate::interpreter) fn eval_builtin_array_search(
    name: &str,
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let (needle, array, strict) = match args {
        [needle, array] => (needle, array, None),
        [needle, array, strict] => (needle, array, Some(strict)),
        _ => return Err(EvalStatus::RuntimeFatal),
    };
    let needle = eval_expr(needle, context, scope, values)?;
    let array = eval_expr(array, context, scope, values)?;
    let strict = match strict {
        Some(strict) => {
            let strict = eval_expr(strict, context, scope, values)?;
            values.truthy(strict)?
        }
        None => false,
    };
    eval_array_search_result(name, needle, array, strict, context, values)
}

/// Searches an eval array with PHP's loose `==` comparison, or `===` when `strict` is set.
pub(in crate::interpreter) fn eval_array_search_result(
    name: &str,
    needle: RuntimeCellHandle,
    array: RuntimeCellHandle,
    strict: bool,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let len = values.array_len(array)?;
    for position in 0..len {
        let key = values.array_iter_key(array, position)?;
        let matched = eval_array_search_entry_matches(needle, array, key, strict, context, values);
        if matches!(matched, Ok(true)) && name == "array_search" {
            return Ok(key);
        }
        let released = values.release(key);
        if matched.and_then(|matched| released.map(|()| matched))? {
            return match name {
                "in_array" => values.bool_value(true),
                _ => Err(EvalStatus::UnsupportedConstruct),
            };
        }
    }
    match name {
        "in_array" => values.bool_value(false),
        "array_search" => values.bool_value(false),
        _ => Err(EvalStatus::UnsupportedConstruct),
    }
}

/// Compares the needle with the element stored under a borrowed key.
///
/// The element read and the boxed comparison result are owned here and released on every path,
/// including one where `__toString()` throws.
fn eval_array_search_entry_matches(
    needle: RuntimeCellHandle,
    array: RuntimeCellHandle,
    key: RuntimeCellHandle,
    strict: bool,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    let value = values.array_get(array, key)?;
    let equal = if strict {
        values.compare(EvalBinOp::StrictEq, needle, value)
    } else {
        eval_loose_compare_result(EvalBinOp::LooseEq, needle, value, context, values)
    };
    let matched = equal.and_then(|equal| {
        let matched = values.truthy(equal);
        let released = values.release(equal);
        matched.and_then(|matched| released.map(|()| matched))
    });
    let released = eval_release_value(context, values, value);
    matched.and_then(|matched| released.map(|()| matched))
}
