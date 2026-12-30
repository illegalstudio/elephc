//! Purpose:
//! Decides which positions can tell a missing array element's `null` from the zero its unboxed
//! element type would read, so `var_dump(@$floats[7])` prints `NULL` while `$floats[$i] * 2`
//! keeps the raw machine read.
//!
//! Called from:
//! - `crate::types::checker::mixed_storage_scan`, for locals that hold an element read.
//! - `crate::ir_lower::expr::array_merge_values`, for the element reads themselves.
//!
//! Key details:
//! - An `array<float>` or `array<bool>` element has no spare bit pattern a later consumer checks,
//!   so a read has to be boxed to carry the miss. `int` and `string` reads already carry one.
//! - Ordering, truth tests and numeric casts treat `null` as zero or `false`, so they never need
//!   the box.
//! - An `@` on the read says a miss is expected. Only then does a position box that would slow
//!   every ordinary read down or change its type: an element store, arithmetic beside an integer,
//!   and the undeclared return of an `int` or `string` element.
//! - The checker and lowering share these answers. A position that only one of them boxed would
//!   leave a local typed `float` over a boxed slot.

use crate::parser::ast::{BinOp, CastType, Expr, ExprKind};
use crate::types::{FunctionSig, PhpType};

/// Strips `@` and named-argument wrappers, which change no value.
pub(crate) fn peel_read(expr: &Expr) -> &Expr {
    let mut current = expr;
    while let ExprKind::ErrorSuppress(inner) | ExprKind::NamedArg { value: inner, .. } =
        &current.kind
    {
        current = inner;
    }
    current
}

/// Returns whether `expr` is an element read under `@` (`@$a[$k]`), which expects a miss.
pub(crate) fn is_suppressed_element_read(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::NamedArg { value, .. } => is_suppressed_element_read(value),
        ExprKind::ErrorSuppress(inner) => matches!(peel_read(inner).kind, ExprKind::ArrayAccess { .. }),
        _ => false,
    }
}

/// Returns whether a container keeps an element of this type in a slot with no room for `null`.
pub(crate) fn element_is_unboxed_scalar(element: &PhpType) -> bool {
    element_loses_missing_null(element)
        || matches!(element.codegen_repr(), PhpType::Int | PhpType::Str)
}

/// Returns whether `op` gives an int for `null` beside an int, and a float for a missing float.
///
/// Division is typed `float` whatever its operands are, and `%` and the bitwise operators `int`.
pub(crate) fn arithmetic_keeps_int(op: &BinOp) -> bool {
    matches!(op, BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Pow)
}

/// Returns whether an unboxed read of an element of this type loses a missing key.
pub(crate) fn element_loses_missing_null(element: &PhpType) -> bool {
    match element {
        // The checker keeps `true` and `false` elements apart as a union.
        PhpType::Union(members) => {
            members.iter().all(|member| matches!(member, PhpType::Bool | PhpType::False))
        }
        _ => matches!(element.codegen_repr(), PhpType::Float | PhpType::Bool | PhpType::False),
    }
}

/// Returns whether a parameter of this type receives `null` as something other than zero.
pub(crate) fn parameter_observes_null(param: &PhpType) -> bool {
    match param {
        PhpType::Mixed | PhpType::Str => true,
        PhpType::Union(members) => members.contains(&PhpType::Void) || members.contains(&PhpType::Str),
        _ => false,
    }
}

/// Returns whether `name` is a builtin with `mixed` parameters that ranks numbers in practice.
/// Boxing its element arguments would box its result and every value computed from it.
pub(crate) fn compares_numbers_only(name: &str) -> bool {
    let name = name.trim_start_matches('\\');
    name.eq_ignore_ascii_case("min") || name.eq_ignore_ascii_case("max")
}

/// Returns whether argument `index` of a call to the function `name` observes `null`.
///
/// An argument with no matching parameter lands in an untyped variadic tail.
pub(crate) fn argument_observes_null(name: &str, sig: Option<&FunctionSig>, index: usize) -> bool {
    !compares_numbers_only(name)
        && sig
            .and_then(|sig| sig.params.get(index))
            .is_none_or(|(_, ty)| parameter_observes_null(ty))
}

/// Returns whether comparing against `other` can answer differently for `null` and for zero.
///
/// `null` compares loosely like zero with every number and boolean, so only a string literal
/// separates the two there. Strictly, a nonzero literal differs from both.
pub(crate) fn comparison_observes_null(op: &BinOp, other: &Expr) -> bool {
    match op {
        BinOp::StrictEq | BinOp::StrictNotEq => match &peel_read(other).kind {
            ExprKind::IntLiteral(_) | ExprKind::StringLiteral(_) | ExprKind::BoolLiteral(true) => false,
            ExprKind::FloatLiteral(value) => *value == 0.0,
            _ => true,
        },
        BinOp::Eq | BinOp::NotEq => {
            matches!(peel_read(other).kind, ExprKind::StringLiteral(_) | ExprKind::Null)
        }
        _ => false,
    }
}

/// Returns whether a cast to `target` turns `null` into something other than its zero.
pub(crate) fn cast_observes_null(target: &CastType) -> bool {
    matches!(target, CastType::String | CastType::Array | CastType::Object)
}
