//! Purpose:
//! Home of the PHP `preg_replace` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::registry`.
//!
//! Key details:
//! - Pure-data builtin: return type (`Str`) is fully determined by the declaration.


builtin! {
    contract: "preg_replace",
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::PregReplace,
    ),
}
