//! Purpose:
//! Home of the PHP `ord` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::registry`.
//!
//! Key details:
//! - No `check` hook is needed: `ord` is a pure-data builtin whose return type
//!   (`Int`) is fully determined by its declaration. The registry derives the
//!   return type from the `returns:` field without calling a check hook.


builtin! {
    contract: "ord",
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::Ord,
    ),
}
