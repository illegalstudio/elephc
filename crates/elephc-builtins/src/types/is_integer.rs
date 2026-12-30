//! Purpose:
//! Registers PHP's `is_integer` alias with the shared integer-predicate semantics.
//!
//! Called from:
//! - The builtin registry through `crate::types`.
//!
//! Key details:
//! - The alias uses the same typed EIR target as `is_int`.

builtin! {
    contract: "is_integer",
    semantics: crate::semantics::type_predicate_semantics(
        elephc_ir::PhpTypePredicate::Int,
    ),
}
