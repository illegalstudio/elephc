//! Purpose:
//! Answers whether a program can install a PHP error handler, so the optimizer knows when a
//! diagnostic raised by an otherwise pure expression can run user code.
//!
//! Called from:
//! - `crate::optimize::effect_analysis::collect_instance_dispatch_metadata()` and the
//!   exception-flow analysis.
//!
//! Key details:
//! - A direct call, a first-class callable and a callable name string all count.

use std::cell::Cell;

use crate::magic_constants::walker::{walk_program, Pass};
use crate::parser::ast::{CallableTarget, Expr, ExprKind, MagicConstant, Stmt};
use crate::span::Span;

/// Read-only walk that records whether `set_error_handler` is named anywhere.
struct HandlerFinder {
    found: Cell<bool>,
}

impl Pass for HandlerFinder {
    /// Leaves magic constants as they are.
    fn transform_magic(&self, _span: Span, constant: MagicConstant) -> ExprKind {
        ExprKind::MagicConstant(constant)
    }

    /// Records a mention of `set_error_handler` and returns the expression unchanged.
    fn transform_expr(&self, expr: Expr) -> Expr {
        let name = match &expr.kind {
            ExprKind::FunctionCall { name, .. }
            | ExprKind::FirstClassCallable(CallableTarget::Function(name)) => {
                Some(name.as_canonical())
            }
            ExprKind::StringLiteral(value) => Some(value.clone()),
            _ => None,
        };
        if name.is_some_and(|name| {
            name.trim_start_matches('\\').eq_ignore_ascii_case("set_error_handler")
        }) {
            self.found.set(true);
        }
        expr
    }
}

/// Returns whether the program names `set_error_handler`.
pub(super) fn installs_error_handler(stmts: &[Stmt]) -> bool {
    let mut finder = HandlerFinder { found: Cell::new(false) };
    walk_program(stmts.to_vec(), &mut finder);
    finder.found.get()
}
