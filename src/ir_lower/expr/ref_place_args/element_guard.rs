//! Purpose:
//! Refuses, before anything is read or written, an element that a pointer move cannot take.
//!
//! Called from:
//! - `super::lower_builtin_ref_place_call()`, for `next()`, `prev()`, `reset()` and `end()`.
//!
//! Key details:
//! - A missing or null element raises PHP's `TypeError` without the "Undefined array key"
//!   warning an ordinary read would give, and without storing a value its array cannot hold.
//! - A string container raises PHP's `Error` for references to string offsets.

use crate::ir_lower::context::LoweringContext;
use crate::names::Name;
use crate::parser::ast::{Expr, ExprKind, Stmt};
use crate::synthetic_class::{e_new_fq, e_str, s_expr, s_if, s_throw};
use crate::types::PhpType;

use super::static_place_type;

/// Throws when `place` is a string offset, or an element that is missing or null.
pub(super) fn guard_moved_element(
    ctx: &mut LoweringContext<'_, '_>,
    builtin: &str,
    place: &Expr,
    span: crate::span::Span,
) {
    let call = |name: &str, args: Vec<Expr>| {
        Expr::new(ExprKind::FunctionCall { name: Name::unqualified(name), args }, span)
    };
    let mut current = place;
    let mut containers = Vec::new();
    while let ExprKind::ArrayAccess { array, .. } = &current.kind {
        containers.push(array.as_ref());
        current = array;
    }
    for container in containers.into_iter().rev() {
        if matches!(
            static_place_type(ctx, container).map(|ty| ty.codegen_repr()),
            Some(PhpType::Array(_) | PhpType::AssocArray { .. })
        ) {
            continue;
        }
        let value = Expr::new(
            ExprKind::NullCoalesce {
                value: Box::new(container.clone()),
                default: Box::new(Expr::new(ExprKind::Null, span)),
            },
            span,
        );
        throw_when(
            ctx,
            call("is_string", vec![value]),
            "Error",
            "Cannot create references to/from string offsets",
            None,
            span,
        );
    }
    let missing = Expr::new(ExprKind::Not(Box::new(call("isset", vec![place.clone()]))), span);
    let message = format!(
        "{}(): Argument #1 ($array) must be of type array, null given",
        builtin.trim_start_matches('\\').to_ascii_lowercase()
    );
    // PHP creates the missing element as null before it refuses it. Only an element whose
    // array can hold null is created here: a typed array keeps its layout.
    let creates = static_place_type(ctx, place)
        .is_none_or(|ty| ty.codegen_repr() == PhpType::Mixed)
        .then(|| {
            s_expr(Expr::new(
                ExprKind::Assignment {
                    target: Box::new(place.clone()),
                    value: Box::new(Expr::new(ExprKind::Null, span)),
                    result_target: None,
                    prelude: Vec::new(),
                    conditional_value_temp: None,
                },
                span,
            ))
        });
    throw_when(ctx, missing, "TypeError", &message, creates, span);
}

/// Lowers `if (<condition>) { <first>; throw new \<class>(<message>); }` at `span`.
fn throw_when(
    ctx: &mut LoweringContext<'_, '_>,
    condition: Expr,
    class: &str,
    message: &str,
    first: Option<Stmt>,
    span: crate::span::Span,
) {
    let mut thrown = e_new_fq(class, vec![e_str(message)]);
    thrown.span = span;
    let mut throw = s_throw(thrown);
    throw.span = span;
    let mut body: Vec<Stmt> = first.into_iter().collect();
    for statement in &mut body {
        statement.span = span;
    }
    body.push(throw);
    let mut guard = s_if(condition, body, Vec::new(), None);
    guard.span = span;
    crate::ir_lower::stmt::lower_stmt(ctx, &guard);
}
