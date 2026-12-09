//! Purpose:
//! Home of the PHP `chgrp` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::builtins::registry`.
//!
//! Key details:
//! - The contract's `path_arguments` entry makes a NUL byte in the declared path/command arguments throw php's `ValueError`, through the shared registry lowering (`crate::builtins::semantics::PathArgument`).
//! - `check` returns `Bool` and requires the `group` argument to be `Int` or `Str`
//!   (a numeric GID or a group name), emitting the diagnostic at that argument's span.

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::types::PhpType;

builtin! {
    contract: "chgrp",
    check: check,
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::Chgrp,
    ),
}

/// Returns `Bool`, rejecting a `group` argument that is neither `Int` nor `Str`.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    cx.checker.infer_type(&cx.args[0], cx.env)?;
    let principal_ty = cx.checker.infer_type(&cx.args[1], cx.env)?;
    // A gradual principal is dispatched on its runtime tag, which raises php's TypeError.
    if !matches!(
        principal_ty.codegen_repr(),
        PhpType::Int | PhpType::Str | PhpType::Mixed | PhpType::Union(_)
    ) {
        return Err(CompileError::new(
            cx.args[1].span,
            &format!("{}() owner/group must be int or string", cx.name),
        ));
    }
    Ok(PhpType::Bool)
}
