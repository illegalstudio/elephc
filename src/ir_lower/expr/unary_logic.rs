//! Purpose:
//! Unary, truthiness, throw, print, and logical-expression lowering.
//!
//! Called from:
//! - `crate::ir_lower::expr`.
//!
//! Key details:
//! - Preserves source-order evaluation, EIR typing, effects, and ownership contracts.

use super::*;

/// Preserves scalar unary results and PHP's overflow promotion through boxed storage.
pub(super) fn lower_numeric_unary(
    ctx: &mut LoweringContext<'_, '_>, inner: &Expr,
    operator: elephc_semantics::numeric_unary::NumericUnaryOp, expr: &Expr,
) -> LoweredValue {
    use elephc_semantics::numeric_unary::NumericUnaryOp;
    let value = lower_expr(ctx, inner);
    let ty = ctx.builder.value_php_type(value.value);
    let negate = operator == NumericUnaryOp::Negate;
    let number_class = negate && crate::types::object_operators::binary_plan_with_classes(
        &BinOp::Mul, &PhpType::Int, &ty, ctx.classes,
    ).is_some_and(|plan| plan.class.operators.is_some_and(|operators|
        operators.arithmetic_result == elephc_builtin_contract::ObjectArithmeticResult::Number));
    if number_class || crate::types::object_operators::operator_class(&ty).is_some() {
        let factor = lower_int_literal(ctx, if number_class { -1 } else { 0 }, expr);
        let operation = if number_class { BinOp::Mul } else if negate { BinOp::Sub } else { BinOp::Add };
        if let Some(result) = object_operators::lower_object_binary_values(ctx, factor, &operation, value, expr) { return result; }
    }
    let scalar_representation = matches!((value.ir_type, &ty), (IrType::I64, PhpType::Int) | (IrType::F64, PhpType::Float));
    if scalar_representation {
        crate::ir_lower::numeric_domains::unary(ctx, value, elephc_semantics::numeric_domains::NumericOperator::Unary, expr.span);
        if !negate { return value; }
        if value.ir_type == IrType::F64 {
            return ctx.emit_value(Op::FNeg, vec![value.value], None, PhpType::Float, Op::FNeg.default_effects(), Some(expr.span));
        }
        if value.ir_type == IrType::I64 {
            if crate::semantics::numeric::operation_policy(ctx.semantic_profile, ctx.source_mode).checked_overflow() {
                return crate::ir_lower::checked_arithmetic::negate(ctx, value, expr.span);
            }
            if negation_cannot_overflow(inner) {
                return ctx.emit_value(Op::INeg, vec![value.value], None, PhpType::Int, Op::INeg.default_effects(), Some(expr.span));
            }
            return lower_checked_int_negation(ctx, value, expr);
        }
    }
    let zero = lower_int_literal(ctx, 0, expr);
    let scalar = |ctx: &mut LoweringContext<'_, '_>| {
        object_operators::lower_with_borrowed_operands(
            ctx, zero, value, expr.span,
            |ctx, _, borrowed| lower_boxed_numeric_unary(ctx, borrowed, operator, expr.span),
        )
    };
    let native = if negate { object_operators::lower_dynamic_object_negate(ctx, zero, value, expr, scalar) }
        else { object_operators::lower_dynamic_object_plus(ctx, zero, value, expr, scalar) };
    native.unwrap_or_else(|| lower_boxed_numeric_unary(ctx, value, operator, expr.span))
}

/// Guards the original kind, roots both storage forms and transfers one exact numeric result owner.
fn lower_boxed_numeric_unary(
    ctx: &mut LoweringContext<'_, '_>, input: LoweredValue,
    operator: elephc_semantics::numeric_unary::NumericUnaryOp, span: Span,
) -> LoweredValue {
    crate::ir_lower::numeric_domains::unary(ctx, input, elephc_semantics::numeric_domains::NumericOperator::Unary, span);
    let original = pin_in_flight_owners(ctx, &[input.value], span);
    let operand = crate::ir_lower::numeric_operands::box_value(ctx, input, span);
    let boxed = if operand.value != input.value { pin_in_flight_owners(ctx, &[operand.value], span) } else { Vec::new() };
    let policy = crate::semantics::numeric::operation_policy(ctx.semantic_profile, ctx.source_mode);
    let result = ctx.emit_owned_value(Op::RuntimeCall, vec![operand.value],
        Some(Immediate::RuntimeCall(crate::ir::RuntimeCallTarget::NumericUnary { operator, policy })),
        PhpType::Mixed, Effects::all(), Some(span));
    unpin_in_flight_owners(ctx, boxed, span);
    if operand.value != input.value { release_binary_operand_temporary(ctx, operand, span); }
    unpin_in_flight_owners(ctx, original, span);
    release_binary_operand_temporary(ctx, input, span);
    result
}

