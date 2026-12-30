//! Purpose:
//! Home of the PHP `hash_algos` builtin: single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - A check hook is required because `builtin!`'s `returns:` field cannot express an
//!   array return type inline; the hook returns `PhpType::Array(Box::new(PhpType::Str))`.
//! - No bridge library is required (pure compile-time name list, no crypto).
//! - Arity (0 args) is validated by the registry.

use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_core::value_model::PhpType;

builtin! {
    contract: "hash_algos",
    check: check,
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::HashAlgos,
    ),
}

/// Returns `PhpType::Array(Box::new(PhpType::Str))` for a `hash_algos` call.
///
/// A check hook is required because the `builtin!` macro cannot express array return
/// types inline. No bridge library is required. Arity (0 args) is pre-validated by
/// the registry before this hook fires.
fn check(_cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    Ok(PhpType::Array(Box::new(PhpType::Str)))
}
