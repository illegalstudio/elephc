//! Purpose:
//! Home of the PHP `strnatcmp` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - Shares `__rt_strnatcmp` with `natsort()` and `SORT_NATURAL`; the backend normalizes
//!   the result to -1, 0 or 1.

builtin! {
    contract: "strnatcmp",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::Strnatcmp,
    ),
}