/// Returns whether negating `operand` always yields an `int`: an integer literal other than
/// `PHP_INT_MIN`. The checker types every other int negation `mixed` for that overflow.
fn negation_cannot_overflow(operand: &Expr) -> bool {
    matches!(operand.kind, ExprKind::IntLiteral(value) if value != i64::MIN)
}

/// Negates an `i64` as PHP does, `0 - value`: `-PHP_INT_MIN` promotes to the float `2^63`
/// instead of wrapping back to `PHP_INT_MIN`, so a declared `int` local or `array<int>`
/// element that stores the result can refuse it. It is the checked subtraction `0 - $x`
/// lowers to, so the checked-integer passes narrow and fuse it the same way.
fn lower_checked_int_negation(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    expr: &Expr,
) -> LoweredValue {
    let zero = lower_int_literal(ctx, 0, expr);
    ctx.emit_value(
        Op::ICheckedSub,
        vec![zero.value, value.value],
        None,
        PhpType::Mixed,
        Op::ICheckedSub.default_effects(),
        Some(expr.span),
    )
}

/// Returns the PHP type `lower_int_unary` stamps for `~` and the other integer unaries.
///
/// An `i64` or tagged scalar is `int`. A float or any other operand is the mixed runtime
/// call, not an int: `~` does not coerce the way `%` and the bitwise binaries do.
pub(super) fn int_unary_result_type(ir_type: IrType) -> PhpType {
    if ir_type == IrType::I64 || ir_type == IrType::TaggedScalar {
        PhpType::Int
    } else {
        PhpType::Mixed
    }
}

/// Lowers an integer unary operation.
pub(super) fn lower_int_unary(ctx: &mut LoweringContext<'_, '_>, inner: &Expr, op: Op, expr: &Expr) -> LoweredValue {
    let value = lower_expr(ctx, inner);
    if op == Op::IBitNot {
        if let Some(result) = crate::ir_lower::string_bitwise::lower_not(ctx, value, expr) {
            return result;
        }
        if let Some(result) = object_operators::lower_object_bitnot(ctx, value, expr) {
            return result;
        }
    }
    if matches!(value.ir_type, IrType::I64 | IrType::TaggedScalar) {
        crate::ir_lower::numeric_domains::unary(ctx, value, elephc_semantics::numeric_domains::NumericOperator::BitNot, expr.span);
    }
    let result_ty = int_unary_result_type(value.ir_type);
    if value.ir_type == IrType::I64 {
        ctx.emit_value(op, vec![value.value], None, result_ty, op.default_effects(), Some(expr.span))
    } else if value.ir_type == IrType::TaggedScalar {
        let narrowed = lower_tagged_scalar_to_int(ctx, value, Some(expr.span));
        ctx.emit_value(op, vec![narrowed.value], None, result_ty, op.default_effects(), Some(expr.span))
    } else {
        lower_boxed_bitnot(ctx, value, Some(expr.span))
    }
}

/// Computes scalar boxed bit-not after native handlers, retaining all exceptional operand owners.
pub(super) fn lower_boxed_bitnot(ctx: &mut LoweringContext<'_, '_>, input: LoweredValue, span: Option<Span>) -> LoweredValue {
    let at = span.unwrap_or_else(Span::dummy);
    crate::ir_lower::numeric_domains::unary(ctx, input, elephc_semantics::numeric_domains::NumericOperator::BitNot, at);
    let originals = pin_in_flight_owners(ctx, &[input.value], at);
    let operand = crate::ir_lower::numeric_operands::box_value(ctx, input, at);
    let pins = if operand.value != input.value { pin_in_flight_owners(ctx, &[operand.value], at) } else { Vec::new() };
    let result = ctx.emit_owned_value(Op::RuntimeCall, vec![operand.value],
        Some(Immediate::RuntimeCall(crate::ir::RuntimeCallTarget::MixedBitNot)), PhpType::Mixed,
        Effects::all(), span);
    unpin_in_flight_owners(ctx, pins, at);
    if operand.value != input.value { release_binary_operand_temporary(ctx, operand, at); }
    unpin_in_flight_owners(ctx, originals, at);
    release_binary_operand_temporary(ctx, input, at);
    result
}

