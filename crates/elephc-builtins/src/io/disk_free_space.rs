//! Purpose:
//! Home of the PHP `disk_free_space` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::registry`.
//!
//! Key details:
//! - The contract's `path_arguments` entry makes a NUL byte in the declared path/command arguments throw php's `ValueError`, through the shared registry lowering (`crate::semantics::PathArgument`).
//! - `check` returns `Union(Float, False)` reflecting PHP behaviour where `disk_free_space`
//!   returns the available byte count on success or `false` on failure.
//! - The registry pre-infers arguments before calling this hook.

use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_core::value_model::PhpType;

builtin! {
    contract: "disk_free_space",
    check: check,
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::DiskFreeSpace,
    ),
}

/// Returns `Union(Float, False)` reflecting that `disk_free_space` can return bytes or `false`.
///
/// The registry pre-infers arguments before calling this hook.
pub fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    Ok(cx.checker.normalize_union_type(vec![PhpType::Float, PhpType::False]))
}
