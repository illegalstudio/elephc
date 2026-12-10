//! Purpose:
//! Home of the PHP `unpack` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `__rt_unpack` is php-src's `PHP_FUNCTION(unpack)`: it walks the format, raises the
//!   warnings itself and reports through a status record whether the call returns the
//!   array or `false`, or which `ValueError` the backend has to throw.

builtin! {
    contract: "unpack",
    semantics: crate::builtins::semantics::runtime_fn_semantics(crate::ir::RuntimeFnId::Unpack),
}
