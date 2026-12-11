//! Purpose:
//! Home of the PHP `asinh` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - No `check` hook is needed: `asinh` is a pure-data builtin whose return type
//!   (`Float`) is fully determined by its declaration.
//! - The backend calls libm `asinh`, so out-of-domain arguments yield the same `NAN` or
//!   infinity PHP reports.

builtin! {
    contract: "asinh",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::Asinh,
    ),
}
