//! Purpose:
//! Home of the PHP `syslog` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `$priority` binds as an `int` and `$message` as a `string`, by PHP's rules at run time
//!   through the caller's `strict_types`, so the arguments lower with `PreserveValues`.
//! - The shared validator refuses an array or a non-numeric string literal at `$priority`; the
//!   checker refuses an array at `$message`.
//! - `__rt_syslog` opens the log with `syslog.ident` and `syslog.facility` when no `openlog()`
//!   did, then sends one entry per line, with the bytes `syslog.filter` refuses written as
//!   `\xNN`.

use crate::builtins::semantics::{
    runtime_fn_semantics, BuiltinArgumentLowering, BuiltinSemanticInput, BuiltinSemantics, BuiltinValidation,
};
use crate::errors::CompileError;

builtin! {
    contract: "syslog",
    semantics: BuiltinSemantics {
        argument_lowering: BuiltinArgumentLowering::PreserveValues,
        validation: BuiltinValidation::Shared(validate),
        ..runtime_fn_semantics(crate::ir::RuntimeFnId::Syslog)
    },
}

/// Refuses what PHP's `$priority` throws `TypeError` for when it is known statically.
fn validate(input: &BuiltinSemanticInput<'_>) -> Result<(), CompileError> {
    crate::types::checker::builtins::reject_numeric_param_literals(input, &["int"])
}
