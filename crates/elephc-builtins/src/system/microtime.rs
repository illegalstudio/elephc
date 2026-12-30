//! Purpose:
//! Home of the PHP `microtime` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - `check` inspects the literal value of the `as_float` argument to refine the return
//!   type: `true` → `Float`, `false` → `Str`, non-literal → `Union(Str, Float)`.
//!   The registry's common path pre-infers arguments; the hook must not call `infer_type`.

use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_chopper::syntax::parser::ast::ExprKind;
use elephc_core::value_model::PhpType;

builtin! {
    contract: "microtime",
    check: check,
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::Microtime,
    ),
}

/// Refines the return type of `microtime` based on the literal value of `as_float`.
///
/// Returns `Float` when `as_float` is the literal `true`, `Str` when it is the literal
/// `false` or absent, and `Union(Str, Float)` for any non-literal expression.
/// The registry pre-infers arguments, so this hook must not call `infer_type`.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    Ok(match cx.args.first() {
        Some(arg) => match &arg.kind {
            ExprKind::BoolLiteral(true) => PhpType::Float,
            ExprKind::BoolLiteral(false) => PhpType::Str,
            _ => cx.checker.normalize_union_type(vec![PhpType::Str, PhpType::Float]),
        },
        None => PhpType::Str,
    })
}
