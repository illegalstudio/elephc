//! Purpose:
//! Home of the PHP `number_format` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - Accepts a required `num` float and optional `decimals`, `decimal_separator`,
//!   and `thousands_separator` params with PHP-compatible defaults.


builtin! {
    contract: "number_format",
    semantics: semantics(),
}

/// Keeps the nullable separator operands boxed: a run-time `null` selects the parameter
/// default in the backend, it is not coerced to `""` by shared signature planning (#3146).
const fn semantics() -> crate::builtins::semantics::BuiltinSemantics {
    let mut semantics =
        crate::builtins::semantics::runtime_fn_semantics(crate::ir::RuntimeFnId::NumberFormat);
    semantics.argument_lowering =
        crate::builtins::semantics::BuiltinArgumentLowering::PreserveNullable;
    semantics
}
