//! Purpose:
//! Home of the PHP `umask` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::registry`.
//!
//! Key details:
//! - No `check` hook: `umask` is a pure-data builtin whose `Int` return type is
//!   fully determined by its declaration. The registry common path infers the
//!   optional argument and enforces arity before falling back to `returns`.
//! - `arity_error` is overridden to preserve the legacy message
//!   "umask() takes 0 or 1 arguments" (the registry default for a 0-required,
//!   1-optional builtin produces "takes at most 1 argument").


builtin! {
    contract: "umask",
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::Umask,
    ),
}
