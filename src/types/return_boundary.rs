//! Purpose:
//! Shares the predicates for runtime-checked returns: declared `int` sources and nullable values.
//!
//! Called from:
//! - EIR return coercion, checker exception edges, and optimizer return-boundary facts.
//!
//! Key details:
//! - Inferred returns and native scalar sources do not acquire a declared boundary check.

use super::PhpType;

/// Identifies the boxed or floating sources verified by the declared-int return operation.
pub(crate) fn declared_int_return_requires_validation(
    declared: bool, expected: &PhpType, source: &PhpType,
) -> bool {
    declared && *expected == PhpType::Int
        && matches!(source.codegen_repr(), PhpType::Mixed | PhpType::Float)
}

/// Returns whether a declared scalar return type is one whose boundary refuses PHP `null` at run
/// time.
///
/// Only `int`, `float`, `string`, `bool` and unions of them: class and array declarations keep
/// their static refusal of a nullable value, and raw-word declarations are not PHP boundaries.
pub(crate) fn declared_return_rejects_null(declared: &PhpType) -> bool {
    match declared {
        PhpType::Int | PhpType::Float | PhpType::Str | PhpType::Bool | PhpType::False => true,
        PhpType::Union(members) => members.iter().all(declared_return_rejects_null),
        _ => false,
    }
}

/// Returns whether a value of this static type can be PHP `null` without being boxed `mixed`.
///
/// Boxed `mixed` values are checked by the boundary that unboxes them.
pub(crate) fn may_hold_null(source: &PhpType) -> bool {
    match source {
        PhpType::Void | PhpType::TaggedScalar => true,
        PhpType::Union(members) => members.iter().any(may_hold_null),
        _ => false,
    }
}
