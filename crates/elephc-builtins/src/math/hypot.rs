//! Purpose:
//! Home of the PHP `hypot` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::registry`.
//!
//! Key details:
//! - No `check` hook is needed: `hypot` is a pure-data builtin whose return type
//!   (`Float`) is fully determined by its declaration.


builtin! {
    contract: "hypot",
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::Hypot,
    ),
}
