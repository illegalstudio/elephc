//! Purpose:
//! Evaluates PHP's case-insensitive `stristr()` using ASCII byte folding.
//!
//! Called from:
//! - Direct and already-evaluated Magician builtin dispatch.
//!
//! Key details:
//! - Search folds only ASCII letters, then returns bytes from the original haystack.

eval_builtin! {
    contract: "stristr",
    area: String,
    direct: Stristr,
    values: Stristr,
}

use super::super::super::*;

/// Evaluates the arguments and returns the matching suffix, preceding prefix, or `false`.
pub(in crate::interpreter) fn eval_builtin_stristr(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match args {
        [haystack, needle] => {
            let haystack = eval_expr(haystack, context, scope, values)?;
            let needle = eval_expr(needle, context, scope, values)?;
            eval_stristr_result(haystack, needle, false, values)
        }
        [haystack, needle, before_needle] => {
            let haystack = eval_expr(haystack, context, scope, values)?;
            let needle = eval_expr(needle, context, scope, values)?;
            let before_needle = eval_expr(before_needle, context, scope, values)?;
            let before_needle = values.truthy(before_needle)?;
            eval_stristr_result(haystack, needle, before_needle, values)
        }
        _ => Err(EvalStatus::RuntimeFatal),
    }
}

/// Searches without changing the returned bytes, including for non-ASCII input.
pub(in crate::interpreter) fn eval_stristr_result(
    haystack: RuntimeCellHandle,
    needle: RuntimeCellHandle,
    before_needle: bool,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let haystack = values.string_bytes(haystack)?;
    let needle = values.string_bytes(needle)?;
    let position = if needle.is_empty() {
        Some(0)
    } else {
        haystack
            .windows(needle.len())
            .position(|candidate| candidate.eq_ignore_ascii_case(&needle))
    };
    let Some(position) = position else {
        return values.bool_value(false);
    };
    let result = if before_needle {
        &haystack[..position]
    } else {
        &haystack[position..]
    };
    values.string_bytes_value(result)
}
