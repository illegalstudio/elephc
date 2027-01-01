//! Purpose:
//! Home of the PHP `time_sleep_until` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - The shared validator refuses an array or a non-numeric string literal, which PHP's `float`
//!   parameter throws `TypeError` for; the lowering binds the rest by PHP's rules at run time
//!   and throws php-src's `ValueError` outside `0..=18446744073` seconds (NaN included).
//! - The argument reaches the lowering as the caller passed it (`PreserveValues`): the shared
//!   call lowering would widen an int-sized `null` or bool to a float first, losing PHP's null
//!   deprecation and the strict-mode `TypeError` for a bool.
//! - `__rt_time_sleep_until` follows php-src: the target and the current time in nanoseconds
//!   as unsigned 64-bit values, a warning and `false` for a time already past, and a sleep
//!   resumed after every signal handler until the target is reached.

use crate::builtins::semantics::{
    runtime_fn_semantics, BuiltinArgumentLowering, BuiltinSemanticInput, BuiltinSemantics,
    BuiltinValidation,
};
use crate::errors::CompileError;

builtin! {
    contract: "time_sleep_until",
    semantics: BuiltinSemantics {
        validation: BuiltinValidation::Shared(validate),
        argument_lowering: BuiltinArgumentLowering::PreserveValues,
        ..runtime_fn_semantics(crate::ir::RuntimeFnId::TimeSleepUntil)
    },
}

/// Refuses what PHP's `float $timestamp` throws `TypeError` for when it is known statically.
///
/// An array, or a string that is not fully numeric, is a `TypeError` in PHP, while ints,
/// booleans and `null` coerce.
fn validate(input: &BuiltinSemanticInput<'_>) -> Result<(), CompileError> {
    crate::types::checker::builtins::reject_numeric_param_literals(input, &["float"])
}
