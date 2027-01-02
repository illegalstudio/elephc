//! Purpose:
//! Declarative eval registry entry for `array_search`.
//!
//! Called from:
//! - `crate::interpreter::builtins::array`.
//!
//! Key details:
//! - Runtime behavior stays delegated to the array-search hook.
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
    let mut evaluated = vec![needle, array];
    let strict = match strict {
        Some(strict) => {
            let strict = eval_expr(strict, context, scope, values)?;
            evaluated.push(strict);
            values.truthy(strict)?
        }
        None => false,
    };
    // The evaluated argument handles are owned by this dispatcher (borrow-marked
    // reads no-op on release) and are retired once the call no longer needs them.
    let result = eval_array_search_result(name, needle, array, strict, context, values);
    let mut cleanup = Ok(());
    for handle in evaluated {
        let released = release_expr_result(handle, context, values);
        if cleanup.is_ok() {
            cleanup = released;
        }
    }
    result.and_then(|result| cleanup.map(|()| result))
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
    let comparison = if strict { EvalBinOp::StrictEq } else { EvalBinOp::LooseEq };
    let len = values.array_len(array)?;
    // The iteration key, the element read and the comparison result are owned
    // handles — compare borrows its inputs and returns a fresh cell — retired
    // on every path. The key array_search returns as its result is the one
    // handle deliberately kept out of the operand list.
    let mut operands = Vec::new();
    let mut found = None;
    let built: Result<(), EvalStatus> = (|| {
        for position in 0..len {
            let key = values.array_iter_key(array, position)?;
            let value = values.array_get(array, key)?;
            let equal = values.compare(comparison, needle, value)?;
            let matched = values.truthy(equal)?;
            operands.push(value);
            operands.push(equal);
            if matched {
                match name {
                    "in_array" => {
                        operands.push(key);
                        found = Some(values.bool_value(true)?);
                    }
                    "array_search" => found = Some(key),
                    _ => return Err(EvalStatus::UnsupportedConstruct),
                }
                return Ok(());
            }
            operands.push(key);
        }
        Ok(())
    })();
    let mut cleanup = Ok(());
    for operand in operands {
        let released = release_expr_result(operand, context, values);
        if cleanup.is_ok() {
            cleanup = released;
        }
    }
    match (built, cleanup) {
        (Ok(()), Ok(())) => match (name, found) {
            (_, Some(result)) => Ok(result),
            ("in_array", None) => values.bool_value(false),
            ("array_search", None) => values.bool_value(false),
            _ => Err(EvalStatus::UnsupportedConstruct),
        },
        (Err(status), _) | (Ok(()), Err(status)) => {
            if let Some(result) = found {
                let _ = eval_release_value(context, values, result);
            }
            Err(status)
        }
    }
}
