//! Purpose:
//! Rewrites `settype()` calls that name the `"array"`, `"object"` or `"null"` type into the
//! assignment they perform.
//!
//! Called from:
//! - `crate::name_resolver::expressions::resolve_expr()` for calls to the builtin.
//!
//! Key details:
//! - The builtin's lowering converts to scalar types only. An assignment is typed by the
//!   checker like any other, including inside loops.
//! - The result is `is_array()`, `is_object()` or `is_null()` of the assignment, which is the
//!   `true` that `settype()` returns.
//! - `"array"` and `"object"` read the place before writing it. The assignment is built like a
//!   compound one, so the place's receivers and indexes are evaluated once.

use super::resolved_name;
use crate::parser::ast::{CastType, Expr, ExprKind};
use crate::parser::expr::{cast_assignment_expression, plain_assignment_expression};
use crate::span::Span;

/// Returns the replacement for a resolved `settype()` call, or `None` to keep the call.
pub(super) fn rewrite(function_name: &str, args: &[Expr], span: Span) -> Option<ExprKind> {
    if !function_name.trim_start_matches('\\').eq_ignore_ascii_case("settype") {
        return None;
    }
    let (place, type_name) = arguments(args)?;
    let ExprKind::StringLiteral(type_name) = &type_name.kind else {
        return None;
    };
    if !is_assignable(place) {
        return None;
    }
    let cast = |target| cast_assignment_expression(place.clone(), target, span);
    let (predicate, assignment) = match type_name.to_ascii_lowercase().as_str() {
        "array" => ("is_array", cast(CastType::Array)),
        "object" => ("is_object", cast(CastType::Object)),
        "null" => (
            "is_null",
            plain_assignment_expression(place.clone(), Expr::new(ExprKind::Null, span), span),
        ),
        _ => return None,
    };
    Some(ExprKind::FunctionCall {
        name: resolved_name(predicate.to_string()),
        args: vec![assignment],
    })
}

/// Returns the `var` and `type` arguments of a call, given by position or by name.
fn arguments(args: &[Expr]) -> Option<(&Expr, &Expr)> {
    let [first, second] = args else {
        return None;
    };
    let named = |arg: &'_ Expr| match &arg.kind {
        ExprKind::NamedArg { name, .. } => Some(name.clone()),
        _ => None,
    };
    let value = |arg| match arg {
        &Expr { kind: ExprKind::NamedArg { ref value, .. }, .. } => &**value,
        other => other,
    };
    match (named(first).as_deref(), named(second).as_deref()) {
        (None, None) | (None, Some("type")) | (Some("var"), Some("type")) => {
            Some((value(first), value(second)))
        }
        (Some("type"), Some("var")) => Some((value(second), value(first))),
        _ => None,
    }
}

/// Returns true for an expression that names a place PHP can assign to.
fn is_assignable(place: &Expr) -> bool {
    matches!(
        place.kind,
        ExprKind::Variable(_)
            | ExprKind::ArrayAccess { .. }
            | ExprKind::PropertyAccess { .. }
            | ExprKind::DynamicPropertyAccess { .. }
            | ExprKind::StaticPropertyAccess { .. }
    )
}
