//! Purpose:
//! Home of the PHP `strcasecmp` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::registry`.
//!
//! Key details:
//! - No `check` hook is needed: `strcasecmp` is a pure-data builtin whose return
//!   type (`Int`) is fully determined by its declaration. The registry derives the
//!   return type from the `returns:` field without calling a check hook.


builtin! {
    contract: "strcasecmp",
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::Strcasecmp,
    ),
}
