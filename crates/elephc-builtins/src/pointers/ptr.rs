//! Purpose:
//! Home of the PHP `ptr` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - `check` validates that the argument is a variable (not an arbitrary expression)
//!   and returns `PhpType::Pointer(None)`.

use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_chopper::syntax::parser::ast::ExprKind;
use elephc_core::value_model::PhpType;

builtin! {
    contract: "ptr",
    check: check,
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::Ptr,
    ),
}

/// Validates that the argument is a variable and returns `PhpType::Pointer(None)`.
///
/// The registry's `check_arity` handles arity enforcement (exactly 1 argument).
/// `ptr()` requires a variable as its argument because taking the address of an
/// arbitrary expression has no well-defined meaning in the pointer model.
pub fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    match &cx.args[0].kind {
        ExprKind::Variable(_) => {
            cx.checker.infer_type(&cx.args[0], cx.env)?;
        }
        _ => {
            return Err(CompileError::new(
                cx.span,
                "ptr() argument must be a variable",
            ));
        }
    }
    Ok(PhpType::Pointer(None))
}
