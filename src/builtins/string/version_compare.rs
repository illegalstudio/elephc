//! Purpose:
//! Home of the PHP `version_compare` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `__rt_version_compare` is php-src's `php_version_compare()`; `__rt_version_compare_op`
//!   applies the optional operator, whose spelling must match exactly, and the backend raises
//!   the `ValueError` for an unknown one.

builtin! {
    contract: "version_compare",
    semantics: semantics(),
}

/// Keeps the nullable operand boxed: its null is tested by the backend at run time.
const fn semantics() -> crate::builtins::semantics::BuiltinSemantics {
    let mut semantics =
        crate::builtins::semantics::runtime_fn_semantics(crate::ir::RuntimeFnId::VersionCompare);
    semantics.argument_lowering =
        crate::builtins::semantics::BuiltinArgumentLowering::PreserveNullable;
    semantics
}
