//! Purpose:
//! Home of the PHP `popen` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - The contract's `path_arguments` entry makes a NUL byte in the declared path/command arguments throw php's `ValueError`, through the shared registry lowering (`crate::semantics::PathArgument`).
//! - `check` returns `Union(stream_resource, Bool)` to reflect PHP's false-on-failure
//!   pattern. The arguments are a command string and mode string, not resources — they
//!   are pre-inferred by the registry and no resource validation is performed.
//! - `returns: Mixed` is used because the union involves a resource type that the
//!   scalar `returns:` field cannot express.

use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_core::value_model::PhpType;

builtin! {
    contract: "popen",
    check: check,
    semantics: crate::semantics::host_only_runtime_fn_semantics(
        elephc_ir::RuntimeFnId::Popen,
    ),
}

/// Returns `Union(stream_resource, Bool)` for the pipe open result.
///
/// The arguments are command and mode strings, not stream resources; no resource
/// validation is performed here. The common registry path pre-infers the arguments.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    crate::spec::reject_if_process_spawn_forbidden(cx)?;
    Ok(cx.checker.normalize_union_type(vec![
        PhpType::stream_resource(),
        PhpType::Bool,
    ]))
}
