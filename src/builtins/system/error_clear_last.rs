//! Purpose:
//! Home of the PHP `error_clear_last` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `__rt_error_clear_last` frees the recorded copies, so `error_get_last()` answers null
//!   until the next diagnostic.

builtin! {
    contract: "error_clear_last",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::ErrorClearLast,
    ),
}
