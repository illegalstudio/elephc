//! Purpose:
//! Home of the PHP `acosh` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - No `check` hook is needed: `acosh` is a pure-data builtin whose return type
//!   (`Float`) is fully determined by its declaration.
//! - The backend calls libm `acosh`, so out-of-domain arguments yield the same `NAN` or
//!   infinity PHP reports.

builtin! {
    contract: "acosh",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::Acosh,
    ),
}
