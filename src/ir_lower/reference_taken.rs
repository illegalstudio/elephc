//! Purpose:
//! Finds the variables a program stores by reference as an array element (`&$name`).
//!
//! Called from:
//! - `crate::types::checker` through `array_reference_names()`.
//!
//! Key details:
//! - The scan is syntactic and over-approximates.

use std::cell::RefCell;
use std::collections::HashSet;

use crate::magic_constants::walker::{walk_program, Pass};
use crate::parser::ast::{Expr, ExprKind, MagicConstant, Stmt};
use crate::span::Span;

/// The walker hook that records the names taken by reference.
#[derive(Default)]
struct Scan {
    names: RefCell<HashSet<String>>,
}

impl Scan {
    /// Records `source` when it names a variable.
    fn take(&self, source: &Expr) {
        if let ExprKind::Variable(name) = &source.kind {
            self.names.borrow_mut().insert(name.clone());
        }
    }
}

impl Pass for Scan {
    /// Leaves a magic constant as written; this walk only reads.
    fn transform_magic(&self, _span: Span, mc: MagicConstant) -> ExprKind {
        ExprKind::MagicConstant(mc)
    }

    /// Records the `&$name` of an array element or other reference marker.
    fn transform_expr(&self, expr: Expr) -> Expr {
        if let ExprKind::Reference(source) = &expr.kind {
            self.take(source);
        }
        expr
    }
}

/// Returns the variables `body` stores by reference as an array element (`&$name`).
pub(crate) fn array_reference_names(body: &[Stmt]) -> HashSet<String> {
    let mut scan = Scan::default();
    walk_program(body.to_vec(), &mut scan);
    scan.names.into_inner()
}
