//! Purpose:
//! Home of the PHP `range` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::builtins::registry`.
//!
//! Key details:
//! - PHP's signature is `range($start, $end, int|float $step = 1)`; `step` works positionally and
//!   as a named argument.
//! - `check` infers every argument and always returns `Array(Int)`: the supported endpoints and
//!   step are integers, so the produced range is an indexed integer array.
//! - The three `ValueError`s php-src raises for a bad `$step` (zero, negative on an increasing
//!   range, wider than the spanned interval) are runtime guards emitted by `lower_range`, because
//!   the endpoints and the step can all be runtime values.

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::types::PhpType;

builtin! {
    contract: "range",
    check: check,
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::Range,
    ),
}

/// Infers every argument and returns `Array(Int)`, or a declared PHP array when an operand is
/// only known at run time.
///
/// The registry's `check_arity` handles arity enforcement (2 or 3 arguments). The native walk
/// emits integers, so it answers an indexed integer array. An operand typed `mixed` (a value
/// read from an untyped source) may hold a one-byte string, a float or a numeric string, and
/// php settles the element kind when the call runs; that call answers a declared PHP array and
/// lowers through `crate::array_gradual_prelude`. Checked integer arithmetic infers `mixed`
/// only to allow for overflow, so an arithmetic operand keeps the native walk.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    let mut gradual = false;
    for index in 0..cx.args.len() {
        let ty = cx.checker.infer_type(&cx.args[index], cx.env)?;
        let value = match &cx.args[index].kind {
            crate::parser::ast::ExprKind::NamedArg { value, .. } => value.as_ref(),
            _ => &cx.args[index],
        };
        let arithmetic = matches!(value.kind, crate::parser::ast::ExprKind::BinaryOp { .. });
        gradual |= !arithmetic && matches!(ty, PhpType::Mixed | PhpType::Union(_));
    }
    if gradual {
        return Ok(PhpType::php_array());
    }
    Ok(PhpType::Array(Box::new(PhpType::Int)))
}
