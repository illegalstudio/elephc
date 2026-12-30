//! Purpose:
//! Home of the PHP `ptr_null` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - `check` takes no arguments and returns `PhpType::Pointer(None)`.

use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_core::value_model::PhpType;

builtin! {
    contract: "ptr_null",
    check: check,
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::PtrNull,
    ),
}

/// Returns `PhpType::Pointer(None)` unconditionally (no arguments to validate).
///
/// The registry's `check_arity` handles arity enforcement (exactly 0 arguments).
fn check(_cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    Ok(PhpType::Pointer(None))
}
