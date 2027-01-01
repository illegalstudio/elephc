//! Purpose:
//! Orders the operands of a binary operator whose left side is a plain variable and whose right
//! side can write variables.
//!
//! Called from:
//! - `super::numeric_binary::lower_binary()` for arithmetic, concatenation and comparisons,
//!   including the `$x op= rhs` statements the parser spells as `$x = $x op rhs`.
//!
//! Key details:
//! - PHP reads a variable operand when the operator runs, after the other operand was evaluated,
//!   so `$log .= f()` keeps what `f()` appended to `$log` itself.
//! - Loading a variable has no side effect, so evaluating the right operand first is unobservable
//!   except through the value read.

use super::*;

/// Lowers `left op right` with the right operand first when PHP would read `left` afterwards.
///
/// Returns `None` when source order and PHP's read order cannot differ.
pub(super) fn lower_with_late_variable_read(
    ctx: &mut LoweringContext<'_, '_>, left: &Expr, op: &BinOp, right: &Expr, expr: &Expr,
) -> Option<LoweredValue> {
    let late = matches!(left.kind, ExprKind::Variable(_))
        && !matches!(op, BinOp::And | BinOp::Or | BinOp::Xor | BinOp::NullCoalesce)
        && crate::optimize::expr_has_side_effects(right);
    if !late {
        return None;
    }
    let rhs = lower_expr(ctx, right);
    let lhs = lower_expr(ctx, left);
    Some(match op {
        BinOp::Concat => super::string_concat::lower_concat_from_values(ctx, lhs, rhs, expr),
        BinOp::Eq | BinOp::NotEq | BinOp::StrictEq | BinOp::StrictNotEq
        | BinOp::Lt | BinOp::Gt | BinOp::LtEq | BinOp::GtEq | BinOp::Spaceship => {
            super::comparisons::lower_compare_from_values(ctx, lhs, op, rhs, left, right, expr)
        }
        _ => super::numeric_binary::lower_numeric_binary_from_values(ctx, lhs, op, rhs, left, right, expr),
    })
}
