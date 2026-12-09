//! Purpose:
//! Unary, truthiness, throw, print, and logical-expression lowering.
//!
//! Called from:
//! - `crate::ir_lower::expr`.
//!
//! Key details:
//! - Preserves source-order evaluation, EIR typing, effects, and ownership contracts.

use super::*;

/// Lowers a numeric unary operation.
pub(super) fn lower_numeric_unary(
    ctx: &mut LoweringContext<'_, '_>,
    inner: &Expr,
    int_op: Op,
    float_op: Op,
    expr: &Expr,
) -> LoweredValue {
    // `-$n` on a `BcMath\Number` the checker recorded (see `numeric_binary::lower_binary`).
    if matches!(expr.kind, ExprKind::Negate(_))
        && crate::bcmath_number_prelude::is_operator_site(expr.span)
        && ctx.classes.contains_key(crate::bcmath_number_prelude::NUMBER_CLASS)
    {
        return lower_expr(
            ctx,
            &crate::bcmath_number_prelude::negated_number_expr(inner, expr.span),
        );
    }
    let value = lower_expr(ctx, inner);
    let operand_type = ctx.builder.value_php_type(value.value);
    let number_class = crate::types::object_operators::binary_plan_with_classes(
        &BinOp::Mul, &PhpType::Int, &operand_type, ctx.classes,
    ).is_some_and(|plan| plan.class.operators.is_some_and(|operators|
        operators.arithmetic_result == elephc_builtin_contract::ObjectArithmeticResult::Number));
    if int_op == Op::INeg && (number_class || crate::types::object_operators::operator_class(&operand_type).is_some()) {
        let factor = lower_int_literal(ctx, if number_class { -1 } else { 0 }, expr);
        let operation = if number_class { BinOp::Mul } else { BinOp::Sub };
        if let Some(result) = object_operators::lower_object_binary_values(ctx, factor, &operation, value, expr) {
            return result;
        }
    }
    match value.ir_type {
        IrType::F64 => ctx.emit_value(float_op, vec![value.value], None, PhpType::Float, float_op.default_effects(), Some(expr.span)),
        IrType::I64 => {
            if int_op == Op::INeg && !negation_cannot_overflow(inner) {
                return lower_checked_int_negation(ctx, value, expr);
            }
            ctx.emit_value(int_op, vec![value.value], None, PhpType::Int, int_op.default_effects(), Some(expr.span))
        }
        IrType::TaggedScalar => {
            let narrowed = lower_tagged_scalar_to_int(ctx, value, Some(expr.span));
            if int_op == Op::INeg && !negation_cannot_overflow(inner) {
                return lower_checked_int_negation(ctx, narrowed, expr);
            }
            ctx.emit_value(int_op, vec![narrowed.value], None, PhpType::Int, int_op.default_effects(), Some(expr.span))
        }
        IrType::Str if int_op == Op::INeg => {
            // php evaluates `-$s` as `$s * -1`, which is also what the operand-types error names.
            let factor = lower_int_literal(ctx, -1, expr);
            let result = lower_mixed_numeric_binary(ctx, value, factor, MixedNumericOp::Mul, expr);
            release_binary_operand_temporary(ctx, value, expr.span);
            result
        }
        _ if int_op == Op::INeg => {
            let zero = lower_int_literal(ctx, 0, expr);
            if let Some(result) = object_operators::lower_dynamic_object_negate(
                ctx, zero, value, expr, |ctx| {
                    let result = lower_mixed_numeric_binary(ctx, zero, value, MixedNumericOp::Sub, expr);
                    release_binary_operand_temporary(ctx, value, expr.span);
                    result
                },
            ) {
                return result;
            }
            let result = lower_mixed_numeric_binary(ctx, zero, value, MixedNumericOp::Sub, expr);
            // Mirror the binary mixed-op path: an owning boxed operand (e.g.
            // `-($i * 7 + 1)`, issue #500) must be released once consumed.
            release_binary_operand_temporary(ctx, value, expr.span);
            result
        }
        _ => ctx.emit_value(Op::RuntimeCall, vec![value.value], None, PhpType::Mixed, Effects::all(), Some(expr.span)),
    }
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
    if ir_type == IrType::I64 || ir_type == IrType::TaggedScalar || is_boxed_unary_operand(ir_type) {
        PhpType::Int
    } else {
        PhpType::Mixed
    }
}

