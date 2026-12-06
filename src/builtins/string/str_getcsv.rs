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
//! - `PreserveOmitted` argument lowering keeps omitted trailing defaults absent, also for
//!   named and literal-spread calls, so an omitted `$escape` (operand 3) stays absent: the
//!   codegen lowering raises PHP 8.4+'s deprecation from that operand count. A run-time
//!   spread binds as a standard call (length-checked, defaults materialized), without it.

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::types::PhpType;

builtin! {
    contract: "str_getcsv",
    check: check,
    semantics: crate::builtins::semantics::with_argument_lowering(
        crate::builtins::semantics::eir_runtime_semantics(crate::ir::RuntimeFnId::StrGetcsv, lower),
        crate::builtins::semantics::BuiltinArgumentLowering::PreserveOmitted,
    ),
}

/// Refuses an array at a `string` parameter, then returns the parsed record type: an indexed
/// `array<string>`.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    crate::types::checker::builtins::reject_hooked_array_args_at_string_params(cx)?;
    Ok(PhpType::Array(Box::new(PhpType::Str)))
}

eir_runtime_lowering!(lower, crate::ir::RuntimeFnId::StrGetcsv);
