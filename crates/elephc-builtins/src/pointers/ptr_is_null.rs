//! Purpose:
//! Home of the PHP `ptr_is_null` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - `check` validates that the argument is a pointer type and returns `PhpType::Bool`.

use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_core::value_model::PhpType;

builtin! {
    contract: "ptr_is_null",
    check: check,
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::PtrIsNull,
    ),
}

/// Validates that the argument is a pointer type and returns `PhpType::Bool`.
///
/// The registry's `check_arity` handles arity enforcement (exactly 1 argument).
pub fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    let ty = cx.checker.infer_type(&cx.args[0], cx.env)?;
    cx.checker.ensure_pointer_type(&ty, cx.span, "ptr_is_null()")?;
    Ok(PhpType::Bool)
}