/// Whether a `~` operand is a boxed `mixed`/union value, which coerces through PHP's integer
/// path (`~$value` of a `mixed` holding `2` is `-3`) instead of reaching a runtime call that no
/// backend implements. Symfony's `ErrorHandler::setLoggers()` computes `~$type` over a
/// `foreach` key typed `mixed`.
fn is_boxed_unary_operand(ir_type: IrType) -> bool {
    matches!(ir_type, IrType::Heap(IrHeapKind::Mixed | IrHeapKind::Union))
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
    let result_ty = int_unary_result_type(value.ir_type);
    if value.ir_type == IrType::I64 {
        ctx.emit_value(op, vec![value.value], None, result_ty, op.default_effects(), Some(expr.span))
    } else if value.ir_type == IrType::TaggedScalar {
        let narrowed = lower_tagged_scalar_to_int(ctx, value, Some(expr.span));
        ctx.emit_value(op, vec![narrowed.value], None, result_ty, op.default_effects(), Some(expr.span))
    } else if is_boxed_unary_operand(value.ir_type) {
        let narrowed = ctx.emit_value(
            Op::Cast,
            vec![value.value],
            Some(Immediate::CastTarget(IrType::I64)),
            PhpType::Int,
            Op::Cast.default_effects(),
            Some(expr.span),
        );
        let result = ctx.emit_value(op, vec![narrowed.value], None, result_ty, op.default_effects(), Some(expr.span));
        release_binary_operand_temporary(ctx, value, expr.span);
        result
    } else {
        ctx.emit_value(Op::RuntimeCall, vec![value.value], None, result_ty, Effects::all(), Some(expr.span))
    }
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
    if ctx.builder.insertion_block_is_terminated() {
        return value;
    }
    let value = ctx.truthy_consuming(value, Some(expr.span));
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
    // An operand that always throws (a call on a receiver known to be null) ends the block, and
    // the unwinder restores the suppression level on its own: there is nothing left to close.
    if !ctx.builder.insertion_block_is_terminated() {
        ctx.emit_void(Op::ErrorSuppressEnd, Vec::new(), None, Op::ErrorSuppressEnd.default_effects(), Some(expr.span));
    }
    value
}

/// Lowers `print`.
pub(super) fn lower_print(ctx: &mut LoweringContext<'_, '_>, inner: &Expr, expr: &Expr) -> LoweredValue {
    let value = lower_expr(ctx, inner);
    ctx.emit_void(Op::PrintValue, vec![value.value], None, Op::PrintValue.default_effects(), Some(expr.span));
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
    let lhs = ctx.truthy_consuming(lhs, Some(left.span));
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
    // The right operand only runs once the left has decided the value's class: `$r instanceof
    // StreamedResponse && $r->getCallback()` reaches the call having PROVED the receiver. The
    // checker narrows there; without the same narrowing here the lowering still saw the declared
    // class and refused the call as unknown — Symfony's `HttpKernel::handle` is that line.
    //
    // Sound because nothing is reinterpreted: the slot holds the same object pointer either way,
    // and `instanceof` proved which class it is. `Or` reaches its right operand on the FALSE
    // side, so it takes the complementary narrowing.
    let saved_types = ctx.local_types_watch();
    crate::ir_lower::stmt::conditionals::apply_instanceof_branch_narrowing(
        ctx,
        left,
        matches!(op, BinOp::And),
    );
    let rhs = lower_expr(ctx, right);
    let rhs = ctx.truthy_consuming(rhs, Some(right.span));
    store_value_into_temp(ctx, &temp_name, PhpType::Bool, rhs, expr.span);
    join_short_circuit_operand_types(ctx, saved_types);
    join.leave_arm(ctx);

    ctx.builder.position_at_end(const_block);
    join.enter_arm(ctx);
    let const_value = emit_bool_literal(ctx, matches!(op, BinOp::Or), Some(expr.span));
    store_value_into_temp(ctx, &temp_name, PhpType::Bool, const_value, expr.span);
    join.leave_arm(ctx);

    join.finish(ctx, merge, expr.span);
    take_owned_temp(ctx, &temp_name, expr.span)
}

/// Reconciles the local-type facts a short-circuit operand left with the ones that reach the merge.
///
/// The operand is a real branch: `$f & 2 && $v = $c->m()` may skip the store entirely, so neither
/// edge's fact is the merge's. A name the operand only NARROWED (`$r instanceof R && $r->m()`)
/// goes back to what it was, and a name it ASSIGNED takes its frame slot's storage type — the join
/// every store already widened the slot to, and the same contract `join_arm_types` gives an `if`.
///
/// Blanket-restoring both was a silent miscompile: the store below a `foreach ($c->items() as $v)`
/// widened the slot, the restore put the LOOP's element type back as the logical fact, and the
/// `foreach ($v as …)` that follows was lowered as an iteration of that class
/// (`Symfony\Component\VarDumper\Caster\ReflectionCaster::castFunctionAbstract`).
pub(super) fn join_short_circuit_operand_types(
    ctx: &mut LoweringContext<'_, '_>,
    watch: crate::ir_lower::context::LocalTypeWatch,
) {
    // Only the names the operand changed are collected, and found from the writes the watch
    // logged rather than by comparing every local: a body with thousands of locals made every
    // `&&` / `||` a full-table scan, quadratic over a long container factory.
    let changed = ctx.finish_local_types_watch(&watch);
    ctx.restore_local_types(watch.saved);
    for name in changed {
        let Some(slot) = ctx.local_slots.get(&name).copied() else {
            continue;
        };
        let storage = ctx.builder.local_php_type(slot);
        ctx.set_local_type(&name, storage);
    }
}

/// Lowers eager PHP logical `xor`, preserving native boolean handlers and operand owners.
pub(super) fn lower_logical_xor(
    ctx: &mut LoweringContext<'_, '_>,
    left: &Expr,
    right: &Expr,
    expr: &Expr,
) -> LoweredValue {
    let native_boolean = crate::ir_lower::class_scans::contract_classes(ctx).iter().any(|name|
        elephc_builtin_contract::lookup_class(name)
            .and_then(|class| class.operators).and_then(|operators| operators.boolean).is_some());
    let (lhs, rhs) = if native_boolean {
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
        let lhs = ctx.truthy(left_input, Some(left.span));
        let lhs = lower_truthy_bool(ctx, lhs, Some(left.span));
        let rhs = ctx.truthy(right_input, Some(right.span));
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
