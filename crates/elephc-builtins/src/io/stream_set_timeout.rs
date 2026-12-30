//! Purpose:
//! Home of the PHP `stream_set_timeout` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - `check` validates that the first argument is a stream resource before returning `Bool`.
//! - `microseconds` is optional (defaults to 0). Arguments are pre-inferred by the registry.

use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_core::value_model::PhpType;

builtin! {
    contract: "stream_set_timeout",
    check: check,
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::StreamSetTimeout,
    ),
}

/// Validates the stream resource argument and returns `Bool`.
pub fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    crate::checker_builtins::io::common::ensure_stream_resource(
        cx.checker,
        cx.name,
        &cx.args[0],
        cx.env,
    )?;
    Ok(PhpType::Bool)
}
