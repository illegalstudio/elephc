//! Purpose:
//! Home of the PHP `touch` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - The contract's `path_arguments` entry makes a NUL byte in the declared path/command arguments throw php's `ValueError`, through the shared registry lowering (`crate::semantics::PathArgument`).
//! - `check` delegates to the relocated `check_touch` helper, which validates that
//!   the optional `mtime`/`atime` timestamp arguments are `int` or `null` and that
//!   `mtime` is not `null` when `atime` is provided.
//! - `arity_error` is overridden to preserve the legacy message
//!   "touch() takes 1, 2, or 3 arguments" (the registry default for a 1-required,
//!   3-max builtin produces "1 to 3 arguments").

use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_chopper::syntax::parser::ast::Expr;
use {elephc_core::value_model::PhpType, elephc_core::value_model::TypeEnv};

builtin! {
    contract: "touch",
    check: check,
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::Touch,
    ),
}

/// Returns `Bool` after validating `touch()` timestamp arguments via `check_touch`.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    check_touch(cx.checker, cx.args, cx.span, cx.env)
}

/// Validates `touch()` arity (1–3 args) and timestamp argument types.
/// Timestamp args must be `int` (a Unix timestamp) or `null` (omit to use current time).
///
/// # Errors
/// Returns an error if:
/// - Arity is 0 or greater than 3
/// - Any timestamp arg is neither `int` nor `null`
/// - `atime` is `null` but `mtime` is non-null (atime implies current time, so mtime cannot be set separately)
///
/// # Returns
/// `Ok(PhpType::Bool)` on success.
fn check_touch(
    checker: &mut dyn elephc_resolver::checker_access::CheckerAccess,
    args: &[Expr],
    span: elephc_chopper::syntax::span::Span,
    env: &TypeEnv,
) -> Result<PhpType, CompileError> {
    if args.is_empty() || args.len() > 3 {
        return Err(CompileError::new(span, "touch() takes 1, 2, or 3 arguments"));
    }
    checker.infer_type(&args[0], env)?;
    let mut timestamp_types = Vec::new();
    for arg in args.iter().skip(1) {
        let ty = checker.infer_type(arg, env)?;
        if !matches!(ty, PhpType::Int | PhpType::Void) {
            return Err(CompileError::new(
                arg.span,
                "touch() timestamp arguments must be int or null",
            ));
        }
        timestamp_types.push(ty);
    }
    if matches!(timestamp_types.first(), Some(PhpType::Void))
        && matches!(timestamp_types.get(1), Some(ty) if !matches!(ty, PhpType::Void))
    {
        return Err(CompileError::new(
            span,
            "touch() mtime cannot be null when atime is provided",
        ));
    }
    Ok(PhpType::Bool)
}
