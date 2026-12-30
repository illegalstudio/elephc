//! Purpose:
//! Home of the PHP `is_array` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - Uses the shared typed EIR predicate; dynamic values are inspected by target-aware codegen.


builtin! {
    contract: "is_array",
    semantics: crate::semantics::type_predicate_semantics(
        elephc_ir::PhpTypePredicate::Array,
    ),
}
