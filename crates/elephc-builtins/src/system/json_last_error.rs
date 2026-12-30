//! Purpose:
//! Home of the PHP `json_last_error` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::registry`.
//!
//! Key details:
//! - No `check` hook is needed: `json_last_error` takes no arguments and always
//!   returns `Int`. The registry common path enforces arity before falling back
//!   to `returns`.


builtin! {
    contract: "json_last_error",
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::JsonLastError,
    ),
}
