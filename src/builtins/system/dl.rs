//! Purpose:
//! Home of the PHP `dl` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - A compiled program cannot load a PHP extension, so `dl()` answers as php-src does with
//!   `enable_dl` off: the warning `dl(): Dynamically loaded extensions aren't enabled` and
//!   `false`. Extensions are linked at build time instead.

builtin! {
    contract: "dl",
    semantics: crate::builtins::semantics::runtime_fn_semantics(crate::ir::RuntimeFnId::Dl),
}
