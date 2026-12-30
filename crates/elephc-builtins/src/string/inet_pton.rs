//! Purpose:
//! Home of the PHP `inet_pton` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - `check` returns the `string|false` union: `inet_pton` returns `false` for invalid
//!   IP address strings. A check hook is required because the `builtin!` macro cannot
//!   express a union return type inline.
//! - Argument types are inferred by the common registry dispatch path before the hook fires.

use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_core::value_model::PhpType;

builtin! {
    contract: "inet_pton",
    check: check,
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::InetPton,
    ),
}

/// Returns `PhpType::Union([Str, Bool])` for an `inet_pton` call.
///
/// The union return (string on success, false on invalid input) cannot be expressed
/// inline in the `builtin!` macro so a check hook is required.
/// Argument types are inferred by the common registry dispatch path before this hook fires;
/// arity (exactly 1 arg) is pre-validated by the registry.
fn check(_cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    Ok(PhpType::Union(vec![PhpType::Str, PhpType::False]))
}
