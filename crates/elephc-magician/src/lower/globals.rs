//! Purpose:
//! Lowers `$GLOBALS[...]` elements to operations on the global variable they name.
//!
//! Called from:
//! - `crate::lower::lower_statements()` for writes and `unset`.
//! - `crate::lower::expressions::lower_expression()` for reads.
//!
//! Key details:
//! - The key of a write is evaluated once, before the rest of the statement, and bound to a
//!   variable the statement then uses: the element's own for a literal key, an alias otherwise.
//! - Every access goes through `EvalExpr::GlobalsEntry`, literal keys included, so the interpreter
//!   has one place that refuses an access when the program's globals are out of reach.
//! - Shapes PHP rejects, or that have no variable equivalent here, leave the fragment unlowered,
//!   which is a parse error, never a write to a detached array.

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};

use elephc_builtin_contract::string_literal::{literal_bytes, variable_name};
use elephc_chopper::syntax::parser::ast::{Expr, ExprKind};

use super::{lower_expression, Scope};
use crate::eval_ir::{globals_alias_variable, globals_entry_variable, EvalExpr, EvalStmt};

/// Returns whether `name` is PHP's `$GLOBALS`.
pub(super) fn is_globals(name: &str) -> bool {
    name == "GLOBALS"
}

/// Lowers a read of `$GLOBALS[index]`.
pub(super) fn lower_read(scope: &Scope<'_>, index: Expr) -> Option<EvalExpr> {
    Some(EvalExpr::GlobalsEntry { key: Box::new(lower_expression(scope, index)?), alias: None })
}

/// Returns the variable an assignment expression to `$GLOBALS[index]` stores to.
///
/// An expression has no statement to bind a computed key in, so only a literal key lowers.
pub(super) fn assigned_variable(index: &Expr) -> Option<String> {
    let ExprKind::StringLiteral(name) = &index.kind else { return None };
    Some(globals_entry_variable(&variable_name(&literal_bytes(name))))
}

/// Binds a variable to the global `$GLOBALS[index]` names and returns that variable.
pub(super) fn bind_write_variable(
    scope: &Scope<'_>,
    index: Expr,
    statements: &mut Vec<EvalStmt>,
) -> Option<String> {
    let alias = assigned_variable(&index).unwrap_or_else(next_alias);
    statements.push(EvalStmt::Expr(EvalExpr::GlobalsEntry {
        key: Box::new(lower_expression(scope, index)?),
        alias: Some(alias.clone()),
    }));
    Some(alias)
}

/// Replaces the `$GLOBALS[...]` element at the root of a write target by its variable.
///
/// `$GLOBALS['a'][0]` and `$GLOBALS['o']->p` are returned as `$alias[0]` and `$alias->p`.
/// Any other target is returned unchanged.
pub(super) fn bind_write_target(
    scope: &Scope<'_>,
    target: Expr,
    statements: &mut Vec<EvalStmt>,
) -> Option<Expr> {
    let span = target.span;
    let kind = match target.kind {
        // PHP rejects `$GLOBALS[] = ...` and `$GLOBALS = ...` when it compiles the fragment.
        ExprKind::Variable(name) if is_globals(&name) => return None,
        ExprKind::ArrayAccess { array, index } => {
            if matches!(&array.kind, ExprKind::Variable(name) if is_globals(name)) {
                ExprKind::Variable(bind_write_variable(scope, *index, statements)?)
            } else {
                ExprKind::ArrayAccess {
                    array: Box::new(bind_write_target(scope, *array, statements)?),
                    index,
                }
            }
        }
        ExprKind::PropertyAccess { object, property } => ExprKind::PropertyAccess {
            object: Box::new(bind_write_target(scope, *object, statements)?),
            property,
        },
        ExprKind::DynamicPropertyAccess { object, property } => ExprKind::DynamicPropertyAccess {
            object: Box::new(bind_write_target(scope, *object, statements)?),
            property,
        },
        kind => kind,
    };
    Some(Expr::new(kind, span))
}

/// Picks an alias no other `$GLOBALS` write that shares the scope uses.
///
/// The script cache may have lowered code sharing the scope in another process, so a counter
/// could repeat. When the written value runs the same lowered code again, the interpreter keeps
/// the pending target apart (`ElephcEvalScope::take_globals_write_targets`).
fn next_alias() -> String {
    globals_alias_variable(RandomState::new().build_hasher().finish())
}
