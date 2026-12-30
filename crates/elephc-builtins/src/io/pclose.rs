//! Purpose:
//! Home of the PHP `pclose` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - `check` validates the `handle` argument is a stream resource and returns `Int`.
//! - Arguments are pre-inferred by the registry before the hook runs.

use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_core::value_model::PhpType;

builtin! {
    contract: "pclose",
    check: check,
    semantics: crate::semantics::host_only_runtime_fn_semantics(
        elephc_ir::RuntimeFnId::Pclose,
    ),
}

/// Validates the handle argument is a stream resource and returns `Int`.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    crate::spec::reject_if_process_spawn_forbidden(cx)?;
    crate::checker_builtins::io::common::ensure_stream_resource(
        cx.checker,
        cx.name,
        &cx.args[0],
        cx.env,
    )?;
    Ok(PhpType::Int)
}
