//! Purpose:
//! Home of the PHP `levenshtein` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `__rt_levenshtein` runs php-src's recurrence over one heap row; omitted costs are 1.

builtin! {
    contract: "levenshtein",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::Levenshtein,
    ),
}
