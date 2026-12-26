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
use crate::runtime_hooks::owner_frames::{RuntimeOwnerSlot, with_runtime_owners};

/// Writes a direct by-reference builtin result back to the captured caller lvalue.
///
/// Consumes the owner of `value` whatever the target is: a variable adopts it, every other
/// storage retains its own, so the caller's is released here on success and on failure.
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
        _ => {
            let owner = RuntimeOwnerSlot::new(value);
            let (written, released) = with_runtime_owners(&owner, || {
                let written = write_back_method_ref_target(target, owner.borrowed(), context, values);
                (written, release_expr_result(owner.take(), context, values))
            });
            written.and(released)
        }
    }
}
