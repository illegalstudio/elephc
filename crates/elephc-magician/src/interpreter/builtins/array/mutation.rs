//! Purpose:
//! Shared lvalue binding for source-sensitive array mutator builtins.
//!
//! Called from:
//! - `crate::interpreter::builtins::array` mutating builtin owners.
//!
//! Key details:
//! - The helper keeps the by-reference storage target together with the current
//!   array cell so callers can write back replacements after PHP-visible work.

use super::super::super::*;

/// Captures the first by-reference array mutator argument as a writable lvalue.
pub(in crate::interpreter) fn eval_array_mutation_lvalue_arg(
    arg: &EvalCallArg,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<(RuntimeCellHandle, EvalReferenceTarget), EvalStatus> {
    if arg.is_spread() || !matches!(arg.name(), None | Some("array")) {
        return Err(EvalStatus::RuntimeFatal);
    }
    let (array, target) = eval_call_arg_value(arg.value(), context, scope, values)?;
    let target = target.ok_or(EvalStatus::RuntimeFatal)?;
    if !matches!(values.type_tag(array)?, EVAL_TAG_ARRAY | EVAL_TAG_ASSOC) {
        return Err(EvalStatus::RuntimeFatal);
    }
    Ok((array, target))
}

/// Retires the index cells captured by a direct-builtin write-back target.
///
/// The direct args binding moves each evaluated index cell into the reference
/// target it returns, so after the write-back consumed the target the cells are
/// retired here. The dynamic registry path owns its targets through the argument
/// machinery and never comes through the direct declared calls that use this.
/// `PersistentArrayElement` keys are Rust-owned normalized keys, not cells.
pub(in crate::interpreter) fn release_direct_ref_target_cells(
    target: &EvalReferenceTarget,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    match target {
        EvalReferenceTarget::ArrayElement { index, .. } => {
            release_expr_result(*index, context, values)
        }
        EvalReferenceTarget::NestedArrayElement { array_target, index } => {
            release_expr_result(*index, context, values)?;
            release_direct_ref_target_cells(array_target, context, values)
        }
        _ => Ok(()),
    }
}
