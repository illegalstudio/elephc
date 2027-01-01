//! Purpose:
//! Home of the PHP `time_nanosleep` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - The shared validator refuses an array or a non-numeric string literal at either `int`
//!   parameter, which PHP throws `TypeError` for; the lowering binds the rest by PHP's rules
//!   at run time and throws php-src's `ValueError`s for a negative value. A validator rather
//!   than a checker hook lets a call unpack a runtime list, whose length only the run time knows.
//! - `__rt_time_nanosleep` answers `true`, `false` for an unexpected failure, or, when a
//!   signal handler interrupts the sleep, php-src's `["seconds" => ..., "nanoseconds" => ...]`
//!   with the time left. A nanosecond count past 999999999 is the `EINVAL` `ValueError`.
//! - The result type is pinned to `Mixed`, as for `getrusage()`: the contract's `array|bool`
//!   is a boxed value at run time.

use crate::builtins::semantics::{
    runtime_fn_semantics, BuiltinResultType, BuiltinSemanticInput, BuiltinSemantics,
    BuiltinValidation,
};
use crate::errors::CompileError;
use crate::types::PhpType;

builtin! {
    contract: "time_nanosleep",
    semantics: time_nanosleep_semantics(),
}

/// Builds runtime-call semantics that validate both `int`s and keep the boxed `array|bool`
/// payload.
const fn time_nanosleep_semantics() -> BuiltinSemantics {
    let mut semantics = runtime_fn_semantics(crate::ir::RuntimeFnId::TimeNanosleep);
    semantics.validation = BuiltinValidation::Shared(validate);
    semantics.result_type = BuiltinResultType::Shared(mixed_result);
    semantics
}

/// Returns Mixed because the result is `true`, `false` or the array of the time left.
fn mixed_result(_input: &BuiltinSemanticInput<'_>) -> PhpType {
    PhpType::Mixed
}

/// Refuses what PHP's two `int` parameters throw `TypeError` for when it is known statically.
///
/// An array, or a string that is not fully numeric, is a `TypeError` in PHP, while booleans,
/// `null` and floats coerce.
fn validate(input: &BuiltinSemanticInput<'_>) -> Result<(), CompileError> {
    crate::types::checker::builtins::reject_numeric_param_literals(input, &["int", "int"])
}
