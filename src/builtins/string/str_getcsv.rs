//! Purpose:
//! Home of the PHP `str_getcsv` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - Parsing shares `__rt_csv_parse` with `fgetcsv()` in string mode, so an enclosure that
//!   runs to the end keeps the rest of the string instead of reading further lines.
//! - The result is a fresh `array<string>`; php-src's `[null]` for an empty string becomes
//!   `[""]` (documented incompatibility).
//! - The EIR hook raises PHP 8.4+'s `$escape` deprecation when `$escape` (operand 3) is
//!   omitted; see `crate::builtins::io::csv_support`.

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::types::PhpType;

builtin! {
    contract: "str_getcsv",
    check: check,
    semantics: crate::builtins::io::csv_support::csv_semantics(
        crate::ir::RuntimeFnId::StrGetcsv,
        lower,
    ),
}

/// Returns the parsed record type: an indexed `array<string>`.
fn check(_cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    Ok(PhpType::Array(Box::new(PhpType::Str)))
}

/// Lowers `str_getcsv()` through the shared CSV hook; `$escape` is operand 3.
fn lower(
    ctx: &mut dyn crate::builtins::semantics::BuiltinLoweringContext,
    call: &crate::builtins::semantics::NormalizedBuiltinCall<'_>,
) -> Result<
    crate::builtins::semantics::LoweredBuiltinValue,
    crate::builtins::semantics::BuiltinLoweringError,
> {
    crate::builtins::io::csv_support::lower_csv_call(ctx, call, crate::ir::RuntimeFnId::StrGetcsv, 3)
}
