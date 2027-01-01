//! Purpose:
//! Home of the PHP `range` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::builtins::registry`.
//!
//! Key details:
//! - PHP's signature is `range($start, $end, int|float $step = 1)`; `step` works positionally and
//!   as a named argument.
//! - Integer bounds use the runtime constructor and give `array<int>`. Any other bound or step
//!   may give floats or characters, which the `BuiltinHelper::Range` helper decides at run time.
//! - The `ValueError`s for a bad integer `$step` are runtime guards emitted by `lower_range`; the
//!   helper raises the ones for floats itself.

use crate::builtins::argument_helpers::{self, BuiltinHelper};
use crate::builtins::semantics::{
    BuiltinLoweringContext, BuiltinLoweringError, BuiltinSemanticInput, LoweredBuiltinValue,
    NormalizedBuiltinCall,
};
use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::ir::{Effects, Op, RuntimeCallTarget, RuntimeFnId};
use crate::parser::ast::{BinOp, Expr, ExprKind};
use crate::types::PhpType;

builtin! {
    contract: "range",
    check: check,
    semantics: argument_helpers::converting_semantics(RuntimeFnId::Range, lower, effects),
}

/// Returns `array<int>` when every bound is an integer, `array<mixed>` otherwise.
///
/// The registry's `check_arity` handles arity enforcement (2 or 3 arguments). A float, a string
/// or a runtime-typed bound decides at run time whether the elements are integers, floats or
/// characters, so those arrays hold boxed elements.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    let mut integers = true;
    for arg in cx.args {
        integers &= is_integer(cx, arg)?;
    }
    Ok(PhpType::Array(Box::new(if integers { PhpType::Int } else { PhpType::Mixed })))
}

/// Returns whether a bound is an integer, counting integer arithmetic as one.
///
/// `$n - 1` is typed `mixed` because it can overflow to a float. Such a float is far past PHP's
/// size limit for an array, so the common `range(0, count($a) - 1)` keeps its integer elements.
fn is_integer(cx: &mut BuiltinCheckCtx, arg: &Expr) -> Result<bool, CompileError> {
    let ty = cx.checker.infer_type(arg, cx.env)?;
    if holds_integer(&ty) {
        return Ok(true);
    }
    match &arg.kind {
        ExprKind::BinaryOp { left, op: BinOp::Add | BinOp::Sub | BinOp::Mul, right } => {
            Ok(is_integer(cx, left)? && is_integer(cx, right)?)
        }
        ExprKind::Negate(inner) => is_integer(cx, inner),
        ExprKind::NamedArg { value, .. } => is_integer(cx, value),
        _ => Ok(false),
    }
}

/// Returns whether a type always holds an integer or a value PHP converts to one silently.
fn holds_integer(ty: &PhpType) -> bool {
    matches!(ty.codegen_repr(), PhpType::Int | PhpType::Bool | PhpType::False)
}

/// Returns `range()`'s effects: those of the runtime constructor on integers, those of a
/// conversion otherwise.
fn effects(input: &BuiltinSemanticInput<'_>) -> Effects {
    argument_helpers::effects(input, RuntimeFnId::Range, holds_integer)
}

/// Builds integer ranges with the runtime constructor and any other range with the helper.
fn lower(
    ctx: &mut dyn BuiltinLoweringContext,
    call: &NormalizedBuiltinCall<'_>,
) -> Result<LoweredBuiltinValue, BuiltinLoweringError> {
    let integers = PhpType::Array(Box::new(PhpType::Int));
    let elements = PhpType::Array(Box::new(PhpType::Mixed));
    let boxed_elements = call.result_type.codegen_repr() == elements;
    let integer_operands =
        call.operands.iter().all(|operand| holds_integer(&ctx.value_php_type(*operand)));
    if integer_operands || !boxed_elements && call.result_type.codegen_repr() == integers
        || !argument_helpers::available(ctx, BuiltinHelper::Range)
    {
        let range = ctx.emit_runtime_call(RuntimeCallTarget::Function(RuntimeFnId::Range),
            call.operands.to_vec(), integers, RuntimeFnId::Range.effects(), Some(call.span));
        if !boxed_elements {
            return Ok(range);
        }
        return Ok(ctx.emit_value(Op::ArrayToMixed, vec![range.value], None, elements,
            Op::ArrayToMixed.default_effects(), Some(call.span)));
    }
    let mut operands = call.operands.to_vec();
    if operands.len() < 3 {
        operands.push(argument_helpers::const_int(ctx, 1, call.span));
    }
    let strict = argument_helpers::const_bool(ctx, crate::source::current_strict_types(), call.span);
    Ok(argument_helpers::call(ctx, BuiltinHelper::Range, &operands, &[strict], elements, call.span))
}
