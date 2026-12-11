//! Purpose:
//! Home of the PHP `substr_compare` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - No `check` hook is needed: the contract's `int` return is authoritative.
//! - The call can throw `ValueError` for a negative `$length` or an `$offset` past the
//!   haystack end; the backend lowering raises both from the status `__rt_substr_compare`
//!   returns.

builtin! {
    contract: "substr_compare",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::SubstrCompare,
    ),
}
