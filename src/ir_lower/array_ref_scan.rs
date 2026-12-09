//! Purpose:
//! Finds the locals of one function body whose reference cell must hold a boxed `mixed` payload
//! from its very first promotion, because the variable is stored as a reference array element.
//!
//! Called from:
//! - `crate::ir_lower::function`, once per lowered body (`LoweringContext::array_referenced_locals`).
//!
//! Key details:
//! - `$r = &$v; $p[] = &$r;` shares ONE cell between `$v`, `$r` and the array entry. The entry
//!   reads the cell as a boxed `mixed`, while `$r = &$v` promotes `$v` before the append is seen,
//!   so a cell created raw disagreed with the entry on the payload representation.
//! - A local is marked when it is named by `&$x` as an array element, directly or through any
//!   `$a = &$b` alias chain (the relation is symmetric: both names read the same cell).
//! - The scan is conservative (a nested closure's variable of the same name counts): the only
//!   cost of a false mark is a boxed cell.

use crate::fast_hash::{FastMap as HashMap, FastSet as HashSet};

use crate::parser::ast::visit::{walk_nodes, Node};
use crate::parser::ast::{ExprKind, Stmt, StmtKind};

/// The names of `body`'s locals whose reference cell must be boxed `mixed` from the start.
pub(crate) fn array_referenced_locals(body: &[Stmt]) -> HashSet<String> {
    let mut seeds: HashSet<String> = HashSet::default();
    let mut aliases: HashMap<String, Vec<String>> = HashMap::default();
    walk_nodes(body, &mut |node| match node {
        Node::Stmt(stmt) => {
            if let StmtKind::RefAssign { target, source } = &stmt.kind {
                if let ExprKind::Variable(name) = &source.kind {
                    aliases.entry(target.clone()).or_default().push(name.clone());
                    aliases.entry(name.clone()).or_default().push(target.clone());
                }
            }
        }
        Node::Expr(expr) => {
            let mut seed = |inner: &crate::parser::ast::Expr| {
                if let ExprKind::Variable(name) = &inner.kind {
                    seeds.insert(name.clone());
                }
            };
            match &expr.kind {
                ExprKind::ArrayReference(inner) => seed(inner),
                ExprKind::ArrayLiteral(items) => {
                    for item in items {
                        if let ExprKind::Reference(inner) = &item.kind {
                            seed(inner);
                        }
                    }
                }
                ExprKind::ArrayLiteralAssoc(items) => {
                    for (_, value) in items {
                        if let ExprKind::Reference(inner) = &value.kind {
                            seed(inner);
                        }
                    }
                }
                ExprKind::ArrayLiteralMixed(entries) => {
                    for entry in entries {
                        for item in entry.exprs() {
                            if let ExprKind::Reference(inner) = &item.kind {
                                seed(inner);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    });
    let mut marked: HashSet<String> = HashSet::default();
    let mut pending: Vec<String> = seeds.into_iter().collect();
    while let Some(name) = pending.pop() {
        if !marked.insert(name.clone()) {
            continue;
        }
        if let Some(next) = aliases.get(&name) {
            pending.extend(next.iter().cloned());
        }
    }
    marked
}
