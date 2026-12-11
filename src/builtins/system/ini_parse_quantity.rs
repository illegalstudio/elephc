//! Purpose:
//! Home of the PHP `ini_parse_quantity` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `__rt_ini_parse_quantity` ports php-src's `zend_ini_parse_quantity()`: optional sign,
//!   `0x`/`0o`/`0b` or leading-zero octal prefixes, and a `k`/`m`/`g` multiplier, with the same
//!   "Invalid quantity" warnings and overflow results.

builtin! {
    contract: "ini_parse_quantity",
    semantics: crate::builtins::semantics::runtime_fn_semantics(crate::ir::RuntimeFnId::IniParseQuantity),
}
