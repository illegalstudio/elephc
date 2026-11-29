//! Purpose:
//! Home of the PHP `chmod` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::builtins::registry`.
//!
//! Key details:
//! - `path_args` makes a NUL byte in the declared path/command arguments throw php's `ValueError`, through the shared registry lowering (`crate::builtins::semantics::PathArgument`).
//! - `check` returns `Bool` and requires the `permissions` argument to be `Int`,
//!   emitting the diagnostic at the mode argument's span.

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::types::PhpType;

builtin! {
    contract: "chmod",
    check: check,
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::Chmod,
    ),
    path_args: crate::builtins::semantics::THROW_ARG_0,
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