/// Lowers a tagged scalar into PHP int semantics, coercing null to zero.
pub(super) fn lower_tagged_scalar_to_int(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    span: Option<Span>,
) -> LoweredValue {
    ctx.emit_value(
        Op::Cast,
        vec![value.value],
        Some(Immediate::CastTarget(IrType::I64)),
        PhpType::Int,
        Op::Cast.default_effects(),
        span,
    )
}

/// Lowers logical negation.
pub(super) fn lower_not(ctx: &mut LoweringContext<'_, '_>, inner: &Expr, expr: &Expr) -> LoweredValue {
    let value = lower_expr(ctx, inner);
    let value = ctx.condition_truthy_consuming(value, Some(expr.span));
    let zero = lower_int_literal(ctx, 0, expr);
    ctx.emit_value(
        Op::ICmp,
        vec![value.value, zero.value],
        Some(Immediate::CmpPredicate(CmpPredicate::Eq)),
        PhpType::Bool,
        Op::ICmp.default_effects(),
        Some(expr.span),
    )
}

/// Lowers throw used as an expression and returns a boxed placeholder for unreachable consumers.
pub(super) fn lower_throw_expr(ctx: &mut LoweringContext<'_, '_>, inner: &Expr, expr: &Expr) -> LoweredValue {
    let value = lower_expr(ctx, inner);
    // Match statement-form `throw`: transfer owning temps, but retain loads that
    // leave a local slot as owner (e.g. `true ? throw $e : 0` after a catch bind).
    let transferable = ctx.value_is_owning_temporary(value)
        && !ctx.value_is_owned_unboxed_local_load(value.value);
    let value = if transferable {
        value
    } else {
        crate::ir_lower::ownership::acquire_if_refcounted(ctx, value, Some(inner.span))
    };
    ctx.emit_void(
        Op::ThrowException,
        vec![value.value],
        None,
        Op::ThrowException.default_effects(),
        Some(expr.span),
    );
    lower_boxed_null(ctx, expr)
}

/// Lowers an error-suppressed expression.
pub(super) fn lower_error_suppress(ctx: &mut LoweringContext<'_, '_>, inner: &Expr, expr: &Expr) -> LoweredValue {
    ctx.emit_void(Op::ErrorSuppressBegin, Vec::new(), None, Op::ErrorSuppressBegin.default_effects(), Some(expr.span));
    let value = lower_expr(ctx, inner);
    ctx.emit_void(Op::ErrorSuppressEnd, Vec::new(), None, Op::ErrorSuppressEnd.default_effects(), Some(expr.span));
    value
}

/// Lowers `print`.
pub(super) fn lower_print(ctx: &mut LoweringContext<'_, '_>, inner: &Expr, expr: &Expr) -> LoweredValue {
    let value = lower_expr(ctx, inner);
    let value = super::string_contracts::formatting(ctx, value, inner.span);
    ctx.emit_void(Op::PrintValue, vec![value.value], None, Op::PrintValue.default_effects(), Some(expr.span));
    if ctx.value_needs_release_after_use(value) {
        crate::ir_lower::ownership::release_if_owned(ctx, value, Some(inner.span));
    }
    lower_int_literal(ctx, 1, expr)
}

/// Lowers short-circuiting logical `&&` and `||`.
pub(super) fn lower_logical_binary(
    ctx: &mut LoweringContext<'_, '_>,
    left: &Expr,
    op: &BinOp,
    right: &Expr,
    expr: &Expr,
) -> LoweredValue {
    let lhs = lower_expr(ctx, left);
    let lhs = ctx.condition_truthy_consuming(lhs, Some(left.span));
    let temp_name = ctx.declare_hidden_temp(PhpType::Bool);
    let rhs_block = ctx.builder.create_named_block("logical.rhs", Vec::new());
    let const_block = ctx.builder.create_named_block("logical.const", Vec::new());
    let merge = ctx.builder.create_named_block("logical.merge", Vec::new());
    let (then_target, else_target) = match op {
        BinOp::And => (rhs_block, const_block),
        BinOp::Or => (const_block, rhs_block),
        _ => unreachable!("only short-circuit logical operators reach this lowering"),
    };
    ctx.builder.terminate(Terminator::CondBr {
        cond: lhs.value,
        then_target,
        then_args: Vec::new(),
        else_target,
        else_args: Vec::new(),
    });

    // Only one path evaluates the right operand, so an assignment inside it must not leak into
    // the facts after the merge as though it always ran.
    let mut join = crate::ir_lower::stmt::ExprBranchJoin::at_split(ctx);

    ctx.builder.position_at_end(rhs_block);
    join.enter_arm(ctx);
    let rhs = lower_expr(ctx, right);
    let rhs = ctx.condition_truthy_consuming(rhs, Some(right.span));
    store_value_into_temp(ctx, &temp_name, PhpType::Bool, rhs, expr.span);
    join.leave_arm(ctx);

    ctx.builder.position_at_end(const_block);
    join.enter_arm(ctx);
    let const_value = emit_bool_literal(ctx, matches!(op, BinOp::Or), Some(expr.span));
    store_value_into_temp(ctx, &temp_name, PhpType::Bool, const_value, expr.span);
    join.leave_arm(ctx);

    join.finish(ctx, merge, expr.span);
    take_owned_temp(ctx, &temp_name, expr.span)
}

