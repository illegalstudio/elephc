//! Purpose:
//! Lowers same-local string accumulation with an explicit destination-owner transfer.
//!
//! Called from:
//! - `local_assignments::lower_assign` before ordinary retaining assignment lowering.
//!
//! Key details:
//! - The right side is the destination itself, or any expression that neither names it nor can
//!   write it (`eval()`, `extract()`, includes): php's order is then unobservable.
//! - RHS evaluation and string conversion finish before the adjacent load/append/store ownership
//!   transaction, so a throw leaves the destination untouched.
//! - Other expressions preserve ordinary concat evaluation and exception behavior.

use super::*;
use crate::parser::ast::BinOp;

/// Consumes one local owner only when evaluating the right side cannot observe or change it.
pub(super) fn try_lower(
    ctx: &mut LoweringContext<'_, '_>, name: &str, value: &Expr, span: Span,
) -> bool {
    let ExprKind::BinaryOp { op: BinOp::Concat, left, right } = &value.kind else {
        return false;
    };
    if !matches!(&left.kind, ExprKind::Variable(source) if source == name) { return false; }
    let Some(slot) = ctx.consuming_string_slot(name, span) else { return false; };
    let appends_itself = matches!(&right.kind, ExprKind::Variable(source) if source == name);
    // Naming the destination could leave the right side viewing the buffer the append replaces.
    if !appends_itself && super::element_write_order::expr_mentions_or_writes_local(right, name) {
        return false;
    }
    let rhs = lower_expr(ctx, right);
    let rhs = crate::ir_lower::expr::coerce_to_string_at_span(ctx, rhs, Some(right.span));
    let lhs = ctx.load_local(name, Some(span));
    let result = ctx.emit_owned_value(Op::StrAppend, vec![lhs.value, rhs.value],
        Some(Immediate::LocalSlot(slot)), PhpType::Str, Op::StrAppend.default_effects(), Some(span));
    ctx.store_consumed_string(name, slot, result, span);
    // Released after the store, which must stay adjacent to the append. A self-append borrows the
    // replaced buffer, which the transfer already disposed of.
    if !appends_itself {
        crate::ir_lower::expr::release_binary_operand_temporary(ctx, rhs, span);
    }
    true
}
