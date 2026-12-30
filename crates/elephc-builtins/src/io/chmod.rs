//! Purpose:
//! Home of the PHP `chmod` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - The contract's `path_arguments` entry makes a NUL byte in the declared path/command arguments throw php's `ValueError`, through the shared registry lowering (`crate::semantics::PathArgument`).
//! - `check` returns `Bool` and requires the `permissions` argument to be `Int`,
//!   emitting the diagnostic at the mode argument's span.

use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_core::value_model::PhpType;

builtin! {
    contract: "chmod",
    check: check,
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::Chmod,
    ),
}

/// Returns `Bool`, rejecting a non-`Int` `permissions` argument at its own span.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    cx.checker.infer_type(&cx.args[0], cx.env)?;
    let mode_ty = cx.checker.infer_type(&cx.args[1], cx.env)?;
    if mode_ty != PhpType::Int {
        return Err(CompileError::new(cx.args[1].span, "chmod() mode must be int"));
    }
    Ok(PhpType::Bool)
}
