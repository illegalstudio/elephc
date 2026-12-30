//! Purpose:
//! Home of the PHP `shell_exec` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::registry`.
//!
//! Key details:
//! - The contract's `path_arguments` entry makes a NUL byte in the declared path/command arguments throw php's `ValueError`, through the shared registry lowering (`crate::semantics::PathArgument`).
//! - Pure-data builtin: return type (`Str`) is fully determined by the declaration.


use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_core::value_model::PhpType;

builtin! {
    contract: "shell_exec",
    check: check,
    semantics: crate::semantics::host_only_runtime_fn_semantics(
        elephc_ir::RuntimeFnId::ShellExec,
    ),
}

/// Refuses the call on targets whose sandbox forbids spawning a process; the
/// return type is otherwise exactly the declaration's.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    crate::spec::reject_if_process_spawn_forbidden(cx)?;
    Ok(PhpType::Str)
}
