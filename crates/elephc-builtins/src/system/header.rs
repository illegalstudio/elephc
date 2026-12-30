//! Purpose:
//! Home of the PHP `header` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::registry`.
//!
//! Key details:
//! - Pure-data builtin: return type (`Void`) is fully determined by the declaration.


builtin! {
    contract: "header",
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::Header,
    ),
}
