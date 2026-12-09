//! Purpose:
//! Home of the PHP `str_increment` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `__rt_str_increment` validates and steps the string; the backend raises its two
//!   `ValueError`s (empty string, non-alphanumeric byte).

builtin! {
    contract: "str_increment",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::StrIncrement,
    ),
}
