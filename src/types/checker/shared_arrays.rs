//! Purpose:
//! Finds the integer-array locals whose storage more than one binding reads while the same body
//! writes their elements: `static` locals and `=&` aliases. They hold `mixed` elements from the
//! point where the storage becomes shared.
//!
//! Called from:
//! - Body setup in `type_compat/declarations.rs` and the top-level check (`find`).
//! - `static` declaration checking (`Checker::static_array_storage_type`) and reference
//!   assignment checking (`Checker::widen_aliased_array`).
//!
//! Key details:
//! - An ordinary local widens at the write that needs it. Here the other bindings would keep
//!   reading raw `int` slots: a static's initializer and its reads on the next call, or the
//!   other name of an alias.
//! - Every element write counts, whatever it stores: a key alone can turn the storage into a
//!   hash. An array that is only read, such as a static lookup table, keeps its raw slots.
//! - An alias set is widened only where its type cannot change behind it: in straight-line
//!   code, for body-private locals assigned as a whole at most once. Any other alias keeps
//!   `int` slots, and lowering refuses a value they cannot hold.

use std::collections::HashSet;

use crate::parser::ast::{Expr, ExprKind, Stmt, StmtKind};
use crate::span::Span;
use crate::types::{PhpType, TypeEnv};

use super::integer_locals::visit_nested_stmts;
use super::loop_storage::{collect_value_assignment_stmt, LoopWrites};
use super::Checker;

impl Checker {
    /// Returns the storage type of a static initialized with `ty`, publishing the widened one
    /// for lowering, which boxes the initializer.
    pub(super) fn static_array_storage_type(&mut self, name: &str, init: &Expr, ty: PhpType) -> PhpType {
        if ty != PhpType::Array(Box::new(PhpType::Int)) || !self.widened_shared_arrays.contains(name) {
            return ty;
        }
        let widened = PhpType::Array(Box::new(PhpType::Mixed));
        self.publish_element_value_view(init.span, None, Some(widened.clone()));
        widened
    }

    /// Widens `source` before `$target = &$source` shares its storage, when the body writes the
    /// elements through either name. The site is published for lowering, which converts there.
    pub(super) fn widen_aliased_array(&mut self, target: &str, source: &str, span: Span, env: &mut TypeEnv) {
        if env.get(source) != Some(&PhpType::Array(Box::new(PhpType::Int)))
            || !self.widened_shared_arrays.contains(source)
            || self.local_conditional_depth != 0
            || !self.local_layout_is_body_private(source)
            || !self.local_layout_is_body_private(target)
        {
            return;
        }
        let widened = PhpType::Array(Box::new(PhpType::Mixed));
        self.publish_element_value_view(span, Some(source), Some(widened.clone()));
        env.insert(source.to_string(), widened);
    }
}

/// Returns the statics initialized with an array literal and the `=&` aliased locals of `body`
/// whose elements it writes.
pub(super) fn find(body: &[Stmt]) -> HashSet<String> {
    let mut statics = HashSet::new();
    // Each alias set with the number of `=&` statements that join it.
    let mut groups: Vec<(HashSet<&str>, usize)> = Vec::new();
    visit_nested_stmts(body, &mut |stmt| match &stmt.kind {
        StmtKind::StaticVar { name, init }
            if matches!(&init.kind, ExprKind::ArrayLiteral(items) if !items.is_empty()) =>
        {
            statics.insert(name.as_str());
        }
        StmtKind::RefAssign { target, source } => if let ExprKind::Variable(source) = &source.kind {
            let mut group = HashSet::from([target.as_str(), source.as_str()]);
            let mut bindings = 1;
            groups.retain(|(other, other_bindings)| {
                let separate = other.is_disjoint(&group);
                if !separate {
                    group.extend(other);
                    bindings += other_bindings;
                }
                separate
            });
            groups.push((group, bindings));
        }
        _ => {}
    });
    if statics.is_empty() && groups.is_empty() {
        return HashSet::new();
    }
    let mut writes = LoopWrites::default();
    for stmt in body {
        collect_value_assignment_stmt(stmt, &mut writes);
    }
    let mut widened: HashSet<&str> = writes.containers.iter().copied()
        .filter(|name| statics.contains(name)).collect();
    if !writes.unbind_all && !writes.runtime_include {
        for (group, bindings) in groups {
            // The collector lists the target of each `=&` as an assigned value too.
            let stores = writes.values.iter().filter(|(name, _)| group.contains(name)).count();
            if stores <= bindings + 1 && writes.containers.iter().any(|name| group.contains(name)) {
                widened.extend(group);
            }
        }
    }
    widened.into_iter().map(str::to_string).collect()
}
