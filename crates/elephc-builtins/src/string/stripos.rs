//! Purpose:
//! Home of the PHP `stripos` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - The declared signature is PHP's own `stripos(string $haystack, string $needle, int $offset = 0)`,
//!   the case-insensitive twin of `strpos()`. `$offset` is accepted positionally and as a named
//!   argument; a negative value is resolved against the haystack length, and an offset outside
//!   the haystack raises PHP's catchable `ValueError` from the backend lowering — the shared
//!   `lower_string_position` path both spellings go through.
//! - Case folding is ASCII-only, matching php-src's locale-independent `zend_tolower_ascii`.
//! - `check` returns `PhpType::Union([Int, False])` (position, or `false` on no match).
//!   A check hook is required because the `builtin!` macro `returns:` field only accepts
//!   a simple type identifier and cannot express a union inline. Argument types are
//!   inferred by the common registry dispatch path before the hook fires.

use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_core::value_model::PhpType;

builtin! {
    contract: "stripos",
    check: check,
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::Stripos,
    ),
}

/// Returns `PhpType::Union([Int, Bool])` for a `stripos` call (position, or `false`).
///
/// A check hook is required because the `builtin!` macro cannot express a union return
/// type inline. Argument types are inferred by the common registry dispatch path before
/// this hook fires; arity is validated by the registry from the declared parameter list.
fn check(_cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    Ok(PhpType::Union(vec![PhpType::Int, PhpType::False]))
}
