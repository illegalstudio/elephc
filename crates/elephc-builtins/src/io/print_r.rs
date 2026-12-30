//! Purpose:
//! Home of the PHP `print_r` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - `check` refines the return type from the literal `$return` flag:
//!   `print_r($v, true)` returns `Str` (the rendered output), `print_r($v)` /
//!   `print_r($v, false)` echo and return `Bool` (true), and a runtime flag returns
//!   `Mixed` (`string|bool`, boxed). The checked call-site result flows through
//!   registry semantics into EIR, and `debug::lower_print_r` follows that type.

use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_chopper::syntax::parser::ast::ExprKind;
use elephc_core::value_model::PhpType;

builtin! {
    contract: "print_r",
    check: check,
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::PrintR,
    ),
}

/// Refines `print_r`'s return type from the `$return` flag: a literal `true` selects
/// return mode (`Str`), a literal `false` (or an omitted flag) keeps PHP's echo mode
/// (`Bool`, always true), and a runtime flag yields boxed `Mixed` (`string|bool`)
/// because the mode is only selected at run time.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    match cx.args.get(1) {
        Some(flag) => match &flag.kind {
            ExprKind::BoolLiteral(true) => Ok(PhpType::Str),
            ExprKind::BoolLiteral(false) => Ok(PhpType::Bool),
            _ => Ok(PhpType::Mixed),
        },
        None => Ok(PhpType::Bool),
    }
}
