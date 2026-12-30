//! Purpose:
//! Home of the PHP `ctype_alpha` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::registry`.
//!
//! Key details:
//! - No `check` hook is needed: `ctype_alpha` is a pure-data builtin whose return type
//!   (`Bool`) is fully determined by its declaration. The registry derives the
//!   return type from the `returns:` field without calling a check hook.


builtin! {
    contract: "ctype_alpha",
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::CtypeAlpha,
    ),
}
