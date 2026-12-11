//! Purpose:
//! Home of the PHP `strtok` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `__rt_strtok` keeps the tokenized string between calls; the backend decides at run
//!   time whether a nullable `$token` continues it, and raises PHP's warning when no string
//!   was ever supplied.

builtin! {
    contract: "strtok",
    semantics: semantics(),
}

/// Keeps the nullable operand boxed: its null is tested by the backend at run time.
const fn semantics() -> crate::builtins::semantics::BuiltinSemantics {
    let mut semantics =
        crate::builtins::semantics::runtime_fn_semantics(crate::ir::RuntimeFnId::Strtok);
    semantics.argument_lowering =
        crate::builtins::semantics::BuiltinArgumentLowering::PreserveNullable;
    semantics
}
