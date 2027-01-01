//! Purpose:
//! Decides which `static` arrays store an element whose type can change between calls.
//!
//! Called from:
//! - `types::checker::mixed_storage_scan` and `ir_lower::numeric_storage::lower_body`, which must
//!   give the static the same element type.
//!
//! Key details:
//! - A `static $n` counter is boxed once a store can change its type, so `$seen[] = $n` stores a
//!   boxed element. The persistent array then needs `mixed` elements from its first call on.
//! - The answer follows names only: an element written from a local that a stored static or an
//!   aliased local flows into counts, unless an operator or a cast fixes its type.
//! - Arrays whose elements come from elsewhere keep their exact element type.

use std::collections::HashSet;

use crate::parser::ast::{BinOp, Expr, ExprKind};
use crate::types::checker::loop_storage::visit_child_expressions;

use super::static_local_references::{LocalStorageUses, StoredValue};

/// Returns the static arrays that need `mixed` elements.
pub(crate) fn mixed_static_arrays(uses: &LocalStorageUses<'_>) -> HashSet<String> {
    let arrays: HashSet<&str> = uses
        .static_initializers
        .iter()
        .filter(|(_, init)| is_array_literal(init))
        .map(|(name, _)| *name)
        .collect();
    if arrays.is_empty() || uses.element_stores.is_empty() {
        return HashSet::new();
    }
    let stored: HashSet<&str> = uses.stores.iter().map(|(name, _)| *name).collect();
    let mut changing: HashSet<&str> = uses
        .static_initializers
        .iter()
        .map(|(name, _)| *name)
        .filter(|name| stored.contains(name) && !arrays.contains(name))
        .chain(uses.aliases.iter().flat_map(|(target, source)| [*target, *source]))
        .collect();
    loop {
        let before = changing.len();
        for (name, value) in &uses.stores {
            if matches!(value, StoredValue::Expr(value) if reads_any(value, &changing)) {
                changing.insert(name);
            }
        }
        if changing.len() == before {
            break;
        }
    }
    uses.element_stores
        .iter()
        .filter(|(name, value)| arrays.contains(name) && reads_any(value, &changing))
        .map(|(name, _)| name.to_string())
        .collect()
}

/// Returns whether `expr` is an array literal.
fn is_array_literal(expr: &Expr) -> bool {
    matches!(
        expr.kind,
        ExprKind::ArrayLiteral(_) | ExprKind::ArrayLiteralAssoc(_) | ExprKind::ArrayLiteralMixed(_)
    )
}

/// Returns whether the type of `expr` can depend on the type of one of `names`.
fn reads_any(expr: &Expr, names: &HashSet<&str>) -> bool {
    match &expr.kind {
        ExprKind::Variable(name)
        | ExprKind::PreIncrement(name)
        | ExprKind::PostIncrement(name)
        | ExprKind::PreDecrement(name)
        | ExprKind::PostDecrement(name) => return names.contains(name.as_str()),
        ExprKind::Cast { .. } | ExprKind::Not(_) | ExprKind::InstanceOf { .. } => return false,
        ExprKind::BinaryOp { op, .. } if has_fixed_type(op) => return false,
        ExprKind::Closure { .. } => return false,
        _ => {}
    }
    let mut found = false;
    visit_child_expressions(expr, &mut |child| found = found || reads_any(child, names));
    found
}

/// Returns whether `op` has one result type for every operand type.
fn has_fixed_type(op: &BinOp) -> bool {
    matches!(
        op,
        BinOp::Concat
            | BinOp::Eq
            | BinOp::NotEq
            | BinOp::StrictEq
            | BinOp::StrictNotEq
            | BinOp::Lt
            | BinOp::Gt
            | BinOp::LtEq
            | BinOp::GtEq
            | BinOp::Spaceship
            | BinOp::And
            | BinOp::Or
            | BinOp::Xor
            | BinOp::Mod
            | BinOp::ShiftLeft
            | BinOp::ShiftRight
    )
}
