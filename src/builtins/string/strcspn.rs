//! Purpose:
//! Home of the PHP `strcspn` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - No `check` hook is needed: the contract's `int` return is authoritative and the call
//!   has no failure mode. It returns the length of the leading segment that contains none of the listed bytes.
//! - `strspn` and `strcspn` share the `__rt_strspn` runtime helper; the backend passes the
//!   mode that tells them apart.

builtin! {
    contract: "strcspn",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::Strcspn,
    ),
}
