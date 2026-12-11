//! Purpose:
//! Home of the PHP `strcoll` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `__rt_strcoll` calls libc's `strcoll`, so the result follows the collation
//!   `setlocale()` selected. Like PHP it compares up to the first NUL byte and returns
//!   libc's raw result, of which only the sign is portable.

builtin! {
    contract: "strcoll",
    semantics: crate::builtins::semantics::runtime_fn_semantics(crate::ir::RuntimeFnId::Strcoll),
}
