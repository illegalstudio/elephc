//! Purpose:
//! Home of the PHP `fseek` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - `check` calls `ensure_stream_resource` on the stream argument for validation and
//!   returns `Int`, matching PHP's `0` success / `-1` failure contract. Arguments are
//!   pre-inferred by the registry before the hook runs.

use crate::semantics::{
    runtime_fn_semantics, BuiltinResultType, BuiltinSemanticInput, BuiltinSemantics,
};
use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_core::value_model::PhpType;

builtin! {
    contract: "fseek",
    check: check,
    semantics: fseek_semantics(),
}

/// Builds semantics whose EIR result matches the backend's integer status sentinel.
const fn fseek_semantics() -> BuiltinSemantics {
    let mut semantics = runtime_fn_semantics(elephc_ir::RuntimeFnId::Fseek);
    semantics.result_type = BuiltinResultType::Shared(eir_result_type);
    semantics
}

/// Returns the raw integer success or failure status emitted by the backend.
fn eir_result_type(_input: &BuiltinSemanticInput<'_>) -> PhpType {
    PhpType::Int
}

/// Validates the stream argument and returns `Int` for the seek result.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    crate::checker_builtins::io::common::ensure_stream_resource(
        cx.checker,
        cx.name,
        &cx.args[0],
        cx.env,
    )?;
    Ok(PhpType::Int)
}
