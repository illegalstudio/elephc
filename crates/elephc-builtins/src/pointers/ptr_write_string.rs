//! Purpose:
//! Home of the PHP `ptr_write_string` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - `check` validates pointer and string arguments and returns `PhpType::Int`
//!   (the number of bytes written).

use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_core::value_model::PhpType;

builtin! {
    contract: "ptr_write_string",
    check: check,
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::PtrWriteString,
    ),
}

/// Validates pointer and string arguments and returns `PhpType::Int`.
///
/// The registry's `check_arity` handles arity enforcement (exactly 2 arguments).
/// Returns the number of bytes written as an integer.
pub fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    let ptr_ty = cx.checker.infer_type(&cx.args[0], cx.env)?;
    cx.checker.ensure_pointer_type(&ptr_ty, cx.span, "ptr_write_string()")?;
    let str_ty = cx.checker.infer_type(&cx.args[1], cx.env)?;
    if str_ty != PhpType::Str {
        return Err(CompileError::new(
            cx.span,
            "ptr_write_string() string argument must be string",
        ));
    }
    Ok(PhpType::Int)
}
