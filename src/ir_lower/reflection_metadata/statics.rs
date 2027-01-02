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
//! - A static used as a reference lives in a cell whose slot has its own name
//!   (`static_local_references`); the evaluator binds the borrowed name to that cell.
//! - A constant initializer runs at most once whoever asks first. Any other initializer runs only
//!   when the function reaches it; until then the variable reads as null.

use std::cell::RefCell;

use crate::ir::{Function, LocalKind, Module};
use crate::names::php_symbol_key;
use crate::parser::ast::{ArrayEntry, CastType, Expr, ExprKind, StaticReceiver, Stmt, StmtKind};
use crate::types::PhpType;

use super::evaluation::MAX_DEPTH;

/// Separates the parts of a borrowed static's local name; PHP variable names cannot hold it.
const SEPARATOR: char = '\0';

thread_local! {
    /// The borrowed static being lowered.
    static BORROWED: RefCell<Option<Borrowed>> = const { RefCell::new(None) };
}

/// How an evaluator reaches a static variable another function owns.
#[derive(Clone)]
pub(in crate::ir_lower) struct Borrowed {
    pub storage: PhpType,
    /// Whether the evaluator may run the initializer.
    pub constant: bool,
    /// Whether the static lives in a managed reference cell.
    pub is_ref_cell: bool,
}

/// A static variable another function owns.
pub(super) struct StaticOwner {
    function: String,
    variable: String,
    storage: PhpType,
    is_ref_cell: bool,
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
    let slot = function.locals.iter().find(|slot| match (slot.kind, slot.name.as_deref()) {
        (LocalKind::StaticLocal, Some(name)) => name == variable,
        (LocalKind::StaticLocalCell, Some(name)) => {
            name == crate::ir_lower::static_local_references::cell_slot_name(variable)
        }
        _ => false,
    })?;
    Some(StaticOwner {
        function: function.name.clone(),
        variable: variable.to_string(),
        storage: slot.php_type.clone(),
        is_ref_cell: slot.kind == LocalKind::StaticLocalCell,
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
    let reach = Borrowed { storage: owner.storage.clone(), constant, is_ref_cell: owner.is_ref_cell };
    BORROWED.with(|borrowed| *borrowed.borrow_mut() = Some(reach));
    lower();
    BORROWED.with(|borrowed| *borrowed.borrow_mut() = None);
}

/// Returns how to reach the static `name` when it is borrowed from another function.
pub(in crate::ir_lower) fn borrowed(name: &str) -> Option<Borrowed> {
    name.starts_with(SEPARATOR).then(|| BORROWED.with(|borrowed| borrowed.borrow().clone())).flatten()
}

/// Splits a static local's name into the function that owns its storage and the variable.
pub(crate) fn storage_owner<'a>(function: &'a str, name: &'a str) -> (&'a str, &'a str) {
    name.strip_prefix(SEPARATOR).and_then(|rest| rest.split_once(SEPARATOR)).unwrap_or((function, name))
}

/// Returns whether PHP evaluates an initializer while it compiles the function (`zend_eval_const_expr()`).
///
/// A form PHP leaves to the function, or one this list does not know, is not constant.
pub(super) fn is_constant(expr: &Expr, scope: Option<&str>, module: &Module) -> bool {
    constant_at(expr, scope, module, 0)
}

/// Decides for an expression reached through `depth` class constants.
fn constant_at(expr: &Expr, scope: Option<&str>, module: &Module, depth: usize) -> bool {
    let all = |parts: &[&Expr]| parts.iter().all(|part| constant_at(part, scope, module, depth));
    match &expr.kind {
        ExprKind::IntLiteral(_) | ExprKind::FloatLiteral(_) | ExprKind::StringLiteral(_)
        | ExprKind::BoolLiteral(_) | ExprKind::Null => true,
        ExprKind::Negate(inner) | ExprKind::Not(inner) | ExprKind::BitNot(inner) | ExprKind::Spread(inner) => all(&[inner]),
        ExprKind::Cast { target, expr } => *target != CastType::Object && all(&[expr]),
        ExprKind::BinaryOp { left, right, .. } => all(&[left, right]),
        ExprKind::ArrayAccess { array, index } => all(&[array, index]),
        ExprKind::NullCoalesce { value, default } | ExprKind::ShortTernary { value, default } => all(&[value, default]),
        ExprKind::Ternary { condition, then_expr, else_expr } => all(&[condition, then_expr, else_expr]),
        ExprKind::ArrayLiteral(items) => items.iter().all(|item| all(&[item])),
        ExprKind::ArrayLiteralAssoc(items) => items.iter().all(|(key, value)| all(&[key, value])),
        ExprKind::ArrayLiteralMixed(entries) => entries.iter().all(|entry| match entry {
            ArrayEntry::Keyed(key, value) => all(&[key, value]),
            ArrayEntry::Spread(value) | ArrayEntry::Value(value) => all(&[value]),
            ArrayEntry::Reference(_) | ArrayEntry::KeyReference(..) => false,
        }),
        // The value of a constant the program declares is not known yet.
        ExprKind::ConstRef(name) => {
            let name = name.as_str().trim_start_matches('\\');
            elephc_builtin_contract::lookup_constant(name).is_some()
                && elephc_builtin_contract::global_constant_deprecation(name).is_none()
        }
        ExprKind::ClassConstant { receiver } => !matches!(receiver, StaticReceiver::Static),
        // A constant written further down is not known yet either.
        ExprKind::ScopedConstantAccess { receiver: receiver @ (StaticReceiver::Self_ | StaticReceiver::Named(_)), name } => {
            depth < MAX_DEPTH
                && super::evaluation::constant(receiver, name, scope, module).is_some_and(|(owner, value)| {
                    let (at, read) = (value.span, expr.span);
                    let written = at.line < crate::span::SYNTHETIC_LINE_BASE;
                    let later = written && at.source_id() == read.source_id() && (at.line, at.col) > (read.line, read.col);
                    !later && constant_at(&value, Some(&owner), module, depth + 1)
                })
        }
        _ => false,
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
