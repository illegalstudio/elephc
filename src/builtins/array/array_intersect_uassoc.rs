//! Purpose:
//! Home of the PHP `array_intersect_uassoc` builtin: its declaration, checker hook and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer and callable consumers through the builtin registry.
//!
//! Key details:
//! - Keeps an entry of the first array when the second has an entry with the same string
//!   value whose key the key comparator matches.
//! - Supports the catalogued two-array form, preserving first-array keys and value types.
//! - Shares `__rt_array_udiff_uintersect` with `array_udiff`; the backend passes the mode.

builtin! {
    contract: "array_intersect_uassoc",
    check: super::set_comparator::check,
    lazy_check: true,
    semantics: super::set_comparator::semantics(crate::ir::RuntimeFnId::ArrayIntersectUassoc),
}
