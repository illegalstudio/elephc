//! Purpose:
//! Home of the internal `__elephc_array_pad_packed` builtin: its declaration and semantic target.
//!
//! Called from:
//! - The gradual `array_pad()` prelude (`crate::array_gradual_prelude`) through `crate::builtins::registry`.
//!
//! Key details:
//! - Internal (`internal: true`): not a PHP-visible function.
//! - Pads a boxed packed list natively and answers `null` when the prelude's PHP loop must
//!   decide instead (see `__rt_array_pad_packed`).

builtin! {
    contract: "__elephc_array_pad_packed",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::ArrayPadPacked,
    ),
}
