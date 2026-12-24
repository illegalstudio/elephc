//! Purpose:
//! Decides when `&`, `|` and `^` can meet two strings at run time, where PHP combines bytes and
//! answers a string instead of an int.
//!
//! Called from:
//! - `crate::types::checker` for the operator's result type and accepted operands.
//! - `crate::ir_lower` for the matching lowering and for the types predicted before lowering.
//!
//! Key details:
//! - Checker and lowering share these answers, so a result one of them boxes is boxed by both.
//! - An operand whose own operator always yields a number keeps the plain integer path, so mask and
//!   hash arithmetic over boxed integers is not slowed down by a run-time test.

use crate::parser::ast::{BinOp, CastType, Expr, ExprKind};
use crate::types::PhpType;

/// Returns whether `op` combines two strings byte by byte. The shifts never do.
pub(crate) fn combines_bytes(op: &BinOp) -> bool {
    matches!(op, BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor)
}

/// Returns whether the expression's own shape rules out a string result, whatever its operands.
pub(crate) fn never_yields_string(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::IntLiteral(_)
        | ExprKind::FloatLiteral(_)
        | ExprKind::BoolLiteral(_)
        | ExprKind::Null
        | ExprKind::Negate(_)
        | ExprKind::Not(_)
        | ExprKind::InstanceOf { .. }
        | ExprKind::Cast { target: CastType::Int | CastType::Float | CastType::Bool, .. } => true,
        ExprKind::BitNot(inner) | ExprKind::ErrorSuppress(inner) => never_yields_string(inner),
        ExprKind::BinaryOp { left, op, right } => match op {
            BinOp::Concat | BinOp::NullCoalesce => false,
            op if combines_bytes(op) => never_yields_string(left) || never_yields_string(right),
            _ => true,
        },
        ExprKind::Ternary { then_expr, else_expr, .. } => {
            never_yields_string(then_expr) && never_yields_string(else_expr)
        }
        _ => false,
    }
}

/// Returns whether a value of this type can hold a string at run time.
pub(crate) fn type_may_be_string(ty: &PhpType) -> bool {
    match ty {
        PhpType::Str | PhpType::Mixed => true,
        PhpType::Union(members) => members.iter().any(type_may_be_string),
        _ => false,
    }
}

/// Returns whether both operands can be strings, so the operator needs a run-time decision
/// unless both are statically `string`.
pub(crate) fn may_combine_bytes(
    op: &BinOp, left: &Expr, left_ty: &PhpType, right: &Expr, right_ty: &PhpType,
) -> bool {
    combines_bytes(op)
        && type_may_be_string(left_ty) && !never_yields_string(left)
        && type_may_be_string(right_ty) && !never_yields_string(right)
}
