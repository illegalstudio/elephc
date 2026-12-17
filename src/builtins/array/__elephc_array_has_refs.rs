//! Purpose:
//! Home of the internal `__elephc_array_has_refs` builtin: its declaration and semantic target.
//!
//! Called from:
//! - The array preludes (sorts, pad, splice, unique, reverse) through `crate::builtins::registry`.
//!
//! Key details:
//! - Internal (`internal: true`): not a PHP-visible function.
//! - The runtime helper scans the array once; a reference-free array is the common case, so the
//!   preludes copy values and bind by reference only when this answers true.

builtin! {
    contract: "__elephc_array_has_refs",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::ArrayHasRefs,
    ),
}
