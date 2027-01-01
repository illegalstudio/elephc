//! Purpose:
//! Home of the PHP `assert` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - The parser gives a one-argument call php-src's generated description,
//!   `assert(<argument>)` (also through a `use function assert as alias;` import, never for an
//!   import that names another function `assert`), and `crate::assertions` guards every direct
//!   call with `zend.assertions`: `-1` compiles it to `true`, and at run time a value of `0`
//!   skips the call and its arguments.
//! - `__rt_assert` follows php-src's order: with `assert.active` off it answers `true` before
//!   reading the description; the description then binds like php's `Throwable|string|null`
//!   parameter, by the caller's `strict_types`; a truthy assertion answers `true`; a Throwable
//!   description is thrown; otherwise `assert.exception` throws `AssertionError` (code 1,
//!   uncaught under `assert.bail`), or `assert.warning` warns, and `assert.bail` ends the
//!   program.
//! - The checker hook refuses a description it knows is an array at compile time; the runtime
//!   throws php's `TypeError` for the other refused values.

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::types::PhpType;

builtin! {
    contract: "assert",
    check: check,
    semantics: crate::builtins::semantics::runtime_fn_semantics(crate::ir::RuntimeFnId::Assert),
}

/// Refuses an array description and answers `bool`.
///
/// A string, null, a Throwable or a scalar (converted to a string) reach the runtime, which
/// tells them apart; an array can never be one of php's `Throwable|string|null`.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    crate::types::checker::builtins::reject_hooked_arg_type(
        cx,
        1,
        "Throwable|string|null",
        |_, ty| !matches!(ty.codegen_repr(), PhpType::Array(_) | PhpType::AssocArray { .. }),
    )?;
    Ok(PhpType::Bool)
}
