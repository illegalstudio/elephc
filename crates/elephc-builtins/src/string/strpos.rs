//! Purpose:
//! Home of the PHP `strpos` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - The declared signature is PHP's own `strpos(string $haystack, string $needle, int $offset = 0)`.
//!   `$offset` is accepted positionally and as a named argument; a negative value is resolved
//!   against the haystack length, and an offset outside the haystack raises PHP's catchable
//!   `ValueError` from the backend lowering.
//! - `check` returns `PhpType::Union([Int, Bool])` (position, or `false` on no match).
//!   A check hook is required because the `builtin!` macro `returns:` field only accepts
//!   a simple type identifier and cannot express a union inline. Argument types are
//!   inferred by the common registry dispatch path before the hook fires.

use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_core::value_model::PhpType;

builtin! {
    contract: "strpos",
    check: check,
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::Strpos,
    ),
}

/// Returns `PhpType::Union([Int, Bool])` for a `strpos` call (position, or `false`).
///
/// A check hook is required because the `builtin!` macro cannot express a union return
/// type inline. Argument types are inferred by the common registry dispatch path before
/// this hook fires; arity is validated by the registry from the declared parameter list.
fn check(_cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    Ok(PhpType::Union(vec![PhpType::Int, PhpType::False]))
}
