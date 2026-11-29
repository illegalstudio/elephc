//! Purpose:
//! Home of the PHP `unlink` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::builtins::registry`.
//!
//! Key details:
//! - `path_args` makes a NUL byte in the declared path/command arguments throw php's `ValueError`, through the shared registry lowering (`crate::builtins::semantics::PathArgument`).
//! - `check` returns `Bool`. Unlike `mkdir`/`rmdir`/`chdir`, `unlink` carries a PHAR
//!   side effect: a literal `phar://` URL or any non-literal path links `elephc_phar`
//!   because deletion may target an entry inside a PHAR archive.

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::types::PhpType;

builtin! {
    contract: "unlink",
    check: check,
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::Unlink,
    ),
    path_args: crate::builtins::semantics::THROW_ARG_0,
    requirements: crate::builtins::semantics::unlink_requirements,
}

/// Returns `Bool` and links `elephc_phar` when the target may live in a PHAR archive.
///
/// A literal `phar://` URL links `elephc_phar`; a non-literal path also links it
/// because the scheme is unknown at compile time. A literal non-`phar://` path
/// needs no PHAR bridge.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    cx.checker.infer_type(&cx.args[0], cx.env)?;
    Ok(PhpType::Bool)
}
