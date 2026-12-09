//! Purpose:
//! Home of the internal `__elephc_array_merge_packed` builtin: its declaration and semantic target.
//!
//! Called from:
//! - The gradual `array_merge()` prelude (`crate::array_merge_prelude`) through `crate::builtins::registry`.
//!
//! Key details:
//! - Internal (`internal: true`): not a PHP-visible function.
//! - Merges two boxed packed lists natively and answers `null` when the prelude's PHP loop must
//!   decide instead (see `__rt_array_merge_packed`).

builtin! {
    contract: "__elephc_array_merge_packed",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::ArrayMergePacked,
    ),
}
