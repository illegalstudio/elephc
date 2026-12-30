//! Purpose:
//! Home of the PHP `sscanf` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - Accepts required `string` and `format` params plus a variadic `vars` list.
//! - `check` returns `PhpType::Array(Box::new(PhpType::Str))` because the macro
//!   `returns:` field cannot express a parameterized array type inline.

use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_core::value_model::PhpType;

builtin! {
    contract: "sscanf",
    check: check,
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::Sscanf,
    ),
}

/// Returns `PhpType::Array(Box::new(PhpType::Str))` for a `sscanf` call.
///
/// A check hook is required because the `builtin!` macro cannot express a
/// parameterized array return type inline.
fn check(_cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    Ok(PhpType::Array(Box::new(PhpType::Str)))
}
