//! Purpose:
//! Home of the PHP `fstat` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - `check` validates the `stream` argument is a stream resource via
//!   `ensure_stream_resource`, then returns `assoc-array<mixed, int>|bool` via
//!   `stat_result_type`. PHP's `fstat` returns the stat buffer array on success or
//!   `false` on failure.
//! - `ensure_stream_resource` is kept in `common.rs` (not moved) because
//!   `streams.rs` also uses it; it is widened to `pub(crate)` for access here.
//! - The registry pre-infers arguments before calling this hook (idempotent with
//!   the infer call inside `ensure_stream_resource`).

use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_core::value_model::PhpType;

builtin! {
    contract: "fstat",
    check: check,
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::Fstat,
    ),
}

/// Validates `stream` is a stream resource and returns `assoc-array<mixed, int>|bool`.
///
/// Calls `ensure_stream_resource` to emit a type error if the argument is not a
/// compatible stream type, then returns the stat result type via `stat_result_type`.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    crate::checker_builtins::io::common::ensure_stream_resource(
        cx.checker,
        cx.name,
        &cx.args[0],
        cx.env,
    )?;
    Ok(crate::io::stat_support::stat_result_type(cx.checker))
}
