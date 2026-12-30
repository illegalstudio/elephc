//! Purpose:
//! Home of the PHP `is_bool` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - Uses the shared typed EIR predicate; dynamic values are inspected by target-aware codegen.

builtin! {
    contract: "is_bool",
    semantics: crate::semantics::type_predicate_semantics(
        elephc_ir::PhpTypePredicate::Bool,
    ),
}
