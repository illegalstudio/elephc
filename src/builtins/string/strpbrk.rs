//! Purpose:
//! Home of the PHP `strpbrk` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - The result is `string|false` for every call, the type `strstr()` declares for the same
//!   reason: the backend boxes both outcomes into one `Mixed` cell.
//! - An empty `$characters` is PHP's catchable `ValueError`, raised by the lowering before
//!   `__rt_strpbrk_pos` runs.

builtin! {
    contract: "strpbrk",
    check: super::strstr::check,
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::Strpbrk,
    ),
}
