//! Purpose:
//! Home of the PHP `scandir` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::builtins::registry`.
//!
//! Key details:
//! - The contract's `path_arguments` entry makes a NUL byte in the declared path/command arguments throw php's `ValueError`, through the shared registry lowering (`crate::builtins::semantics::PathArgument`).
//! - `check` returns `Array<Str>` (the directory entries). PHP's type is `array|false`, but the
//!   checker refuses such a union where an array is required (`sort()`, `array_diff()`), so a
//!   directory that does not open answers an empty array after php's warnings.
//! - The arguments lower with `PreserveValues` and bind by PHP's rules at run time, as those of
//!   `dir()` do. An accepted `$context` is not used.

use crate::builtins::semantics::{runtime_fn_semantics, BuiltinArgumentLowering, BuiltinSemantics};
use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::types::PhpType;

builtin! {
    contract: "scandir",
    check: check,
    semantics: BuiltinSemantics {
        argument_lowering: BuiltinArgumentLowering::PreserveValues,
        ..runtime_fn_semantics(crate::ir::RuntimeFnId::Scandir)
    },
}

/// Returns `Array<Str>` reflecting that `scandir` yields directory entry names.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    cx.checker.infer_type(&cx.args[0], cx.env)?;
    super::context_support::check_context_argument(cx, 2)?;
    Ok(PhpType::Array(Box::new(PhpType::Str)))
}
