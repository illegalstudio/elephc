//! Purpose:
//! Preserve implicit null from typed array reads at lazy expression merge boundaries and where
//! an expression's consumer can tell null from zero.
//!
//! Called from:
//! - Merge-temp stores and short-ternary value lowering.
//! - Output, concatenation, comparison, call-argument, return and local-store lowering.
//!
//! Key details:
//! - Receiver/index side effects and warnings run once, including under `@`.
//! - Explicit casts and string offsets retain their ordinary conversion rules.
//! - A read ending a `?->` chain is left to the chain lowering, which owns its short-circuit.

use super::*;

/// Lowers an array-read arm without erasing a scalar miss before merge boxing.
pub(super) fn lower_array_value_for_merge(
    ctx: &mut LoweringContext<'_, '_>,
    expr: &Expr,
) -> Option<LoweredValue> {
    if let ExprKind::ErrorSuppress(inner) = &expr.kind {
        // Only intercept suppression around an array read; every other expression keeps
        // the ordinary lowering path, including casts that intentionally consume null.
        let mut read = inner.as_ref();
        while let ExprKind::ErrorSuppress(nested) = &read.kind { read = nested; }
        if !is_split_array_read(read) { return None; }
        ctx.emit_void(Op::ErrorSuppressBegin, Vec::new(), None,
            Op::ErrorSuppressBegin.default_effects(), Some(expr.span));
        let value = lower_array_value_for_merge(ctx, inner).expect("array-read suppression");
        ctx.emit_void(Op::ErrorSuppressEnd, Vec::new(), None,
            Op::ErrorSuppressEnd.default_effects(), Some(expr.span));
        return Some(value);
    }
    if !is_split_array_read(expr) { return None; }
    let ExprKind::ArrayAccess { array, index } = &expr.kind else { return None; };
    let receiver = lower_expr(ctx, array);
    if matches!(receiver.ir_type, IrType::Heap(IrHeapKind::Array | IrHeapKind::Hash))
        && !value_is_nullable(ctx, receiver.value)
    {
        return Some(array_access::lower_array_access_from_value_with_null_preservation(
            ctx, receiver, index, expr, true, true,
        ));
    }
    Some(lower_array_access_from_receiver(ctx, receiver, index, expr, true))
}

/// Lowers an expression whose consumer can tell a missing element's `null` from zero.
///
/// Only a direct read of an `array<float>` or `array<bool>` element changes: it is boxed, because
/// its raw word cannot carry the miss. `crate::types::null_reads` decides which consumers ask.
pub(in crate::ir_lower) fn lower_null_observed_expr(
    ctx: &mut LoweringContext<'_, '_>,
    expr: &Expr,
) -> LoweredValue {
    if !is_split_array_read(crate::types::null_reads::peel_read(expr)) {
        return lower_expr(ctx, expr);
    }
    ctx.request_null_observed_array_read();
    let value = lower_expr(ctx, expr);
    ctx.take_missing_element_read();
    value
}

/// Lowers an operand of an operation, boxing a missing element read only when `observed`.
pub(in crate::ir_lower) fn lower_expr_observing_null(
    ctx: &mut LoweringContext<'_, '_>,
    expr: &Expr,
    observed: bool,
) -> LoweredValue {
    if observed { lower_null_observed_expr(ctx, expr) } else { lower_expr(ctx, expr) }
}

/// Lowers a value whose destination takes any type: an array element or an undeclared return.
///
/// A scalar element read under `@` is boxed so that a miss stays `null` there. Without the `@`
/// the read keeps its element type, so a loop that copies numbers between arrays stays unboxed.
pub(in crate::ir_lower) fn lower_stored_element(
    ctx: &mut LoweringContext<'_, '_>,
    expr: &Expr,
) -> LoweredValue {
    if crate::types::null_reads::is_suppressed_element_read(expr) {
        lower_boxed_element_read(ctx, expr)
    } else {
        lower_expr(ctx, expr)
    }
}

/// Lowers one array literal item for slots of type `storage`.
///
/// A literal built from element reads already has `mixed` slots, so boxing the read itself costs
/// nothing more than boxing its result and keeps a miss as `null`.
pub(super) fn lower_literal_item(
    ctx: &mut LoweringContext<'_, '_>,
    item: &Expr,
    storage: Option<&PhpType>,
) -> LoweredValue {
    if storage.is_some_and(|storage| storage.codegen_repr() == PhpType::Mixed) {
        lower_boxed_element_read(ctx, item)
    } else {
        lower_expr(ctx, item)
    }
}

/// Lowers `expr`, boxing it when it is a direct read of a scalar element that may be missing.
fn lower_boxed_element_read(ctx: &mut LoweringContext<'_, '_>, expr: &Expr) -> LoweredValue {
    if !is_split_array_read(crate::types::null_reads::peel_read(expr)) {
        return lower_expr(ctx, expr);
    }
    ctx.request_stored_array_read();
    let value = lower_expr(ctx, expr);
    ctx.take_missing_element_read();
    value
}

/// Lowers an arithmetic operand. `other` is the operand beside it, or `None` for a negation.
///
/// PHP adds a missing element as the int 0, so `@$floats[7] + 1` is an int. Only a read under `@`
/// is boxed for that, and not beside a float, where the result is the same float either way.
pub(super) fn lower_arithmetic_operand(
    ctx: &mut LoweringContext<'_, '_>,
    operand: &Expr,
    other: Option<&Expr>,
) -> LoweredValue {
    let beside_float = |ctx: &LoweringContext<'_, '_>, other: &Expr| {
        !crate::types::null_reads::is_suppressed_element_read(other)
            && strip_void_from_union(materialized_expr_type_for_merge(ctx, other)) == PhpType::Float
    };
    let observed = crate::types::null_reads::is_suppressed_element_read(operand)
        && other.is_none_or(|other| !beside_float(ctx, other));
    lower_expr_observing_null(ctx, operand, observed)
}

/// Returns true for an array read whose receiver this module may lower on its own.
///
/// A read ending a `?->` chain (`$o?->items[0]`) is excluded: the chain lowers as one unit,
/// and splitting its last index off would index the boxed chain result (a boxed buffer reads
/// back null) and evaluate the index even when PHP short-circuits the whole chain.
fn is_split_array_read(expr: &Expr) -> bool {
    matches!(expr.kind, ExprKind::ArrayAccess { .. })
        && super::nullsafe_chain::result_storage_type(expr).is_none()
}
