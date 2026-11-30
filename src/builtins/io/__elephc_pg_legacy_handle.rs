//! Purpose:
//! Declares the private PHP 8.0 PostgreSQL resource conversion primitive.
//!
//! Called from:
//! - The generated PHP 8.0 PostgreSQL adapter.
//!
//! Key details:
//! - The internal EIR target boxes and unboxes legacy resource handles.

builtin! {
    contract: "__elephc_pg_legacy_handle",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::ElephcPgLegacyHandle,
    ),
}
