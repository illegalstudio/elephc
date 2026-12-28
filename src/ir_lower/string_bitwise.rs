//! Purpose:
//! Lowers PHP's `&`, `|` and `^` on operands that are or may be strings, and `~` on a string.
//!
//! Called from:
//! - `crate::ir_lower::expr::numeric_binary` and `crate::ir_lower::expr::unary_logic`.
//!
//! Key details:
//! - Two known strings call the operator's byte-wise routine (`__rt_str_bit_*`) directly.
//! - Operands that only may be strings are boxed for `__rt_mixed_bitwise`, which reads both tags at
//!   run time. `crate::types::bitwise` decides which pairs need that, for the checker as well.
//! - In a program whose classes convert natively to an integer (SimpleXML), the tags are tested
//!   here instead, so an object still reaches its own conversion.

use crate::ir::{BitwiseOperator, Effects, Immediate, IrHeapKind, IrType, Op, PhpTypePredicate, RuntimeCallTarget, Terminator};
use crate::ir_lower::context::{LoweredValue, LoweringContext};
use crate::parser::ast::{BinOp, Expr};
use crate::types::PhpType;

/// Maps the operators with a byte-wise string form.
fn operator(op: &BinOp) -> Option<BitwiseOperator> {
    match op {
        BinOp::BitAnd => Some(BitwiseOperator::And),
        BinOp::BitOr => Some(BitwiseOperator::Or),
        BinOp::BitXor => Some(BitwiseOperator::Xor),
        _ => None,
    }
}

/// Calls the byte-wise routine when both operands lowered as strings.
pub(in crate::ir_lower) fn lower_binary(
    ctx: &mut LoweringContext<'_, '_>, lhs: LoweredValue, op: &BinOp, rhs: LoweredValue, expr: &Expr,
) -> Option<LoweredValue> {
    if lhs.ir_type != IrType::Str || rhs.ir_type != IrType::Str {
        return None;
    }
    let target = RuntimeCallTarget::StringBitwise(operator(op)?);
    Some(call(ctx, target, PhpType::Str, &[lhs, rhs], &[lhs, rhs], expr))
}

/// Calls the byte-wise `~` routine when the operand lowered as a string.
pub(in crate::ir_lower) fn lower_not(
    ctx: &mut LoweringContext<'_, '_>, value: LoweredValue, expr: &Expr,
) -> Option<LoweredValue> {
    if value.ir_type != IrType::Str {
        return None;
    }
    Some(call(ctx, RuntimeCallTarget::StringBitNot, PhpType::Str, &[value], &[value], expr))
}

