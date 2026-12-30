//! Purpose:
//! Home of the PHP `spl_autoload_extensions` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - A `check` hook is required to validate that the optional argument, when present,
//!   is a string literal or null (the runtime only handles AOT-known extension strings).
//! - Returns the current extension string (`Str`) in all cases.

use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_chopper::syntax::parser::ast::ExprKind;
use elephc_core::value_model::PhpType;

builtin! {
    contract: "spl_autoload_extensions",
    check: check,
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::SplAutoloadExtensions,
    ),
}

/// Validates the optional argument is a string literal or null; returns `Str`.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    if let Some(arg) = cx.args.first() {
        cx.checker.infer_type(arg, cx.env)?;
        if !matches!(arg.kind, ExprKind::StringLiteral(_) | ExprKind::Null) {
            return Err(CompileError::new(
                cx.span,
                "spl_autoload_extensions() argument must be a string literal or null",
            ));
        }
    }
    Ok(PhpType::Str)
}
