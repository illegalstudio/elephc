//! Purpose:
//! Shared caller-lvalue writeback helpers for direct by-reference eval builtins.
//!
//! Called from:
//! - `crate::interpreter::builtins` modules that implement PHP builtins with
//!   direct by-reference output parameters.
//!
//! Key details:
//! - Variable writes can request a specific scope-cell ownership, while object,
//!   static-property, and array-element targets reuse method by-reference
//!   writeback semantics.

use super::super::*;

/// Writes a direct by-reference builtin result back to the captured caller lvalue.
pub(in crate::interpreter) fn eval_write_direct_ref_target(
    target: &EvalReferenceTarget,
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
    variable_ownership: Option<ScopeCellOwnership>,
) -> Result<(), EvalStatus> {
    match target {
        EvalReferenceTarget::Variable { scope, name } => {
            let Some(scope) = (unsafe { scope.as_mut() }) else {
                return Err(EvalStatus::RuntimeFatal);
            };
            let ownership = variable_ownership.unwrap_or_else(|| {
                scope_entry(context, scope, name)
                    .filter(|entry| entry.flags().is_visible())
                    .map(|entry| entry.flags().ownership)
                    .unwrap_or(ScopeCellOwnership::Owned)
            });
            for replaced in set_scope_cell(context, scope, name.clone(), value, ownership, values)? {
                values.release(replaced)?;
            }
            Ok(())
        }
        _ => write_back_method_ref_target(target, value, context, values),
    }
}

/// Hands a freshly built value to the caller lvalue, consuming its owner on every path.
///
/// Variable storage adopts the owner. Every other target retains the value it stores, so the
/// original owner is retired here.
pub(in crate::interpreter) fn eval_consume_direct_ref_target(
    target: &EvalReferenceTarget,
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    if matches!(target, EvalReferenceTarget::Variable { .. }) {
        let ownership = Some(ScopeCellOwnership::Owned);
        return eval_write_direct_ref_target(target, value, context, values, ownership);
    }
    let written = eval_write_direct_ref_target(target, value, context, values, None);
    let released = eval_release_value(context, values, value);
    written.and(released)
}
