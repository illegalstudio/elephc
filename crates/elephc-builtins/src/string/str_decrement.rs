//! Purpose:
//! Home of the PHP `str_decrement` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::registry`.
//!
//! Key details:
//! - `__rt_str_decrement` validates and steps the string; the backend raises its three
//!   `ValueError`s (empty string, non-alphanumeric byte, out of decrement range).

builtin! {
    contract: "str_decrement",
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::StrDecrement,
    ),
}
