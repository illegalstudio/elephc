//! Purpose:
//! Home of the PHP `fnmatch` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::builtins::registry`.
//!
//! Key details:
//! - `path_args` makes a NUL byte in the declared path/command arguments throw php's `ValueError`, through the shared registry lowering (`crate::builtins::semantics::PathArgument`).
//! - `check` validates that the optional `flags` argument, when present, has type `Int`.
//! - The registry pre-infers all arguments before calling the hook; the hook calls
//!   `infer_type` on `flags` again (idempotent) to obtain its resolved type.

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::types::PhpType;

builtin! {
    contract: "fnmatch",
    check: check,
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::Fnmatch,
    ),
    path_args: crate::builtins::semantics::THROW_ARGS_0_1,
}

/// Returns `Bool`, requiring the optional `flags` argument to be of type `Int`.
///
/// The registry pre-infers all arguments before calling this hook. The hook
/// re-infers the optional `flags` argument (idempotent) to obtain its resolved
/// type, and emits a diagnostic if the type is not `Int`.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    if let Some(flags) = cx.args.get(2) {
        let flags_ty = cx.checker.infer_type(flags, cx.env)?;
        if flags_ty != PhpType::Int {
            return Err(CompileError::new(cx.span, "fnmatch() flags must be int"));
        }
    }
    Ok(PhpType::Bool)
}
