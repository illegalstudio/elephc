//! Purpose:
//! Home of the PHP `strrchr` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - The result is `string|false` for every call, the type `strstr()` declares for the same
//!   reason: the backend boxes both outcomes into one `Mixed` cell.
//! - php-src searches for the first byte of the needle only; `__rt_strrchr_pos` owns that.

builtin! {
    contract: "strrchr",
    check: super::strstr::check,
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::Strrchr,
    ),
}
