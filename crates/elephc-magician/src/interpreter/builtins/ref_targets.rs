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
                    .map(|entry| {
                        // A by_ref entry belongs to a reference set: a direct-builtin
                        // write-back replaces the set's cell, and the set must own the
                        // new cell — set_respecting_references keeps the written entry
                        // Owned and its siblings Borrowed when handed Owned. Deriving the
                        // entry's own Borrowed flag instead would store the new cell with
                        // no owning entry at all, leaking it on every write.
                        if entry.flags().by_ref {
                            ScopeCellOwnership::Owned
                        } else {
                            entry.flags().ownership
                        }
                    })
                    .unwrap_or(ScopeCellOwnership::Owned)
            });
            for replaced in set_scope_cell(context, scope, name.clone(), value, ownership, values)? {
                values.release(replaced)?;
            }
            Ok(())
        }
        _ => {
            let written = write_back_method_ref_target(target, value, context, values);
            // Every write-back arm stores its own reference to value — array_set
            // retains for storage, property_set retains or casts into owned storage
            // (declared slots incref, the dynamic fallback increfs into the property
            // hash), static storage retains through store_borrowed_static_property,
            // reference_replace clones the incoming value, and invoker slots retain
            // their word — so the direct-builtin contract consumes the caller's
            // handle here on every arm, exactly like the Variable arm's set_scope_cell
            // transfer above. The single exception is a Cell target whose cell IS
            // the value: that arm no-ops and the handle stays with the caller.
            let consumed = !matches!(target, EvalReferenceTarget::Cell { cell } if *cell == value);
            match (written, consumed) {
                (Ok(()), true) => release_expr_result(value, context, values),
                (Ok(()), false) => Ok(()),
                (Err(status), _) => Err(status),
            }
        }
    }
}