/// Lowers a pair whose string or integer form is only known at run time.
///
/// `native_cast` says an operand may be an object with its own integer conversion, and `integer`
/// lowers the integer form, consuming both operands.
pub(in crate::ir_lower) fn lower_dynamic(
    ctx: &mut LoweringContext<'_, '_>, lhs: LoweredValue, op: &BinOp, rhs: LoweredValue,
    (left, right, expr): (&Expr, &Expr, &Expr), native_cast: bool,
    integer: impl FnOnce(&mut LoweringContext<'_, '_>) -> LoweredValue,
) -> Option<LoweredValue> {
    let target = RuntimeCallTarget::MixedBitwise(operator(op)?);
    let left_ty = ctx.builder.value_php_type(lhs.value);
    let right_ty = ctx.builder.value_php_type(rhs.value);
    crate::types::bitwise::string_result_type(left, &left_ty, right, &right_ty)?;
    if !native_cast {
        return Some(lower_boxed(ctx, target, lhs, rhs, expr));
    }
    let span = expr.span;
    let mut strings: Option<LoweredValue> = None;
    for operand in [lhs, rhs] {
        if operand.ir_type == IrType::Str { continue; }
        let is_string = ctx.emit_value(Op::TypePredicate, vec![operand.value],
            Some(Immediate::TypePredicate(PhpTypePredicate::String)), PhpType::Bool,
            Op::TypePredicate.default_effects(), Some(span));
        strings = Some(match strings {
            None => is_string,
            Some(other) => ctx.emit_value(Op::IBitAnd, vec![other.value, is_string.value], None,
                PhpType::Bool, Op::IBitAnd.default_effects(), Some(span)),
        });
    }
    let strings = strings?;
    let temp = ctx.declare_owned_hidden_temp(PhpType::Mixed);
    let initialized = ctx.initialized_slots_snapshot();
    let string_block = ctx.builder.create_named_block("bitwise.string", vec![]);
    let integer_block = ctx.builder.create_named_block("bitwise.integer", vec![]);
    let merge = ctx.builder.create_named_block("bitwise.merge", vec![]);
    ctx.builder.terminate(Terminator::CondBr { cond: strings.value,
        then_target: string_block, then_args: vec![], else_target: integer_block, else_args: vec![] });
    ctx.builder.position_at_end(string_block);
    let value = lower_boxed(ctx, target, lhs, rhs, expr);
    super::expr::store_value_into_temp(ctx, &temp, PhpType::Mixed, value, span);
    super::expr::branch_to(ctx, merge);
    let string_initialized = ctx.initialized_slots_snapshot();
    ctx.builder.position_at_end(integer_block);
    ctx.restore_initialized_slots(initialized.clone());
    let value = integer(ctx);
    super::expr::store_value_into_temp(ctx, &temp, PhpType::Mixed, value, span);
    super::expr::branch_to(ctx, merge);
    let integer_initialized = ctx.initialized_slots_snapshot();
    ctx.builder.position_at_end(merge);
    ctx.restore_initialized_slots(super::expr::merge_initialized_slots_for_expr(&initialized,
        string_initialized, true, integer_initialized, true));
    Some(super::expr::take_owned_temp(ctx, &temp, span))
}

/// Boxes what is not boxed yet and calls the run-time dispatch.
fn lower_boxed(
    ctx: &mut LoweringContext<'_, '_>, target: RuntimeCallTarget, lhs: LoweredValue, rhs: LoweredValue,
    expr: &Expr,
) -> LoweredValue {
    let mut consumed = Vec::new();
    let operands = [lhs, rhs].map(|value| {
        if value.ir_type == IrType::Heap(IrHeapKind::Mixed) { return value; }
        let boxed = ctx.emit_value(Op::MixedBox, vec![value.value], None, PhpType::Mixed,
            Op::MixedBox.default_effects(), Some(expr.span));
        consumed.push(boxed);
        boxed
    });
    consumed.extend([lhs, rhs]);
    call(ctx, target, PhpType::Mixed, &operands, &consumed, expr)
}

/// Emits the runtime call, then retires the operand temporaries it borrowed.
///
/// An integer conversion can run a user error handler that throws, so the boxed form keeps its
/// operands published for the unwinder. The string routines never run user code.
fn call(
    ctx: &mut LoweringContext<'_, '_>, target: RuntimeCallTarget, result: PhpType,
    operands: &[LoweredValue], consumed: &[LoweredValue], expr: &Expr,
) -> LoweredValue {
    let values = operands.iter().map(|operand| operand.value).collect::<Vec<_>>();
    let boxed = result == PhpType::Mixed;
    let pins = if boxed {
        let mut live = consumed.iter().map(|value| value.value).collect::<Vec<_>>();
        live.dedup();
        super::expr::pin_in_flight_owners(ctx, &live, expr.span)
    } else {
        Vec::new()
    };
    let effects = if boxed { Effects::all() } else { Op::StrConcat.default_effects() };
    let result = ctx.emit_owned_value(Op::RuntimeCall, values, Some(Immediate::RuntimeCall(target)),
        result, effects, Some(expr.span));
    super::expr::unpin_in_flight_owners(ctx, pins, expr.span);
    let mut released = Vec::new();
    for operand in consumed {
        if released.contains(&operand.value) { continue; }
        released.push(operand.value);
        super::expr::release_binary_operand_temporary(ctx, *operand, expr.span);
    }
    result
}
