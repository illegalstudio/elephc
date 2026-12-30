//! Purpose:
//! Home of the PHP `grapheme_strrev` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - `check` returns `PhpType::Union([Str, Bool])` (the reversed string, or `false`).
//!   A check hook is required because the `builtin!` macro `returns:` field cannot
//!   express a union inline; `returns: Mixed` is a placeholder overridden by the hook.
//! - The check hook also reproduces the legacy argument-type guard: a statically
//!   non-string argument is rejected with `"grapheme_strrev() argument must be string"`.
//!   The common registry dispatch path does not enforce parameter types, so the guard
//!   must re-infer the argument type here. Arity (exactly 1, from the param list) is
//!   pre-validated by the registry's `check_arity` before the hook fires, so the single
//!   operand index is always present.

use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_core::value_model::PhpType;

builtin! {
    contract: "grapheme_strrev",
    check: check,
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::GraphemeStrrev,
    ),
}

/// Validates a `grapheme_strrev` call and returns `PhpType::Union([Str, Bool])`.
///
/// Reproduces the legacy argument-type guard: a statically non-string argument
/// (anything other than `Str`, `Mixed`, or a `Union`) is rejected. Arity is
/// pre-validated by the registry, so `cx.args[0]` is always present. The argument
/// type is re-inferred here because the common registry dispatch path discards the
/// inferred types and does not enforce declared parameter types.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    let ty = cx.checker.infer_type(&cx.args[0], cx.env)?;
    if !matches!(ty, PhpType::Str | PhpType::Mixed | PhpType::Union(_)) {
        return Err(CompileError::new(
            cx.span,
            "grapheme_strrev() argument must be string",
        ));
    }
    Ok(PhpType::Union(vec![PhpType::Str, PhpType::False]))
}
