//! Purpose:
//! Gives a function without a return type boxed elements in its inferred return when it can return
//! an array whose elements were written into boxed storage: a `static` that started empty, or a
//! `global`.
//!
//! Called from:
//! - The return inference of functions, methods and closures, for bodies without a declared return.
//!
//! Key details:
//! - `ir_lower::stmt::declarations::lower_static_var` keeps `static $s = []` boxed and
//!   `LoweringContext::global_alias_type` keeps every global boxed. An element write into a boxed
//!   container stores a boxed element. The environment still types the variable from its visible
//!   writes, so an inferred `array<int>` would describe slots the array does not have.
//! - A static is written only by its own body. A global can be written by any body, so its writes
//!   come from the whole program (`crate::global_decls::collect_element_written_globals`).
//! - A static its body uses by reference is boxed whatever it started with.
//! - Only packed results change: keyed results are converted while they are returned.
//! - A variable that is only assigned as a whole keeps the element type of what it was assigned.

use std::collections::HashSet;

use crate::parser::ast::{Expr, ExprKind, Stmt, StmtKind};
use crate::span::Span;
use crate::types::PhpType;

use super::loop_storage::{array_write_names, local_assignments};
use super::Checker;

impl Checker {
    /// Returns `inferred` with boxed elements when `body` can return an array written in boxed
    /// storage.
    ///
    /// A `function &name()` transfers the reference cell itself, and the cell of a static holds a
    /// boxed value, so its result is `mixed` rather than an array of boxed elements.
    pub(super) fn inferred_return_of_boxed_array(
        &self,
        body: &[Stmt],
        by_ref_return: bool,
        inferred: PhpType,
    ) -> PhpType {
        if by_ref_return && matches!(&inferred, PhpType::Array(_) | PhpType::AssocArray { .. }) {
            let boxed = returns_boxed_array(body, &HashSet::new(), &self.referenced_statics.referenced);
            return if boxed { PhpType::Mixed } else { inferred };
        }
        if !matches!(&inferred, PhpType::Array(element) if **element != PhpType::Mixed) {
            return inferred;
        }
        if returns_boxed_array(body, &self.element_written_globals, &self.referenced_statics.referenced) {
            PhpType::Array(Box::new(PhpType::Mixed))
        } else {
            inferred
        }
    }
}

/// Returns whether `body` can return an element-written static that started as `[]`, one of
/// `referenced_statics`, or one of `written_globals`, directly or through a local it was copied to. The order of the statements
/// does not matter: a write further down runs before the next call's return.
fn returns_boxed_array(
    body: &[Stmt],
    written_globals: &HashSet<String>,
    referenced_statics: &HashSet<(String, Span)>,
) -> bool {
    let mut statics = HashSet::new();
    let mut names = HashSet::new();
    visit_statements(body, &mut |stmt| match &stmt.kind {
        // A reference can write elements wherever the static is used.
        StmtKind::StaticVar { name, .. } if referenced_statics.contains(&(name.clone(), stmt.span)) => {
            names.insert(name.as_str());
        }
        StmtKind::StaticVar { name, init } => {
            if matches!(&init.kind, ExprKind::ArrayLiteral(items) if items.is_empty()) {
                statics.insert(name.as_str());
            }
        }
        StmtKind::Global { vars } => {
            names.extend(vars.iter().map(String::as_str).filter(|name| written_globals.contains(*name)));
        }
        _ => {}
    });
    if !statics.is_empty() {
        let written = array_write_names(body);
        names.extend(statics.into_iter().filter(|name| written.contains(name)));
    }
    if names.is_empty() {
        return false;
    }
    let assignments = local_assignments(body);
    loop {
        let known = names.len();
        for (name, value) in &assignments {
            if can_yield(value, &names) {
                names.insert(*name);
            }
        }
        if names.len() == known {
            break;
        }
    }
    let mut found = false;
    visit_statements(body, &mut |stmt| {
        if let StmtKind::Return(Some(value)) = &stmt.kind {
            found |= can_yield(value, &names);
        }
    });
    found
}

/// Returns whether the value of `expr` can be one of the locals in `names` itself.
fn can_yield(expr: &Expr, names: &HashSet<&str>) -> bool {
    match &expr.kind {
        ExprKind::Variable(name) => names.contains(name.as_str()),
        ExprKind::ErrorSuppress(value) | ExprKind::Assignment { value, .. } => {
            can_yield(value, names)
        }
        ExprKind::NullCoalesce { value, default } | ExprKind::ShortTernary { value, default } => {
            can_yield(value, names) || can_yield(default, names)
        }
        ExprKind::Ternary { then_expr, else_expr, .. } => {
            can_yield(then_expr, names) || can_yield(else_expr, names)
        }
        ExprKind::Match { arms, default, .. } => {
            arms.iter().any(|(_, value)| can_yield(value, names))
                || default.as_ref().is_some_and(|value| can_yield(value, names))
        }
        _ => false,
    }
}

/// Calls `visitor` for every statement of `body`, including those in nested blocks. Declarations
/// nested in the body are other bodies and are not entered.
fn visit_statements<'a>(body: &'a [Stmt], visitor: &mut dyn FnMut(&'a Stmt)) {
    for stmt in body {
        visitor(stmt);
        match &stmt.kind {
            StmtKind::If { then_body, elseif_clauses, else_body, .. } => {
                visit_statements(then_body, visitor);
                for (_, clause) in elseif_clauses {
                    visit_statements(clause, visitor);
                }
                visit_statements(else_body.as_deref().unwrap_or_default(), visitor);
            }
            StmtKind::IfDef { then_body, else_body, .. } => {
                visit_statements(then_body, visitor);
                visit_statements(else_body.as_deref().unwrap_or_default(), visitor);
            }
            StmtKind::While { body, .. }
            | StmtKind::DoWhile { body, .. }
            | StmtKind::For { body, .. }
            | StmtKind::Foreach { body, .. }
            | StmtKind::IncludeOnceGuard { body, .. }
            | StmtKind::NamespaceBlock { body, .. }
            | StmtKind::Synthetic(body) => visit_statements(body, visitor),
            StmtKind::Switch { cases, default, .. } => {
                for (_, case) in cases {
                    visit_statements(case, visitor);
                }
                visit_statements(default.as_deref().unwrap_or_default(), visitor);
            }
            StmtKind::Try { try_body, catches, finally_body } => {
                visit_statements(try_body, visitor);
                for catch in catches {
                    visit_statements(&catch.body, visitor);
                }
                visit_statements(finally_body.as_deref().unwrap_or_default(), visitor);
            }
            _ => {}
        }
    }
}
