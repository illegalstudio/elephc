//! Purpose:
//! Home of the PHP `array_uintersect_assoc` builtin: its declaration, checker hook and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer and callable consumers through the builtin registry.
//!
//! Key details:
//! - Keeps an entry of the first array when the second has the same key with a value the
//!   value comparator matches.
//! - Supports the catalogued two-array form, preserving first-array keys and value types.
//! - Shares `__rt_array_udiff_uintersect` with `array_udiff`; the backend passes the mode.

builtin! {
    contract: "array_uintersect_assoc",
    check: super::set_comparator::check,
    lazy_check: true,
    semantics: super::set_comparator::semantics(crate::ir::RuntimeFnId::ArrayUintersectAssoc),
}
