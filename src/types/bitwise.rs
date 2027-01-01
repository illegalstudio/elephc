//! Purpose:
//! Decides the PHP type of `&`, `|` and `^`, which work byte by byte on two strings and on
//! integers otherwise.
//!
//! Called from:
//! - `crate::types::checker::inference`, for checked and for syntactic operand types.
//! - `crate::ir_lower::string_bitwise` and `crate::ir_lower::expr::array_cast_source`.
//!
//! Key details:
//! - The checker and the lowering must agree, so both ask [`string_result_type`].
//! - One operand that cannot hold a string makes the result an integer. That keeps `$x & 0xff`
//!   and hashing loops on unboxed integers.
//! - The syntactic typer answers `string` for every class constant, so [`syntactic_result_type`]
//!   only trusts operands whose form proves a string.

use crate::parser::ast::{BinOp, CastType, Expr, ExprKind};
use crate::types::PhpType;

/// Returns whether `op` is one of the three operators with a byte-wise string form.
pub(crate) fn is_byte_wise(op: &BinOp) -> bool {
    matches!(op, BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor)
}

/// Returns whether a value of this type may be a string at run time.
fn may_hold_string(ty: &PhpType) -> bool {
    match ty {
        PhpType::Str | PhpType::Mixed => true,
        PhpType::Union(members) => members.iter().any(may_hold_string),
        _ => false,
    }
}

/// Returns whether an expression's form rules out a string, whatever its operands hold.
///
/// Integer arithmetic is typed `mixed` because it can overflow to a float, so the type alone
/// would send `($a + $b) ^ ($c + $d)` to the run-time string check.
fn never_string(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::IntLiteral(_) | ExprKind::FloatLiteral(_) | ExprKind::BoolLiteral(_)
        | ExprKind::Null | ExprKind::Not(_) | ExprKind::Negate(_) => true,
        ExprKind::Cast { target, .. } => {
            matches!(target, CastType::Int | CastType::Float | CastType::Bool)
        }
        ExprKind::ErrorSuppress(inner) | ExprKind::BitNot(inner) => never_string(inner),
        ExprKind::BinaryOp { left, op, right } => match op {
            BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor => never_string(left) || never_string(right),
            BinOp::Concat | BinOp::NullCoalesce => false,
            _ => true,
        },
        _ => false,
    }
}

/// Returns the result type when both operands may be strings: `string` when both are, `mixed`
/// when only the run-time values can tell. `None` means the operator works on integers.
pub(crate) fn string_result_type(
    left: &Expr, left_ty: &PhpType, right: &Expr, right_ty: &PhpType,
) -> Option<PhpType> {
    if *left_ty == PhpType::Str && *right_ty == PhpType::Str {
        return Some(PhpType::Str);
    }
    if !may_hold_string(left_ty) || !may_hold_string(right_ty)
        || never_string(left) || never_string(right)
    {
        return None;
    }
    Some(PhpType::Mixed)
}

/// Returns whether an expression's form proves a string without any type information.
pub(crate) fn is_syntactic_string(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::StringLiteral(_) | ExprKind::Cast { target: CastType::String, .. } => true,
        ExprKind::ErrorSuppress(inner) | ExprKind::BitNot(inner) => is_syntactic_string(inner),
        ExprKind::BinaryOp { op: BinOp::Concat, .. } => true,
        ExprKind::BinaryOp { left, op, right } if is_byte_wise(op) => {
            is_syntactic_string(left) && is_syntactic_string(right)
        }
        _ => false,
    }
}

/// Returns the type of `&`, `|` or `^` from the operands' form alone.
///
/// One proven string beside an operand of unknown form (a constant, say) is `mixed`: storage
/// typed `int` could not hold the string that pair usually gives.
pub(crate) fn syntactic_result_type(left: &Expr, right: &Expr) -> PhpType {
    match (is_syntactic_string(left), is_syntactic_string(right)) {
        (true, true) => PhpType::Str,
        (true, false) if !never_string(right) => PhpType::Mixed,
        (false, true) if !never_string(left) => PhpType::Mixed,
        _ => PhpType::Int,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::span::Span;

    /// Builds an expression without a source position.
    fn expr(kind: ExprKind) -> Expr {
        Expr::new(kind, Span::dummy())
    }

    /// Builds a variable read.
    fn var(name: &str) -> Expr {
        expr(ExprKind::Variable(name.into()))
    }

    /// Only operands that may both hold strings leave the integer path.
    #[test]
    fn integer_operands_keep_the_integer_result() {
        let (a, b, int) = (var("a"), var("b"), expr(ExprKind::IntLiteral(255)));
        let sum = expr(ExprKind::BinaryOp {
            left: Box::new(var("a")), op: BinOp::Add, right: Box::new(var("b")),
        });
        let numeric = PhpType::Union(vec![PhpType::Int, PhpType::Float]);
        let nullable = PhpType::Union(vec![PhpType::Str, PhpType::Void]);
        let result = |l: &Expr, lt: &PhpType, r: &Expr, rt: &PhpType| string_result_type(l, lt, r, rt);
        assert_eq!(result(&a, &PhpType::Str, &b, &PhpType::Str), Some(PhpType::Str));
        assert_eq!(result(&a, &PhpType::Mixed, &b, &PhpType::Str), Some(PhpType::Mixed));
        assert_eq!(result(&a, &nullable, &b, &PhpType::Mixed), Some(PhpType::Mixed));
        assert_eq!(result(&a, &PhpType::Mixed, &int, &PhpType::Int), None);
        assert_eq!(result(&a, &PhpType::Mixed, &b, &numeric), None);
        assert_eq!(result(&sum, &PhpType::Mixed, &b, &PhpType::Mixed), None);
    }

    /// Class constants are not trusted to be strings, so flag defaults stay integers.
    #[test]
    fn syntactic_strings_need_proof() {
        let text = expr(ExprKind::StringLiteral("a".into()));
        let constant = expr(ExprKind::ConstRef("FLAG".into()));
        let int = expr(ExprKind::IntLiteral(1));
        assert_eq!(syntactic_result_type(&text, &text), PhpType::Str);
        assert_eq!(syntactic_result_type(&text, &constant), PhpType::Mixed);
        assert_eq!(syntactic_result_type(&constant, &constant), PhpType::Int);
        assert_eq!(syntactic_result_type(&text, &int), PhpType::Int);
    }
}
