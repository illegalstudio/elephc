//! Purpose:
//! The one syntactic answer to "does this expression name this builtin", for `unserialize`
//! (shared by the checker's hydration fact and the reachability scan that keeps declared classes
//! alive) and for the builtins that report where output started.
//!
//! Called from:
//! - `checker::schema::property_default_selectors` (types untyped properties `mixed` for a
//!   program that can hydrate objects).
//! - `optimize::reachability::usage::expressions` (keeps every declared class and the SPL hooks
//!   for runtime-named hydration).
//!
//! Key details:
//! - `unserialize` names its class inside the payload, so any spelling that can reach it makes
//!   every declared class a possible result: a direct call, a string literal handed to
//!   `array_map` or `call_user_func` (also `'\\unserialize'`, any case), two literals
//!   concatenated into the name, and the first-class callable `unserialize(...)`.
//! - A name built from a variable is not visible here; php resolves it at run time and elephc does
//!   not compile it (`$f()` over a computed string), so there is no program left to hydrate.
//! - Keeping both walkers on this predicate means they cannot drift: the IR-level fact
//!   (`Module::can_hydrate_objects`) is the checker's fact OR a lowered runtime unserializer call.

use crate::parser::ast::{BinOp, CallableTarget, Expr, ExprKind};

/// Returns whether a string, read as a callable name, names the `unserialize` builtin.
pub(crate) fn names_unserialize(text: &str) -> bool {
    let key = crate::names::php_symbol_key(text.trim_start_matches('\\'));
    key == "unserialize" || key.ends_with("\\unserialize")
}

/// Returns whether this expression node itself names the `unserialize` builtin.
///
/// Only the node is judged; callers walk the tree and ask for each node, so a spelling nested
/// in an argument list is found by the walk, not here.
pub(crate) fn expr_names_unserialize(expr: &Expr) -> bool {
    expr_names(expr, names_unserialize)
}

/// Returns whether this expression node names a builtin that reports where output started:
/// `headers_sent()`, or a header or status edit that warns after the headers were sent.
///
/// A callable's wrapper is emitted by codegen, after the lowered body has been scanned for such
/// calls, so the source spelling is what tells output to publish its position.
pub(crate) fn expr_names_output_observer(expr: &Expr) -> bool {
    expr_names(expr, |text| {
        let key = crate::names::php_symbol_key(text.trim_start_matches('\\'));
        let name = key.rsplit('\\').next().unwrap_or(&key);
        matches!(name, "header" | "header_remove" | "headers_sent" | "http_response_code")
    })
}

/// Returns whether this expression node spells a callable name that `names` accepts.
fn expr_names(expr: &Expr, names: impl Fn(&str) -> bool) -> bool {
    match &expr.kind {
        ExprKind::FunctionCall { name, .. } => names(name.as_str()),
        ExprKind::StringLiteral(text) => names(text),
        ExprKind::FirstClassCallable(CallableTarget::Function(name)) => names(name.as_str()),
        // `'un' . 'serialize'` is a callable string php resolves at run time.
        ExprKind::BinaryOp { left, right, op: BinOp::Concat } => {
            matches!(
                (&left.kind, &right.kind),
                (ExprKind::StringLiteral(head), ExprKind::StringLiteral(tail))
                    if names(&format!("{head}{tail}"))
            )
        }
        _ => false,
    }
}
