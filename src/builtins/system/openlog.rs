//! Purpose:
//! Home of the PHP `openlog` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `$prefix` binds as a `string`, `$flags` and `$facility` as `int`s, by PHP's rules at run
//!   time through the caller's `strict_types`, so the arguments lower with `PreserveValues`: a
//!   raw value reaches the backend's guards unconverted, in parameter order.
//! - The shared validator refuses an array or a non-numeric string literal at either `int`,
//!   which PHP throws `TypeError` for, as for `time_nanosleep()`; the checker refuses an array
//!   at `$prefix`.
//! - `__rt_openlog` keeps a C copy of the prefix while the log is open, as php-src's
//!   `BG(syslog_device)` does, because the C library keeps the pointer it was given.

use crate::builtins::semantics::{
    runtime_fn_semantics, BuiltinArgumentLowering, BuiltinSemanticInput, BuiltinSemantics, BuiltinValidation,
};
use crate::errors::CompileError;

builtin! {
    contract: "openlog",
    semantics: BuiltinSemantics {
        argument_lowering: BuiltinArgumentLowering::PreserveValues,
        validation: BuiltinValidation::Shared(validate),
        ..runtime_fn_semantics(crate::ir::RuntimeFnId::Openlog)
    },
}

/// Refuses what PHP's `$flags` and `$facility` throw `TypeError` for when it is known statically.
fn validate(input: &BuiltinSemanticInput<'_>) -> Result<(), CompileError> {
    crate::types::checker::builtins::reject_numeric_param_literals_at(input, &[(1, "int"), (2, "int")])
}
