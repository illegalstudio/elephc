//! Purpose:
//! Home of the PHP `is_scalar` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - Uses the shared typed EIR predicate across scalar and boxed dynamic values.


builtin! {
    contract: "is_scalar",
    semantics: crate::semantics::type_predicate_semantics(
        elephc_ir::PhpTypePredicate::Scalar,
    ),
}
