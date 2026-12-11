//! Purpose:
//! Home of the PHP `strnatcasecmp` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - Shares `__rt_strnatcmp` (case-folding mode) with `natcasesort()`; the backend
//!   normalizes the result to -1, 0 or 1.

builtin! {
    contract: "strnatcasecmp",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::Strnatcasecmp,
    ),
}
