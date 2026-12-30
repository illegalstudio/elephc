//! Purpose:
//! Home of the PHP `lcfirst` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::registry`.
//!
//! Key details:
//! - No `check` hook is needed: `lcfirst` is a pure-data builtin whose return
//!   type (`Str`) is fully determined by its declaration. The registry derives the
//!   return type from the `returns:` field without calling a check hook.


builtin! {
    contract: "lcfirst",
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::Lcfirst,
    ),
}
