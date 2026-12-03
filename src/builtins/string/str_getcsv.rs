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
//! - The EIR hook forwards the raw operands, so an omitted `$escape` (operand 3) stays
//!   absent: the codegen lowering raises PHP 8.4+'s deprecation from that operand count.

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::types::PhpType;

builtin! {
    contract: "str_getcsv",
    check: check,
    semantics: crate::builtins::semantics::eir_runtime_semantics(
        crate::ir::RuntimeFnId::StrGetcsv,
        lower,
    ),
}

/// Returns the parsed record type: an indexed `array<string>`.
fn check(_cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    Ok(PhpType::Array(Box::new(PhpType::Str)))
}

eir_runtime_lowering!(lower, crate::ir::RuntimeFnId::StrGetcsv);
