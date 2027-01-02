//! Purpose:
//! Home of the PHP `rename` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - The contract's `path_arguments` entry makes a NUL byte in the declared path/command arguments throw php's `ValueError`, through the shared registry lowering (`crate::builtins::semantics::PathArgument`).
//! - `check` refuses an array at a path parameter, and a `$context` whose static type is neither a
//!   resource nor null.

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::types::PhpType;

builtin! {
    contract: "rename",
    check: check,
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::Rename,
    ),
}

/// Infers every argument, refuses a `$context` whose static type cannot bind, and types the
/// result as a boolean.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    crate::types::checker::builtins::reject_hooked_array_args_at_string_params(cx)?;
    super::context_support::check_context_argument(cx, 2)?;
    Ok(PhpType::Bool)
}
