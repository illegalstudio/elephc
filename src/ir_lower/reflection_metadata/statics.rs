//! Purpose:
//! Reads another function's `static` variables for `getStaticVariables()`.
//!
//! Called from:
//! - `crate::ir_lower::reflection_metadata` when it records and evaluates static variables.
//! - `crate::ir_lower::stmt::declarations::lower_static_var()` for a borrowed declaration.
//! - `crate::codegen::lower_inst::static_locals` to address the owner's storage.
//!
//! Key details:
//! - An evaluator declares a static under a name that spells its owner, so it uses the owner's
//!   symbol, marker and storage type. The engine likewise evaluates a constant initializer into
//!   the function's own table, and the function then keeps that value.
//! - A constant initializer runs at most once whoever asks first. Any other initializer runs only
//!   when the function reaches it; until then the variable reads as null.

use std::cell::RefCell;

use crate::ir::{Function, LocalKind, Module};
use crate::names::php_symbol_key;
use crate::parser::ast::{Expr, ExprKind, Stmt, StmtKind};
use crate::types::PhpType;

/// Separates the parts of a borrowed static's local name; PHP variable names cannot hold it.
const SEPARATOR: char = '\0';

thread_local! {
    /// Storage type of the borrowed static being lowered, and whether its initializer is constant.
    static BORROWED: RefCell<Option<(PhpType, bool)>> = const { RefCell::new(None) };
}

/// A static variable another function owns.
pub(super) struct StaticOwner {
    function: String,
    variable: String,
    storage: PhpType,
}

/// Finds the storage of `$variable` in the compiled function named `function`.
pub(super) fn owner(module: &Module, function: &str, variable: &str) -> Option<StaticOwner> {
    let key = php_symbol_key(function.trim_start_matches('\\'));
    let compiled = module.functions.iter().chain(&module.class_methods).chain(&module.closures);
    let mut matching = compiled.filter(|candidate| php_symbol_key(candidate.name.trim_start_matches('\\')) == key);
    matching.find_map(|function| storage(function, variable))
}

/// Returns a function's own static slot.
fn storage(function: &Function, variable: &str) -> Option<StaticOwner> {
    let slot = function
        .locals
        .iter()
        .find(|slot| slot.kind == LocalKind::StaticLocal && slot.name.as_deref() == Some(variable))?;
    Some(StaticOwner {
        function: function.name.clone(),
        variable: variable.to_string(),
        storage: slot.php_type.clone(),
    })
}

/// Builds the evaluator body `static $borrowed = init; return $borrowed;`.
pub(super) fn body(owner: &StaticOwner, init: Expr) -> Vec<Stmt> {
    let name = format!("{SEPARATOR}{}{SEPARATOR}{}", owner.function, owner.variable);
    let span = init.span;
    vec![
        Stmt::new(StmtKind::StaticVar { name: name.clone(), init }, span),
        Stmt::new(StmtKind::Return(Some(Expr::new(ExprKind::Variable(name), span))), span),
    ]
}

/// Runs `lower` with the borrowed static `owner` in effect.
pub(super) fn with_borrowed(owner: &StaticOwner, constant: bool, lower: impl FnOnce()) {
    BORROWED.with(|borrowed| *borrowed.borrow_mut() = Some((owner.storage.clone(), constant)));
    lower();
    BORROWED.with(|borrowed| *borrowed.borrow_mut() = None);
}

/// Returns the storage type of the borrowed static `name` and whether its initializer is constant.
pub(in crate::ir_lower) fn borrowed(name: &str) -> Option<(PhpType, bool)> {
    name.starts_with(SEPARATOR).then(|| BORROWED.with(|borrowed| borrowed.borrow().clone())).flatten()
}

/// Splits a static local's name into the function that owns its storage and the variable.
pub(crate) fn storage_owner<'a>(function: &'a str, name: &'a str) -> (&'a str, &'a str) {
    name.strip_prefix(SEPARATOR).and_then(|rest| rest.split_once(SEPARATOR)).unwrap_or((function, name))
}

/// Returns whether PHP can evaluate an initializer without running the function.
pub(super) fn is_constant(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::ArrayLiteral(items) => items.iter().all(is_constant),
        ExprKind::ArrayLiteralAssoc(items) => items.iter().all(|(key, value)| is_constant(key) && is_constant(value)),
        ExprKind::BinaryOp { left, right, .. } => is_constant(left) && is_constant(right),
        ExprKind::Negate(inner) | ExprKind::Not(inner) | ExprKind::BitNot(inner) => is_constant(inner),
        ExprKind::Ternary { condition, then_expr, else_expr } => {
            is_constant(condition) && is_constant(then_expr) && is_constant(else_expr)
        }
        // PHP creates an object only when the function runs its declaration.
        ExprKind::NewObject { .. }
        | ExprKind::Variable(_)
        | ExprKind::FunctionCall { .. }
        | ExprKind::MethodCall { .. }
        | ExprKind::StaticMethodCall { .. }
        | ExprKind::ClosureCall { .. }
        | ExprKind::ExprCall { .. }
        | ExprKind::PropertyAccess { .. }
        | ExprKind::StaticPropertyAccess { .. } => false,
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies a borrowed name addresses its owner and an ordinary one its own function.
    #[test]
    fn storage_owner_splits_borrowed_names_only() {
        assert_eq!(storage_owner("reader", "\0K::m\0count"), ("K::m", "count"));
        assert_eq!(storage_owner("reader", "count"), ("reader", "count"));
    }
}