/// Lowers eager PHP logical `xor`, preserving native boolean handlers and operand owners.
pub(super) fn lower_logical_xor(
    ctx: &mut LoweringContext<'_, '_>,
    left: &Expr,
    right: &Expr,
    expr: &Expr,
) -> LoweredValue {
    let native_boolean = ctx.classes.keys().any(|name|
        elephc_builtin_contract::lookup_class(name)
            .and_then(|class| class.operators).and_then(|operators| operators.boolean).is_some());
    let (lhs, rhs) = if native_boolean || ctx.semantic_profile.contains(elephc_semantics::StrictFeature::Bools) {
        // XOR evaluates both operands before either native conversion can throw.
        let lhs = lower_expr(ctx, left);
        let (lhs, left_pins) = object_operators::capture_left_operand(ctx, lhs, right, left.span);
        let rhs = lower_expr(ctx, right);
        let (rhs, right_pins) = object_operators::capture_left_operand(ctx, rhs, expr, right.span);
        let left_input = LoweredValue {
            value: pinned_transfer_owner(ctx, &left_pins, left.span).unwrap_or(lhs.value),
            ..lhs
        };
        let right_input = LoweredValue {
            value: pinned_transfer_owner(ctx, &right_pins, right.span).unwrap_or(rhs.value),
            ..rhs
        };
        let lhs = ctx.condition_truthy(left_input, Some(left.span));
        let lhs = lower_truthy_bool(ctx, lhs, Some(left.span));
        let rhs = ctx.condition_truthy(right_input, Some(right.span));
        let rhs = lower_truthy_bool(ctx, rhs, Some(right.span));
        release_pinned_in_flight_owners(ctx, right_pins, right.span);
        release_pinned_in_flight_owners(ctx, left_pins, left.span);
        (lhs, rhs)
    } else {
        let lhs = lower_expr(ctx, left);
        let lhs = lower_truthy_bool(ctx, lhs, Some(left.span));
        let rhs = lower_expr(ctx, right);
        let rhs = lower_truthy_bool(ctx, rhs, Some(right.span));
        (lhs, rhs)
    };
    ctx.emit_value(
        Op::ICmp,
        vec![lhs.value, rhs.value],
        Some(Immediate::CmpPredicate(CmpPredicate::Ne)),
        PhpType::Bool,
        Op::ICmp.default_effects(),
        Some(expr.span),
    )
}

/// Converts a lowered PHP value into a canonical boolean and releases an owned input.
pub(crate) fn lower_truthy_bool(
    ctx: &mut LoweringContext<'_, '_>,
    input: LoweredValue,
    span: Option<crate::span::Span>,
) -> LoweredValue {
    let owns_input = ctx.value_is_owning_temporary(input);
    let result = match ctx.builder.value_php_type(input.value).codegen_repr() {
        PhpType::Bool => input,
        PhpType::Int => {
            let zero = ctx
                .builder
                .emit_with_effects(
                    Op::ConstI64,
                    Vec::new(),
                    Some(Immediate::I64(0)),
                    IrType::I64,
                    PhpType::Int,
                    Ownership::NonHeap,
                    Op::ConstI64.default_effects(),
                    span,
                )
                .expect("const_i64 produces a value");
            ctx.emit_value(
                Op::ICmp,
                vec![input.value, zero],
                Some(Immediate::CmpPredicate(CmpPredicate::Ne)),
                PhpType::Bool,
                Op::ICmp.default_effects(),
                span,
            )
        }
        PhpType::Void | PhpType::Never => emit_bool_literal(ctx, false, span),
        _ => ctx.emit_value(
            Op::IsTruthy,
            vec![input.value],
            None,
            PhpType::Bool,
            Op::IsTruthy.default_effects(),
            span,
        ),
    };
    if owns_input && result.value != input.value {
        crate::ir_lower::ownership::release_if_owned(ctx, input, span);
    }
    result
}

