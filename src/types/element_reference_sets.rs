//! Purpose:
//! Finds the locals whose PHP reference set reaches an array element (`$a[$k] = &$y`).
//!
//! Called from:
//! - `ir_lower::numeric_storage::lower_body`, before a body is lowered.
//!
//! Key details:
//! - An element holds a boxed `Mixed` cell. Every name of the reference set must share a cell
//!   of that shape before the element joins it, so `=&` boxes the payload as it binds.
//! - The scan follows `=&` between plain variables in both directions and ignores control flow,
//!   which only over-approximates: a name boxed without need costs an indirection.

use std::collections::HashSet;

use crate::parser::ast::{ArrayEntry, Expr, ExprKind, Stmt, StmtKind};

/// Element sources and `=&` pairs seen in one body.
#[derive(Default)]
struct Facts<'a> {
    bound: HashSet<&'a str>,
    /// Arrays that receive a reference element.
    arrays: HashSet<&'a str>,
    /// `$target = $source` pairs.
    copies: Vec<(&'a str, &'a str)>,
    aliases: Vec<(&'a str, &'a str)>,
    /// Targets of a `=&` whose source is not a plain variable.
    rebound: Vec<&'a str>,
}

/// Returns the names of `body` that share a reference set with an array element.
pub(crate) fn element_bound_locals(body: &[Stmt]) -> HashSet<String> {
    let mut facts = Facts::default();
    block(&mut facts, body);
    let Facts { mut bound, aliases, .. } = facts;
    let mut grew = !bound.is_empty();
    while grew {
        grew = false;
        for (target, source) in &aliases {
            if bound.contains(target) != bound.contains(source) {
                bound.insert(target);
                bound.insert(source);
                grew = true;
            }
        }
    }
    bound.into_iter().map(str::to_string).collect()
}

/// Returns the element-bound names that `=&` also rebinds. Which storage such a name holds can
/// differ between paths, so it has to be a cell from the start of the body.
pub(crate) fn rebound_element_locals(body: &[Stmt]) -> Vec<String> {
    let bound = element_bound_locals(body);
    let mut facts = Facts::default();
    block(&mut facts, body);
    let mut names: Vec<String> = facts.aliases.iter()
        .map(|(target, _)| *target)
        .chain(facts.rebound)
        .filter(|name| bound.contains(*name))
        .map(str::to_string)
        .collect();
    names.sort();
    names.dedup();
    names
}

/// Returns the arrays of `body` that receive a reference element, and their plain copies.
/// Lowering holds such an array as a hash, whatever indexed type the checker gave it.
pub(crate) fn element_reference_arrays(body: &[Stmt]) -> HashSet<String> {
    let mut facts = Facts::default();
    block(&mut facts, body);
    let Facts { mut arrays, copies, .. } = facts;
    let mut grew = !arrays.is_empty();
    while grew {
        grew = false;
        for (target, source) in &copies {
            if arrays.contains(source) {
                grew |= arrays.insert(target);
            }
        }
    }
    arrays.into_iter().map(str::to_string).collect()
}

/// Records the source of an element written by reference.
fn element_source<'a>(facts: &mut Facts<'a>, value: &'a Expr) {
    if let ExprKind::Reference(inner) = &value.kind {
        if let ExprKind::Variable(name) = &inner.kind {
            facts.bound.insert(name);
        }
    }
}

/// Walks a statement list.
fn block<'a>(facts: &mut Facts<'a>, body: &'a [Stmt]) {
    for stmt in body {
        statement(facts, stmt);
    }
}

/// Walks one statement and the statement bodies it holds.
fn statement<'a>(facts: &mut Facts<'a>, stmt: &'a Stmt) {
    match &stmt.kind {
        StmtKind::RefAssign { target, source } => {
            match &source.kind {
                ExprKind::Variable(source) => facts.aliases.push((target, source)),
                _ => facts.rebound.push(target),
            }
        }
        StmtKind::ArrayAssign { array, value, .. } => {
            if matches!(value.kind, ExprKind::Reference(_)) {
                facts.arrays.insert(array);
            }
            element_source(facts, value);
        }
        StmtKind::PropertyArrayAssign { value, .. }
        | StmtKind::NestedArrayAssign { value, .. } => element_source(facts, value),
        StmtKind::Assign { name, value } | StmtKind::TypedAssign { name, value, .. } => {
            if let ExprKind::Variable(source) = &value.kind {
                facts.copies.push((name, source));
            }
            if let ExprKind::ArrayLiteralMixed(entries) = &value.kind {
                for entry in entries {
                    if let ArrayEntry::Reference(place) | ArrayEntry::KeyReference(_, place) = entry {
                        if let ExprKind::Variable(name) = &place.kind {
                            facts.bound.insert(name);
                        }
                    }
                }
            }
        }
        StmtKind::If { then_body, elseif_clauses, else_body, .. } => {
            block(facts, then_body);
            for (_, body) in elseif_clauses {
                block(facts, body);
            }
            if let Some(body) = else_body {
                block(facts, body);
            }
        }
        StmtKind::IfDef { then_body, else_body, .. } => {
            block(facts, then_body);
            if let Some(body) = else_body {
                block(facts, body);
            }
        }
        StmtKind::While { body, .. }
        | StmtKind::DoWhile { body, .. }
        | StmtKind::Foreach { body, .. }
        | StmtKind::IncludeOnceGuard { body, .. }
        | StmtKind::NamespaceBlock { body, .. }
        | StmtKind::Synthetic(body) => block(facts, body),
        StmtKind::For { init, update, body, .. } => {
            if let Some(init) = init {
                statement(facts, init);
            }
            if let Some(update) = update {
                statement(facts, update);
            }
            block(facts, body);
        }
        StmtKind::Switch { cases, default, .. } => {
            for (_, body) in cases {
                block(facts, body);
            }
            if let Some(body) = default {
                block(facts, body);
            }
        }
        StmtKind::Try { try_body, catches, finally_body } => {
            block(facts, try_body);
            for catch in catches {
                block(facts, &catch.body);
            }
            if let Some(body) = finally_body {
                block(facts, body);
            }
        }
        _ => {}
    }
}
