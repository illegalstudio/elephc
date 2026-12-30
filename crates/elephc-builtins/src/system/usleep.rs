//! Purpose:
//! Home of the PHP `usleep` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::registry`.
//!
//! Key details:
//! - No `check` hook is needed: `usleep` is a pure-data builtin whose return type
//!   (`Void`) is fully determined by its declaration.


builtin! {
    contract: "usleep",
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::Usleep,
    ),
}
