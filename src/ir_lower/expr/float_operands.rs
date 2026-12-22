//! Purpose:
//! Decides when a `float` array element read may stay a raw `F64` because float arithmetic
//! consumes it, where PHP's `null` for a missing key and `0.0` give the same result.
//!
//! Called from:
//! - `crate::ir_lower::expr::numeric_binary`, `crate::ir_lower::expr::ternary_cast` and
//!   `array_access::array_access_result_type`.
//!
//! Key details:
//! - A float element read that can miss is otherwise boxed, one allocation per read.
//! - `null` beside a float operand in `+ - * /` is converted to `0.0`, so a raw miss value of
//!   `0.0` is indistinguishable. The missing-key warning is still emitted by the getter.
//! - Two missing reads make `int(0)`, not `float(0.0)`, so a pair of reads stays raw only when
//!   the pair's own result is consumed by float arithmetic.
//! - Comparisons, assignments, calls and returns observe `null`, so they are never marked.

use super::*;

/// Returns whether `op` converts a `null` operand beside a float into `0.0`.
pub(super) fn is_float_arithmetic(op: &BinOp) -> bool {
    matches!(op, BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div)
}

/// Returns whether `expr` reads an element of a statically typed `array<float>`.
fn is_float_element_read(ctx: &LoweringContext<'_, '_>, expr: &Expr) -> bool {
    matches!(expr.kind, ExprKind::ArrayAccess { .. })
        && static_read_type(ctx, expr) == Some(PhpType::Float)
}

/// Returns the element type a chain of reads from a typed local yields, if statically known.
fn static_read_type(ctx: &LoweringContext<'_, '_>, expr: &Expr) -> Option<PhpType> {
    match &expr.kind {
        ExprKind::Variable(name) => ctx.local_types.get(name).cloned(),
        ExprKind::ArrayAccess { array, .. } => match static_read_type(ctx, array)?.codegen_repr() {
            PhpType::Array(element) => Some(element.codegen_repr()),
            _ => None,
        },
        _ => None,
    }
}

/// Returns whether `expr` certainly evaluates to a PHP `float` (never `int` or `null`).
fn is_float_operand(ctx: &LoweringContext<'_, '_>, expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::FloatLiteral(_) => true,
        ExprKind::Negate(inner) => is_float_operand(ctx, inner),
        ExprKind::Variable(name) => ctx.local_types.get(name) == Some(&PhpType::Float),
        ExprKind::Cast { target: CastType::Float, .. } => true,
        ExprKind::BinaryOp { left, op, right } if is_float_arithmetic(op) => {
            let pairs = |float: &Expr, other: &Expr| {
                is_float_operand(ctx, float)
                    && (matches!(other.kind, ExprKind::IntLiteral(_)) || is_float_like(ctx, other))
            };
            pairs(left, right) || pairs(right, left)
        }
        _ => false,
    }
}

/// Returns whether `expr` is a float, a float element read, or arithmetic over only those.
fn is_float_like(ctx: &LoweringContext<'_, '_>, expr: &Expr) -> bool {
    if is_float_operand(ctx, expr) || is_float_element_read(ctx, expr) {
        return true;
    }
    matches!(&expr.kind, ExprKind::BinaryOp { left, op, right }
        if is_float_arithmetic(op) && is_float_like(ctx, left) && is_float_like(ctx, right))
}

/// Lowers `expr`, telling it that float arithmetic consumes its result when `consumed`.
pub(super) fn lower_float_consumed(
    ctx: &mut LoweringContext<'_, '_>,
    expr: &Expr,
    consumed: bool,
) -> LoweredValue {
    let marked = consumed
        && (is_float_element_read(ctx, expr)
            || (matches!(&expr.kind, ExprKind::BinaryOp { .. }) && is_float_like(ctx, expr)));
    let previous = ctx.float_consumed;
    if marked {
        ctx.float_consumed = Some(expr.span);
    }
    let value = lower_expr(ctx, expr);
    ctx.float_consumed = previous;
    value
}

/// Decides, before the left operand is lowered, which operands of `left op right` float
/// arithmetic consumes. The second value marks the right operand when the left is not yet known.
pub(super) fn consumed_operands(
    ctx: &LoweringContext<'_, '_>,
    op: &BinOp,
    left: &Expr,
    right: &Expr,
    expr: &Expr,
) -> (bool, bool) {
    if !is_float_arithmetic(op) {
        return (false, false);
    }
    // Both sides may miss: safe only when this result is itself consumed by float arithmetic.
    if ctx.float_consumed == Some(expr.span)
        && is_float_like(ctx, left)
        && is_float_like(ctx, right)
    {
        return (true, true);
    }
    (is_float_operand(ctx, right), is_float_operand(ctx, left))
}
