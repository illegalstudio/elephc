//! Purpose:
//! Home of the PHP `json_last_error_msg` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::registry`.
//!
//! Key details:
//! - No `check` hook is needed: `json_last_error_msg` takes no arguments and
//!   always returns `Str`. The registry common path enforces arity.


builtin! {
    contract: "json_last_error_msg",
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::JsonLastErrorMsg,
    ),
}
