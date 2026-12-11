//! Purpose:
//! Declarative eval registry entry for `strstr`.
//!
//! Called from:
//! - `crate::interpreter::builtins::string`.
//!
//! Key details:
//! - Runtime dispatch is declared here and implemented through the strstr hook.

eval_builtin! {
    contract: "strstr",
    area: String,
    direct: Strstr,
    values: Strstr,
}

use super::super::super::*;

/// Evaluates PHP `strstr(...)` over haystack, needle, and optional prefix mode.
pub(in crate::interpreter) fn eval_builtin_strstr(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_string_search_operands(args, context, scope, values, eval_strstr_result)
}

/// Evaluates and retires the direct operands shared by the substring search hooks.
pub(super) fn eval_string_search_operands<V: RuntimeValueOps>(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut V,
    search: impl FnOnce(RuntimeCellHandle, RuntimeCellHandle, bool, &mut V) -> Result<RuntimeCellHandle, EvalStatus>,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let run = |args: &[RuntimeCellHandle], _: &mut ElephcEvalContext, _: &mut ElephcEvalScope, values: &mut V| {
        eval_string_search_values(args, values, search)
    };
    match args {
        [haystack, needle] => with_eval_operands(&[haystack, needle], context, scope, values, run),
        [haystack, needle, before_needle] => {
            with_eval_operands(&[haystack, needle, before_needle], context, scope, values, run)
        }
        _ => Err(EvalStatus::RuntimeFatal),
    }
}

/// Passes borrowed search inputs to the selected substring operation.
pub(in crate::interpreter) fn eval_string_search_values<V: RuntimeValueOps>(
    args: &[RuntimeCellHandle],
    values: &mut V,
    search: impl FnOnce(RuntimeCellHandle, RuntimeCellHandle, bool, &mut V) -> Result<RuntimeCellHandle, EvalStatus>,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match args {
        [haystack, needle] => search(*haystack, *needle, false, values),
        [haystack, needle, before_needle] => {
            let before_needle = values.truthy(*before_needle)?;
            search(*haystack, *needle, before_needle, values)
        }
        _ => Err(EvalStatus::RuntimeFatal),
    }
}

/// Returns the suffix or prefix selected by PHP `strstr()`, or `false` when absent.
pub(in crate::interpreter) fn eval_strstr_result(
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
        eval_find_subslice(&haystack, &needle, 0)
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

/// Finds `needle` inside `haystack` starting from one byte offset.
pub(in crate::interpreter) fn eval_find_subslice(
    haystack: &[u8],
    needle: &[u8],
    start: usize,
) -> Option<usize> {
    haystack
        .get(start..)?
        .windows(needle.len())
        .position(|window| window == needle)
        .map(|position| position + start)
}
