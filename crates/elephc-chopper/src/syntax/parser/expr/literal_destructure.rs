//! Purpose:
//! Reads an array literal on the left of `=` as a destructuring pattern inside a fragment
//! expression, such as `if ([$a, $b] = f())`.
//!
//! Called from:
//! - `super::pratt` for a fragment's assignment whose target is an array literal.
//!
//! Key details:
//! - Statement-level patterns are parsed by the list statement parser instead.
//! - A literal that cannot be a pattern returns `None` and stays an invalid target.

use crate::syntax::parser::ast::{ArrayEntry, Expr, ExprKind, RuntimeListEntry, RuntimeListTarget};
use super::assignment_targets::is_assignment_expression_target;

/// Converts the elements of an array literal into pattern entries.
pub(super) fn pattern(literal: &Expr) -> Option<Vec<RuntimeListEntry>> {
    let entries = match &literal.kind {
        ExprKind::ArrayLiteral(values) => values
            .iter()
            .map(|value| entry(None, value))
            .collect::<Option<Vec<_>>>()?,
        ExprKind::ArrayLiteralMixed(values) => values
            .iter()
            .map(|item| match item {
                ArrayEntry::Value(value) => entry(None, value),
                ArrayEntry::Keyed(key, value) => entry(Some(key.clone()), value),
                ArrayEntry::Reference(target) => Some(reference(None, target)),
                ArrayEntry::KeyReference(key, target) => Some(reference(Some(key.clone()), target)),
                ArrayEntry::Spread(_) => None,
            })
            .collect::<Option<Vec<_>>>()?,
        ExprKind::ArrayLiteralAssoc(values) => values
            .iter()
            .map(|(key, value)| entry(Some(key.clone()), value))
            .collect::<Option<Vec<_>>>()?,
        _ => return None,
    };
    (!entries.is_empty()).then_some(entries)
}

/// Converts one by-value element, which is a place or a nested pattern.
fn entry(key: Option<Expr>, value: &Expr) -> Option<RuntimeListEntry> {
    let target = if is_assignment_expression_target(value) {
        RuntimeListTarget::Value(value.clone())
    } else {
        RuntimeListTarget::Nested(pattern(value)?)
    };
    Some(RuntimeListEntry { key, target: Some(target) })
}

/// Converts one `&$place` element.
fn reference(key: Option<Expr>, target: &Expr) -> RuntimeListEntry {
    RuntimeListEntry { key, target: Some(RuntimeListTarget::Reference(target.clone())) }
}
