//! Purpose:
//! Decides when `&`, `|` and `^` can meet two strings at run time, where PHP combines bytes and
//! answers a string instead of an int, and which operands a bitwise operator can refuse.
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

/// Returns whether PHP's compiler exchanges the operands: a literal left operand of a commutative
/// operator moves to the right, which only the `Unsupported operand types` message shows.
pub(crate) fn exchanges_operands(op: &BinOp, left: &Expr, right: &Expr) -> bool {
    combines_bytes(op) && is_literal(left) && !is_literal(right)
}

/// Returns whether the expression is a scalar literal, a negated number included.
pub(crate) fn is_literal(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::IntLiteral(_) | ExprKind::FloatLiteral(_) | ExprKind::StringLiteral(_)
        | ExprKind::BoolLiteral(_) | ExprKind::Null => true,
        ExprKind::Negate(inner) => is_literal(inner),
        _ => false,
    }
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
        ExprKind::FunctionCall { name, .. } => is_numeric_builtin(name.as_str()),
        _ => false,
    }
}

/// Returns whether the resolved global function is a builtin declared `mixed` for the `int|float`
/// it always answers. Lowering may fuse such a call, which hides it from the operand's own IR.
fn is_numeric_builtin(name: &str) -> bool {
    let name = name.trim_start_matches('\\');
    ["array_sum", "array_product", "abs"].iter().any(|builtin| name.eq_ignore_ascii_case(builtin))
}

/// Returns whether `op` converts both operands to integers unless both are strings.
pub(crate) fn is_bitwise(op: &BinOp) -> bool {
    combines_bytes(op) || matches!(op, BinOp::ShiftLeft | BinOp::ShiftRight)
}

/// Returns whether the expression's own shape rules out every value a bitwise operator refuses
/// with a `TypeError`. Unlike `never_yields_string`, `+` counts only when it cannot unite arrays.
pub(crate) fn never_refused(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::BinaryOp { left, op: BinOp::Add, right } => never_refused(left) || never_refused(right),
        ExprKind::BinaryOp { left, op, right } if combines_bytes(op) => {
            never_refused(left) || never_refused(right)
        }
        ExprKind::BitNot(inner) | ExprKind::ErrorSuppress(inner) => never_refused(inner),
        ExprKind::Ternary { then_expr, else_expr, .. } => {
            never_refused(then_expr) && never_refused(else_expr)
        }
        ExprKind::StringLiteral(text) => has_numeric_prefix(text),
        _ => never_yields_string(expr),
    }
}

/// Returns whether a string starts with a number once PHP's leading whitespace and a sign are skipped.
fn has_numeric_prefix(text: &str) -> bool {
    let text = text.trim_start_matches([' ', '\n', '\r', '\t', '\x0b', '\x0c']);
    let text = text.strip_prefix(['+', '-']).unwrap_or(text);
    text.strip_prefix('.').unwrap_or(text).starts_with(|c: char| c.is_ascii_digit())
}

/// Returns whether a value of this type can be one a bitwise operator refuses.
pub(crate) fn type_may_be_refused(ty: &PhpType) -> bool {
    match ty {
        PhpType::Union(members) => members.iter().any(type_may_be_refused),
        PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::False | PhpType::Void
        | PhpType::Never | PhpType::TaggedScalar => false,
        _ => true,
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
