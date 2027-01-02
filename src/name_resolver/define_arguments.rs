//! Purpose:
//! Puts the named arguments of a `define()` call back in positional order.
//!
//! Called from:
//! - `crate::name_resolver::expressions::resolve_expr()`.
//!
//! Key details:
//! - Every later pass reads a constant's name and value by position: the constant scans, the
//!   checker and the lowering that records the call's storage.
//! - Only a literal name is moved, so no evaluation changes order.

use crate::parser::ast::{Expr, ExprKind};

/// Returns `define()`'s two arguments by position, or `None` when they are already positional
/// or the call is not one this pass can reorder.
pub(super) fn positional_define_arguments(function: &str, args: &[Expr]) -> Option<Vec<Expr>> {
    if !function.trim_start_matches('\\').eq_ignore_ascii_case("define") {
        return None;
    }
    let [first, second] = args else { return None };
    let named = |arg: &Expr, parameter: &str| match &arg.kind {
        ExprKind::NamedArg { name, value } if name == parameter => Some((**value).clone()),
        _ => None,
    };
    let pair = if let Some(name) = named(first, "constant_name") {
        named(second, "value").map(|value| (name, value))
    } else if let Some(name) = named(second, "constant_name") {
        named(first, "value").map(|value| (name, value))
    } else {
        named(second, "value").map(|value| (first.clone(), value))
    };
    pair.filter(|(name, _)| matches!(name.kind, ExprKind::StringLiteral(_)))
        .map(|(name, value)| vec![name, value])
}
