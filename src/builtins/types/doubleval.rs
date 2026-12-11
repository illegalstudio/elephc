//! Purpose:
//! Home of the PHP `doubleval` builtin: the registry-visible alias of `floatval`.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `doubleval` shares `floatval`'s float-cast semantics, so both lower through the
//!   reusable EIR cast and accept the same runtime callable sources.

builtin! {
    contract: "doubleval",
    semantics: super::floatval::floatval_semantics(),
}
