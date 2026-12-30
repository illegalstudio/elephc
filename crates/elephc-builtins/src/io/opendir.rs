//! Purpose:
//! Home of the PHP `opendir` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - The contract's `path_arguments` entry makes a NUL byte in the declared path/command arguments throw php's `ValueError`, through the shared registry lowering (`crate::semantics::PathArgument`).
//! - `check` returns `Union(stream_resource, Bool)` to reflect PHP's false-on-failure
//!   pattern. The `directory` argument is a path string, not a resource — it is
//!   pre-inferred by the registry and no resource validation is performed.
//! - `returns: Mixed` is used because the union involves a resource type that the
//!   scalar `returns:` field cannot express.

use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_core::value_model::PhpType;

builtin! {
    contract: "opendir",
    check: check,
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::Opendir,
    ),
}

/// Returns `Union(stream_resource, Bool)` for the directory open result.
///
/// The `directory` argument is a path string, not a stream resource; no resource
/// validation is performed here. The common registry path pre-infers the argument.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    Ok(cx.checker.normalize_union_type(vec![
        PhpType::stream_resource(),
        PhpType::Bool,
    ]))
}
