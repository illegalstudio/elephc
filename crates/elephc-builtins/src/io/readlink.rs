//! Purpose:
//! Home of the PHP `readlink` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - The contract's `path_arguments` entry makes a NUL byte in the declared path/command arguments throw php's `ValueError`, through the shared registry lowering (`crate::semantics::PathArgument`).
//! - `check` returns `normalize_union_type([Str, Bool])` reflecting PHP behaviour
//!   where `readlink` returns the symlink target or `false` on failure. A check hook
//!   is required because the union return cannot be expressed through the scalar
//!   `returns:` field.

use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_core::value_model::PhpType;

builtin! {
    contract: "readlink",
    check: check,
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::Readlink,
    ),
}

/// Returns `Union(Str, Bool)` reflecting the link target on success or `false` on failure.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    cx.checker.infer_type(&cx.args[0], cx.env)?;
    Ok(cx.checker.normalize_union_type(vec![PhpType::Str, PhpType::False]))
}
