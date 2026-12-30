//! Purpose:
//! Home of the internal `__elephc_strtotime_raw` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::registry`.
//!
//! Key details:
//! - This is an internal builtin (`internal: true`) not exposed as a PHP-visible function.
//!   It is a raw strtotime alias returning a plain integer rather than int|false.
//! - The `arity_error` override preserves the user-facing `strtotime` error message.


builtin! {
    contract: "__elephc_strtotime_raw",
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::ElephcStrtotimeRaw,
    ),
}
