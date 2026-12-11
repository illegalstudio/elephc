//! Purpose:
//! Small expression/statement vocabulary shared by the synthetic sodium prelude builders.
//!
//! Called from:
//! - `crate::sodium_prelude::{validators, functions}`.
//!
//! Key details:
//! - Every helper returns ordinary parser AST nodes; nothing in this module parses PHP text.
//! - The names stay short because the prelude is a direct transcription of php-src's
//!   sodium adapters, and long constructors would bury the control flow being reviewed.

use crate::parser::ast::{BinOp, CastType, Expr, Stmt, TypeExpr};
use crate::synthetic_class::*;

/// A variable read.
pub(crate) fn v(name: &str) -> Expr {
    e_var(name)
}

/// A string literal.
pub(crate) fn s(value: &str) -> Expr {
    e_str(value)
}

/// An integer literal.
pub(crate) fn i(value: i64) -> Expr {
    e_int(value)
}

/// A boolean literal.
pub(crate) fn b(value: bool) -> Expr {
    e_bool(value)
}

/// A global function call.
pub(crate) fn call(name: &str, args: Vec<Expr>) -> Expr {
    e_call(name, args)
}

/// `(string) $value`.
pub(crate) fn as_str(value: Expr) -> Expr {
    e_cast(CastType::String, value)
}

/// `(int) $value`.
pub(crate) fn as_int(value: Expr) -> Expr {
    e_cast(CastType::Int, value)
}

/// `$left op $right`.
pub(crate) fn bin(left: Expr, op: BinOp, right: Expr) -> Expr {
    e_binop(left, op, right)
}

/// Logical AND.
pub(crate) fn and(left: Expr, right: Expr) -> Expr {
    e_binop(left, BinOp::And, right)
}

/// Logical OR.
pub(crate) fn or(left: Expr, right: Expr) -> Expr {
    e_binop(left, BinOp::Or, right)
}

/// Logical negation.
pub(crate) fn not(value: Expr) -> Expr {
    e_not(value)
}

/// String concatenation.
pub(crate) fn concat(left: Expr, right: Expr) -> Expr {
    e_concat(left, right)
}

/// Concatenates every expression in order.
pub(crate) fn concat_all(parts: Vec<Expr>) -> Expr {
    e_concat_all(parts)
}

/// A PHP indexed array literal.
pub(crate) fn array(items: Vec<Expr>) -> Expr {
    e_array(items)
}

/// The packed mixed-element array ABI used by sodium's fixed-size results.
pub(super) fn packed_mixed_array_type() -> TypeExpr {
    TypeExpr::Array(Box::new(t_mixed()))
}

/// A PHP associative array literal.
pub(crate) fn assoc(entries: Vec<(Expr, Expr)>) -> Expr {
    e_array_assoc(entries)
}

/// `$array[$index]`.
pub(crate) fn index(array: Expr, index: Expr) -> Expr {
    e_index(array, index)
}

/// `$name = value;`
pub(crate) fn assign(name: &str, value: Expr) -> Stmt {
    s_assign(name, value)
}

/// `return value;`
pub(crate) fn ret(value: Expr) -> Stmt {
    s_return(value)
}

/// `expression;`
pub(crate) fn expr(value: Expr) -> Stmt {
    s_expr(value)
}

/// `if (...) { ... }`
pub(crate) fn if_then(condition: Expr, then_body: Vec<Stmt>) -> Stmt {
    s_if(condition, then_body, Vec::new(), None)
}

/// `throw new Class(message);`
pub(crate) fn throw_new(class: &str, message: Expr) -> Stmt {
    s_throw(e_new_fq(class, vec![message]))
}
