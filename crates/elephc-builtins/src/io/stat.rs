//! Purpose:
//! Home of the PHP `stat` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - The contract's `path_arguments` entry makes a NUL byte in the path argument answer `false` (php's null-byte refusal for read-only queries), through the shared registry lowering.
//! - `check` returns `assoc-array<mixed, int>|bool` via `stat_result_type`, reflecting
//!   PHP behaviour where `stat` returns the stat buffer array on success or `false` on failure.
//! - The registry pre-infers arguments before calling this hook.

use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_core::value_model::PhpType;

builtin! {
    contract: "stat",
    check: check,
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::Stat,
    ),
}

/// Returns `assoc-array<mixed, int>|bool` reflecting that `stat` returns a buffer or `false`.
///
/// The registry pre-infers arguments before calling this hook.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    Ok(crate::io::stat_support::stat_result_type(cx.checker))
}
