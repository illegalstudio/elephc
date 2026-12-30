//! Purpose:
//! Home of the PHP `gmmktime` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::registry`.
//!
//! Key details:
//! - No `check` hook is needed: `gmmktime` is a pure-data builtin whose return type
//!   (`Int`) is fully determined by its declaration.


builtin! {
    contract: "gmmktime",
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::Gmmktime,
    ),
}
