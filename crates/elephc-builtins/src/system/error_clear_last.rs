//! Purpose:
//! Home of the PHP `error_clear_last` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::registry`.
//!
//! Key details:
//! - `__rt_error_clear_last` frees the recorded copies, so `error_get_last()` answers null
//!   until the next diagnostic.

builtin! {
    contract: "error_clear_last",
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::ErrorClearLast,
    ),
}
