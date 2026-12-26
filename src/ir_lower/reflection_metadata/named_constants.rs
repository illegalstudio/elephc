//! Purpose:
//! Puts back the names of predefined constants (`PHP_INT_MAX`, `M_PI`, `PHP_EOL`) the lexer
//! replaced by their values, for the parts of the API that report a default as it is written.
//!
//! Called from:
//! - `super::callables` for source declarations and `super::engine_classes` for the engine's.
//!
//! Key details:
//! - Only the reported name and text use the result; a source default keeps its literal, which
//!   the evaluator reads directly.

use crate::names::Name;
use crate::parser::ast::{ArrayEntry, Expr, ExprKind};
use crate::span::Span;

/// Rebuilds a default with the constant `name_at` finds at the position of each literal.
pub(super) fn restore(expr: &Expr, name_at: &dyn Fn(Span) -> Option<&'static str>) -> Expr {
    let inner = |expr: &Expr| restore(expr, name_at);
    let boxed = |expr: &Expr| Box::new(restore(expr, name_at));
    let kind = match &expr.kind {
        ExprKind::IntLiteral(_) | ExprKind::FloatLiteral(_) | ExprKind::StringLiteral(_) => match name_at(expr.span) {
            Some(name) => ExprKind::ConstRef(Name::unqualified(name)),
            None => expr.kind.clone(),
        },
        ExprKind::Negate(value) => ExprKind::Negate(boxed(value)),
        ExprKind::BinaryOp { left, op, right } => {
            ExprKind::BinaryOp { left: boxed(left), op: op.clone(), right: boxed(right) }
        }
        ExprKind::Ternary { condition, then_expr, else_expr } => ExprKind::Ternary {
            condition: boxed(condition),
            then_expr: boxed(then_expr),
            else_expr: boxed(else_expr),
        },
        ExprKind::ArrayLiteral(items) => ExprKind::ArrayLiteral(items.iter().map(inner).collect()),
        ExprKind::ArrayLiteralAssoc(pairs) => {
            // An entry written without a key carries the value's position in its numbered key.
            let key = |key: &Expr, value: &Expr| if key.span == value.span { key.clone() } else { inner(key) };
            ExprKind::ArrayLiteralAssoc(pairs.iter().map(|(k, value)| (key(k, value), inner(value))).collect())
        }
        ExprKind::ArrayLiteralMixed(entries) => {
            ExprKind::ArrayLiteralMixed(entries.iter().cloned().map(|entry: ArrayEntry| entry.map_exprs(|expr| inner(&expr))).collect())
        }
        kind => kind.clone(),
    };
    Expr::new(kind, expr.span)
}
