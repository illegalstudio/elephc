//! Purpose:
//! Static argument-type refusals for builtins whose checker hook or shared validator bypasses
//! the registry's own parameter checks.
//!
//! Called from:
//! - Builtin `check:` hooks (`fgetcsv`, `fputcsv`, `str_getcsv`).
//! - Shared `validate` hooks through `reject_numeric_param_literals()` (`time_nanosleep`,
//!   `time_sleep_until`, `syslog`) and `reject_numeric_param_literals_at()` (`openlog`).
//!
//! Key details:
//! - `reject_numeric_param_literals()` refuses only an array or a non-numeric string literal at
//!   an `int` or `float` parameter, and skips a call with a spread, whose arguments bind at run
//!   time.
//! - Arguments are resolved through the shared call-argument plan, so a named argument and a
//!   positional one reach the same parameter, and a synthesized default is never checked.
//! - Only statically known types are refused; mixed, unions and objects are left to the runtime.

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::parser::ast::{Expr, ExprKind};
use crate::types::PhpType;

/// Refuses a statically-known array at a `string` parameter of a builtin with a checker hook.
///
/// Hooked builtins skip the registry's own pass of [`super::reject_array_at_string_param`], so
/// a hook that otherwise ignores its argument types calls this to give `str_getcsv([1, 2])`
/// php's `TypeError` wording instead of reaching EIR lowering with an array operand.
pub(crate) fn reject_hooked_array_args_at_string_params(
    cx: &mut BuiltinCheckCtx,
) -> Result<(), CompileError> {
    let Some(def) = crate::builtins::registry::lookup(cx.name) else {
        return Ok(());
    };
    let mut arg_types = Vec::with_capacity(cx.args.len());
    for arg in cx.args {
        arg_types.push(cx.checker.infer_type(arg, cx.env)?);
    }
    super::reject_array_at_string_param(cx.name, &def.params, def.variadic.is_some(), cx.args, &arg_types)
}

/// Refuses an argument that php's declared parameter type rejects, for a hooked builtin whose
/// lowering cannot convert it.
///
/// `accepts` decides from the argument expression and its inferred type, so a hook can refuse a
/// literal by its spelling (a non-numeric string at an `int`). A refused argument is named as
/// php names it: `true`/`false`/`null` for those literals, otherwise the scalar or `array` type,
/// so `fputcsv($h, "abc")` reads `fputcsv(): Argument #2 ($fields) must be of type array, string
/// given`. Types with no static name (mixed, unions, objects) are left to the runtime.
pub(crate) fn reject_hooked_arg_type(
    cx: &mut BuiltinCheckCtx,
    index: usize,
    expected: &str,
    accepts: fn(&Expr, &PhpType) -> bool,
) -> Result<(), CompileError> {
    let Some(def) = crate::builtins::registry::lookup(cx.name) else {
        return Ok(());
    };
    let Some((param, _)) = def.params.get(index) else {
        return Ok(());
    };
    let Some(arg) = planned_source_arg(cx, index) else {
        return Ok(());
    };
    let ty = cx.checker.infer_type(&arg, cx.env)?;
    if accepts(&arg, &ty) {
        return Ok(());
    }
    let given = match (&arg.kind, ty.codegen_repr()) {
        (ExprKind::BoolLiteral(true), _) => "true",
        (ExprKind::BoolLiteral(false), _) => "false",
        (ExprKind::Null, _) | (_, PhpType::Void) => "null",
        (_, PhpType::Str) => "string",
        (_, PhpType::Int) => "int",
        (_, PhpType::Float) => "float",
        (_, PhpType::Bool | PhpType::False) => "bool",
        (_, PhpType::Array(_) | PhpType::AssocArray { .. }) => "array",
        _ => return Ok(()),
    };
    Err(CompileError::new(
        arg.span,
        &format!(
            "{}(): Argument #{} (${}) must be of type {}, {} given",
            cx.name,
            index + 1,
            param,
            expected,
            given
        ),
    ))
}

/// Refuses, for a builtin validated by a shared validator, an array or a string literal that is
/// not fully numeric at its leading numeric parameters, which PHP throws `TypeError` for.
///
/// `expected` names each parameter's type (`int`, `float`) in order. The arguments are the
/// planner's normalized arguments, so named arguments already sit at their parameter's index;
/// a call that unpacks a spread is left to the runtime binding, which sees the unpacked values.
/// Other values are bound, converted or refused at run time.
pub(crate) fn reject_numeric_param_literals(
    input: &crate::builtins::semantics::BuiltinSemanticInput<'_>,
    expected: &[&str],
) -> Result<(), CompileError> {
    let params: Vec<(usize, &str)> = expected.iter().copied().enumerate().collect();
    reject_numeric_param_literals_at(input, &params)
}

/// Refuses, like [`reject_numeric_param_literals`], an array or a non-numeric string literal at
/// numeric parameters that do not lead the signature: each entry is a parameter index and its
/// type (`int`, `float`), so `openlog(string $prefix, int $flags, int $facility)` checks only
/// indexes 1 and 2.
pub(crate) fn reject_numeric_param_literals_at(
    input: &crate::builtins::semantics::BuiltinSemanticInput<'_>,
    expected: &[(usize, &str)],
) -> Result<(), CompileError> {
    if input.args.iter().any(|arg| matches!(arg.kind, ExprKind::Spread(_))) {
        return Ok(());
    }
    let Some(def) = crate::builtins::registry::lookup(input.name) else {
        return Ok(());
    };
    for &(index, ty) in expected {
        let (Some(arg), Some(arg_ty), Some((param, _))) =
            (input.args.get(index), input.arg_types.get(index), def.params.get(index))
        else {
            continue;
        };
        let given = if matches!(arg_ty.codegen_repr(), PhpType::Array(_) | PhpType::AssocArray { .. }) {
            "array"
        } else if is_non_numeric_string_literal(arg) {
            "string"
        } else {
            continue;
        };
        return Err(CompileError::new(
            arg.span,
            &format!(
                "{}(): Argument #{} (${}) must be of type {}, {} given",
                input.name,
                index + 1,
                param,
                ty,
                given
            ),
        ));
    }
    Ok(())
}

/// Whether `arg` is a string literal php cannot bind to an `int` parameter: anything but a
/// fully numeric string (`"5x"` included) throws `TypeError`.
pub(crate) fn is_non_numeric_string_literal(arg: &Expr) -> bool {
    matches!(&arg.kind, ExprKind::StringLiteral(text)
        if !crate::numeric_string::scan_numeric_prefix(text).is_some_and(|scan| scan.is_fully_numeric()))
}

/// The expression the call site passed for parameter `index`, through the shared plan.
///
/// A synthesized default and a value still inside a spread are not source arguments.
fn planned_source_arg(cx: &BuiltinCheckCtx, index: usize) -> Option<Expr> {
    let arg = match cx.argument_plan {
        Some(plan) => plan.source_arg_for_param(index)?.clone(),
        None => cx.args.get(index)?.clone(),
    };
    match arg.kind {
        ExprKind::NamedArg { value, .. } => Some(*value),
        ExprKind::Spread(_) => None,
        _ => Some(arg),
    }
}
