//! Purpose:
//! Home of the PHP `stream_wrapper_register` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - `check` validates that the class argument names a declared class and returns `Bool`.
//! - Arguments are pre-inferred by the registry before the hook runs; the hook does NOT
//!   re-infer them.

use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_core::value_model::PhpType;

builtin! {
    contract: "stream_wrapper_register",
    check: check,
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::StreamWrapperRegister,
    ),
}

/// Validates the class argument names a declared class and returns `Bool`.
///
/// Arguments are pre-inferred by the registry; this hook validates the class
/// registration using the shared `validate_registered_stream_class` helper.
pub fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    crate::io::stream_support::validate_registered_stream_class(
        cx.checker,
        cx.name,
        &cx.args[1],
        cx.span,
    )?;
    Ok(PhpType::Bool)
}
