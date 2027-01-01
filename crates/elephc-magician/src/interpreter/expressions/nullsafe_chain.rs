//! Purpose:
//! Tells a `null` produced by a short-circuited `?->` chain apart from a real `null`, so the
//! rest of the chain is skipped without the warnings PHP keeps for real ones.
//!
//! Called from:
//! - The property, offset and method reads of `super::eval_expr_with_result_ownership()`.
//!
//! Key details:
//! - Every postfix node of a chain records on the context whether it was skipped, after its
//!   operands ran, so a chain nested in an argument or key cannot speak for the outer one.
//! - The record counts only when the receiver expression holds a `?->` hop.

use super::*;

/// Reports whether the postfix chain ending in `expr` holds a nullsafe hop.
fn has_nullsafe_hop(expr: &EvalExpr) -> bool {
    match expr {
        EvalExpr::NullsafePropertyGet { .. } | EvalExpr::NullsafeDynamicPropertyGet { .. }
        | EvalExpr::NullsafeMethodCall { .. } | EvalExpr::NullsafeDynamicMethodCall { .. } => true,
        EvalExpr::AtLine { value, .. } => has_nullsafe_hop(value),
        EvalExpr::PropertyGet { object, .. } | EvalExpr::DynamicPropertyGet { object, .. }
        | EvalExpr::MethodCall { object, .. } | EvalExpr::DynamicMethodCall { object, .. } => {
            has_nullsafe_hop(object)
        }
        EvalExpr::ArrayGet { array, .. } => has_nullsafe_hop(array),
        _ => false,
    }
}

/// Reports whether evaluating `receiver`, the last expression evaluated, short-circuited.
pub(in crate::interpreter) fn chain_stopped(receiver: &EvalExpr, context: &ElephcEvalContext) -> bool {
    has_nullsafe_hop(receiver) && context.chain_stopped()
}

/// Records that this node of a chain was skipped, and returns its `null`.
pub(super) fn skip_link(
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    context.set_chain_stopped(true);
    values.null()
}

/// Records that this node of a chain ran, and returns its result.
pub(super) fn ran_link(
    result: Result<RuntimeCellHandle, EvalStatus>,
    context: &mut ElephcEvalContext,
) -> Result<RuntimeCellHandle, EvalStatus> {
    context.set_chain_stopped(false);
    result
}
