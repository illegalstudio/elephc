//! Purpose:
//! Home of the PHP `define` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - `check` validates that the first argument is a string literal and registers the
//!   constant's type in `checker.constants()` as a compile-time side effect.
//! - The hook calls `infer_type` on the value argument to obtain its type for registration.

use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_chopper::syntax::parser::ast::ExprKind;
use elephc_core::value_model::PhpType;

builtin! {
    contract: "define",
    check: check,
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::Define,
    ),
}

/// Validates that the first argument is a string literal and registers the constant.
///
/// Checks that `constant_name` is a `StringLiteral` expression (AOT requirement);
/// infers the type of `value`; and registers the constant's name→type mapping in
/// `checker.constants()` so that subsequent `defined()` and `constant()` calls see it.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    let name_str = match &cx.args[0].kind {
        ExprKind::StringLiteral(s) => s.clone(),
        _ => {
            return Err(CompileError::new(
                cx.span,
                "define() first argument must be a string literal",
            ));
        }
    };
    let ty = cx.checker.infer_type(&cx.args[1], cx.env)?;
    cx.checker.constants_mut().entry(name_str).or_insert(ty);
    Ok(PhpType::Bool)
}
