//! Purpose:
//! Home of the PHP `realpath_cache_get` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - `check` returns `AssocArray{Str, Mixed}` to reflect the cache map structure.
//! - `arity_error` is overridden to preserve the legacy message
//!   "realpath_cache_get() takes exactly 0 arguments" (the registry default for
//!   0-arg builtins produces "takes no arguments").

use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_core::value_model::PhpType;

builtin! {
    contract: "realpath_cache_get",
    check: check,
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::RealpathCacheGet,
    ),
}

/// Returns `AssocArray{Str, Mixed}` reflecting the realpath cache structure.
///
/// The registry enforces 0-argument arity via `arity_error` before calling this hook.
fn check(_cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    Ok(PhpType::AssocArray {
        key: Box::new(PhpType::Str),
        value: Box::new(PhpType::Mixed),
    })
}
