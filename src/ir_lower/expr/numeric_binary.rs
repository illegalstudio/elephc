//! Purpose:
//! Numeric binary operations and PHP array-union type planning.
//!
//! Called from:
//! - `crate::ir_lower::expr`.
//!
//! Key details:
//! - Preserves source-order evaluation, EIR typing, effects, and ownership contracts.
//! - [`numeric_binary_result_type`] is the PHP type each arithmetic branch stamps. Array-literal
//!   `(array)` sources call it so a float `%` is not labeled `float` while the value is an `int`.

use super::*;

/// Returns the PHP type `lower_numeric_binary` stamps for `op`.
///
/// The order is the lowering's order. `**` is mixed when both operands are ints that can
/// overflow, or when either operand is not an int or float, and a float otherwise. `%` and the
/// bitwise operators (`&`, `|`, `^`, `<<`, `>>`) coerce to int and are always `int`, including
/// when an operand is a float. `/` is a float for int and float operands; it is not integer
/// division. `+`, `-`, and `*` of floats are floats. Two ints stay `int` for the overflow-free
/// identities and are boxed otherwise.
///
/// Array union is chosen before this helper, from the already-lowered values. Unary `~` is
/// [`super::unary_logic::int_unary_result_type`]: an int is `int`, and any other operand is the
/// mixed runtime call.
pub(super) fn numeric_binary_result_type(
    op: &BinOp,
    lhs: IrType,
    rhs: IrType,
    fallback: &PhpType,
    identity: bool,
) -> PhpType {
    if matches!(op, BinOp::Pow) {
        if lhs == IrType::I64 && rhs == IrType::I64 && fallback == &PhpType::Mixed {
            return PhpType::Mixed;
        }
        if should_use_mixed_numeric_binop(lhs, rhs) {
            return PhpType::Mixed;
        }
        return PhpType::Float;
    }
    if matches!(op, BinOp::Mod) {
        return PhpType::Int;
    }
    if matches!(
        op,
        BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor | BinOp::ShiftLeft | BinOp::ShiftRight
    ) {
        return PhpType::Int;
    }
    if mixed_numeric_op(op).is_some() && should_use_mixed_numeric_binop(lhs, rhs) {
        return PhpType::Mixed;
    }
    if lhs == IrType::F64 || rhs == IrType::F64 {
        return PhpType::Float;
    }
    if matches!(op, BinOp::Div) && (lhs != IrType::I64 || rhs != IrType::I64) {
        return PhpType::Float;
    }
    if lhs == IrType::I64 && rhs == IrType::I64 {
        if fallback == &PhpType::Mixed
            && matches!(op, BinOp::Add | BinOp::Sub | BinOp::Mul)
            && !identity
        {
            return PhpType::Mixed;
        }
        if matches!(op, BinOp::Div) {
            return PhpType::Float;
        }
        return PhpType::Int;
    }
    if mixed_numeric_op(op).is_some() {
        return PhpType::Mixed;
    }
    fallback.clone()
}

/// Returns whether an integer `+`, `-`, or `*` cannot overflow.
///
/// `x + 0`, `0 + x`, `x - 0`, `x * 0`, `0 * x`, `x * 1`, and `1 * x` stay plain `int`.
/// `lower_numeric_binary` uses the same literals to skip the checked helper.
pub(super) fn numeric_binary_identity(op: &BinOp, left: &Expr, right: &Expr) -> bool {
    let left_zero = matches!(left.kind, ExprKind::IntLiteral(0));
    let right_zero = matches!(right.kind, ExprKind::IntLiteral(0));
    let left_one = matches!(left.kind, ExprKind::IntLiteral(1));
    let right_one = matches!(right.kind, ExprKind::IntLiteral(1));
    match op {
        BinOp::Add => left_zero || right_zero,
        BinOp::Sub => right_zero,
        BinOp::Mul => left_zero || right_zero || left_one || right_one,
        _ => false,
    }
}

/// Lowers a binary operation.
pub(super) fn lower_binary(
    ctx: &mut LoweringContext<'_, '_>,
    left: &Expr,
    op: &BinOp,
    right: &Expr,
    expr: &Expr,
) -> LoweredValue {
    // A `BcMath\Number` overload the checker recorded: lowered as the prelude's helper call.
    if crate::bcmath_number_prelude::is_operator_site(expr.span)
        && ctx.classes.contains_key(crate::bcmath_number_prelude::NUMBER_CLASS)
    {
        if let Some(rewritten) =
            crate::bcmath_number_prelude::overloaded_binary_expr(left, op, right, expr.span)
        {
            return super::lower_expr(ctx, &rewritten);
        }
    }
    match op {
        BinOp::Concat => lower_concat(ctx, left, right, expr),
        BinOp::Eq | BinOp::NotEq | BinOp::StrictEq | BinOp::StrictNotEq
        | BinOp::Lt | BinOp::Gt | BinOp::LtEq | BinOp::GtEq | BinOp::Spaceship => {
            lower_compare(ctx, left, op, right, expr)
        }
        BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod | BinOp::Pow
        | BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor | BinOp::ShiftLeft | BinOp::ShiftRight => {
            lower_numeric_binary(ctx, left, op, right, expr)
        }
        BinOp::And | BinOp::Or => lower_logical_binary(ctx, left, op, right, expr),
        BinOp::NullCoalesce => lower_null_coalesce(ctx, left, right, expr),
        BinOp::Xor => lower_logical_xor(ctx, left, right, expr),
    }
}

/// Lowers an integer or float binary operation.
pub(super) fn lower_numeric_binary(
    ctx: &mut LoweringContext<'_, '_>,
    left: &Expr,
    op: &BinOp,
    right: &Expr,
    expr: &Expr,
) -> LoweredValue {
    let mut lhs = lower_expr(ctx, left);
    if matches!(op, BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor)
        && lhs.ir_type == IrType::Str
    {
        lhs = persist_concat_lhs_if_rhs_can_reset(ctx, lhs, right, expr.span);
    }
    let (lhs, left_pins) = object_operators::capture_left_operand(ctx, lhs, right, left.span);
    let rhs = lower_expr(ctx, right);
    unpin_in_flight_owners(ctx, left_pins, left.span);
    lower_numeric_binary_from_values(ctx, lhs, op, rhs, left, right, expr)
}

/// Applies the ordinary object, dynamic and numeric paths to already evaluated operands.
pub(super) fn lower_numeric_binary_from_values(
    ctx: &mut LoweringContext<'_, '_>, lhs: LoweredValue, op: &BinOp, rhs: LoweredValue,
    left: &Expr, right: &Expr, expr: &Expr,
) -> LoweredValue {
    if let Some(result) = crate::ir_lower::string_bitwise::lower_binary(ctx, lhs, op, rhs, expr) {
        return result;
    }
    if let Some(result) = object_operators::lower_object_binary_values(ctx, lhs, op, rhs, expr) {
        return result;
    }
    if let Some(result) = object_operators::lower_dynamic_object_binary(ctx, lhs, op, rhs, expr, true,
        |ctx| lower_numeric_binary_values(ctx, lhs, op, rhs, left, right, expr)) {
        return result;
    }
    lower_numeric_binary_values(ctx, lhs, op, rhs, left, right, expr)
}

/// Lowers the scalar/array path after an internal object handler has been excluded.
fn lower_numeric_binary_values(
    ctx: &mut LoweringContext<'_, '_>, mut lhs: LoweredValue, op: &BinOp, mut rhs: LoweredValue,
    left: &Expr, right: &Expr, expr: &Expr,
) -> LoweredValue {
    // php's compiler puts the constant operand of `*`, `&`, `|` and `^` second (not of `+`, whose
    // array union is order-sensitive), which decides the operand order an "Unsupported operand
    // types" error names: `1 * "abc"` reports `string * int`. Both operands are already evaluated.
    let is_literal = |e: &Expr| {
        matches!(e.kind, ExprKind::IntLiteral(_) | ExprKind::FloatLiteral(_) | ExprKind::StringLiteral(_))
    };
    let (left, right) = if matches!(op, BinOp::Mul | BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor)
        && is_literal(left) && !is_literal(right)
    {
        std::mem::swap(&mut lhs, &mut rhs);
        (right, left)
    } else {
        (left, right)
    };
    if lhs.ir_type == IrType::Str
        && rhs.ir_type == IrType::Str
        && matches!(op, BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor)
    {
        let string_op = match op {
            BinOp::BitAnd => Op::StrBitAnd,
            BinOp::BitOr => Op::StrBitOr,
            BinOp::BitXor => Op::StrBitXor,
            _ => unreachable!(),
        };
        let result = ctx.emit_value(
            string_op,
            vec![lhs.value, rhs.value],
            None,
            PhpType::Str,
            string_op.default_effects(),
            Some(expr.span),
        );
        release_binary_operand_temporary(ctx, lhs, expr.span);
        if rhs.value != lhs.value {
            release_binary_operand_temporary(ctx, rhs, expr.span);
        }
        return result;
    }
    if matches!(op, BinOp::Add) {
        let lhs_ty = ctx.builder.value_php_type(lhs.value).codegen_repr();
        let rhs_ty = ctx.builder.value_php_type(rhs.value).codegen_repr();
        if is_gradual_array_union_operand(&lhs_ty) && is_array_union_operand(&rhs_ty) {
            lhs = convert_gradual_array_union_operand(ctx, lhs, expr.span);
        } else if is_array_union_operand(&lhs_ty) && is_gradual_array_union_operand(&rhs_ty) {
            rhs = convert_gradual_array_union_operand(ctx, rhs, expr.span);
        } else if let (PhpType::Array(left_elem), PhpType::Array(right_elem)) = (&lhs_ty, &rhs_ty) {
            if indexed_array_union_element_type(left_elem, right_elem).is_none() {
                // Lists whose element storages differ have no common indexed representation.
                // Both are copied into owned hash storage (the operands are left untouched: a
                // class constant is one of them in Monolog's `Level::NAMES + Level::VALUES`)
                // and unioned there, which is what php's key rule is written against anyway.
                lhs = indexed_union_via_hash(ctx, lhs, expr.span);
                rhs = indexed_union_via_hash(ctx, rhs, expr.span);
            }
        }
        if let Some((op, result_ty)) = array_union_plan(ctx, lhs.value, rhs.value) {
            // Union helpers borrow both inputs and return fresh storage. Retire expression
            // temporaries only after the helper has retained every payload needed by its result.
            let result = ctx.emit_value(
                op,
                vec![lhs.value, rhs.value],
                None,
                result_ty,
                op.default_effects(),
                Some(expr.span),
            );
            release_binary_operand_temporary(ctx, lhs, expr.span);
            if rhs.value != lhs.value {
                release_binary_operand_temporary(ctx, rhs, expr.span);
            }
            return result;
        }
    }
    let numeric_ty = numeric_binary_result_type(
        op,
        lhs.ir_type,
        rhs.ir_type,
        &fallback_expr_type(expr),
        numeric_binary_identity(op, left, right),
    );
    if matches!(op, BinOp::Pow) {
        // PHP's `**` is int-preserving (`2 ** 3` is `int(8)`), so an int/int power goes
        // through the checked helper that reproduces `zend_pow_function_base`: it keeps an
        // `i64` while the value fits and promotes to a double at the exact multiplication
        // that overflows, or immediately for a negative exponent. Only that case can be an
        // int, and the type checker marks it `Mixed` for the same reason it marks
        // overflow-capable `+`/`-`/`*` operands `Mixed`.
        if lhs.ir_type == IrType::I64
            && rhs.ir_type == IrType::I64
            && fallback_expr_type(expr) == PhpType::Mixed
        {
            return ctx.emit_value(
                Op::ICheckedPow,
                vec![lhs.value, rhs.value],
                None,
                numeric_ty,
                Op::ICheckedPow.default_effects(),
                Some(expr.span),
            );
        }
        // A boxed operand (any non-`I64`/`F64` storage, typically an overflow-capable
        // `Mixed` int) keeps the int-preserving behavior through the runtime dispatcher,
        // which only takes the integer path when both payloads really are integers.
        if should_use_mixed_numeric_binop(lhs.ir_type, rhs.ir_type) {
            let result = lower_mixed_numeric_binary(ctx, lhs, rhs, MixedNumericOp::Pow, expr);
            release_binary_operand_temporary(ctx, lhs, expr.span);
            if rhs.value != lhs.value {
                release_binary_operand_temporary(ctx, rhs, expr.span);
            }
            return result;
        }
        let lhs = coerce_to_float(ctx, lhs, expr);
        let rhs = coerce_to_float(ctx, rhs, expr);
        return ctx.emit_value(
            Op::FPow,
            vec![lhs.value, rhs.value],
            None,
            numeric_ty,
            Op::FPow.default_effects(),
            Some(expr.span),
        );
    }
    if matches!(op, BinOp::Mod) {
        let (lhs_raw, rhs_raw) = (lhs, rhs);
        emit_mixed_arith_operands_check(ctx, lhs_raw, rhs_raw, 4, expr);
        let lhs = coerce_arithmetic_operand_to_int(ctx, lhs_raw, rhs_raw, true, "%", expr);
        let rhs = coerce_arithmetic_operand_to_int(ctx, rhs_raw, lhs_raw, false, "%", expr);
        return ctx.emit_value(
            Op::ISMod,
            vec![lhs.value, rhs.value],
            None,
            numeric_ty,
            arithmetic_effects(Op::ISMod, right),
            Some(expr.span),
        );
    }
    if matches!(op, BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor)
        && program_has_native_int_casts(ctx)
        && (object_operators::can_contain_object(&ctx.builder.value_php_type(lhs.value))
            || object_operators::can_contain_object(&ctx.builder.value_php_type(rhs.value)))
    {
        if let Some(result) = lower_string_guarded_bitwise(ctx, lhs, rhs, op, left, right, expr) {
            return result;
        }
    }
    if matches!(op, BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor)
        && (is_gradual_bitwise_operand(ctx, lhs) || is_gradual_bitwise_operand(ctx, rhs))
    {
        let mixed_op = mixed_numeric_op(op).expect("bitwise operations have mixed dispatch");
        let result = lower_mixed_numeric_binary(ctx, lhs, rhs, mixed_op, expr);
        release_binary_operand_temporary(ctx, lhs, expr.span);
        if rhs.value != lhs.value {
            release_binary_operand_temporary(ctx, rhs, expr.span);
        }
        return result;
    }
    if matches!(
        op,
        BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor | BinOp::ShiftLeft | BinOp::ShiftRight
    ) {
        if matches!(op, BinOp::ShiftLeft | BinOp::ShiftRight) {
            let code = if matches!(op, BinOp::ShiftLeft) { 9 } else { 10 };
            emit_mixed_arith_operands_check(ctx, lhs, rhs, code, expr);
        }
        let (lhs, rhs) = coerce_bitwise_operands(ctx, lhs, rhs, left, right, bitwise_op_text(op), expr);
        let iop = match op {
            BinOp::BitAnd => Op::IBitAnd,
            BinOp::BitOr => Op::IBitOr,
            BinOp::BitXor => Op::IBitXor,
            BinOp::ShiftLeft => Op::IShl,
            BinOp::ShiftRight => Op::IShrA,
            _ => Op::RuntimeCall,
        };
        return ctx.emit_value(
            iop,
            vec![lhs.value, rhs.value],
            None,
            numeric_ty,
            arithmetic_effects(iop, right),
            Some(expr.span),
        );
    }
    if let Some(mixed_op) = mixed_numeric_op(op) {
        if should_use_mixed_numeric_binop(lhs.ir_type, rhs.ir_type) {
            let (lhs_ir, rhs_ir) = (lhs.ir_type, rhs.ir_type);
            let lhs = narrow_tagged_scalar_numeric_operand(ctx, lhs, rhs_ir, Some(expr.span));
            let rhs = narrow_tagged_scalar_numeric_operand(ctx, rhs, lhs_ir, Some(expr.span));
            let result = lower_mixed_numeric_binary(ctx, lhs, rhs, mixed_op, expr);
            release_binary_operand_temporary(ctx, lhs, expr.span);
            if rhs.value != lhs.value {
                release_binary_operand_temporary(ctx, rhs, expr.span);
            }
            return result;
        }
    }
    if lhs.ir_type == IrType::F64 || rhs.ir_type == IrType::F64 {
        let lhs = coerce_to_float(ctx, lhs, expr);
        let rhs = coerce_to_float(ctx, rhs, expr);
        let fop = match op {
            BinOp::Add => Op::FAdd,
            BinOp::Sub => Op::FSub,
            BinOp::Mul => Op::FMul,
            BinOp::Div => Op::FDiv,
            _ => Op::RuntimeCall,
        };
        return ctx.emit_value(fop, vec![lhs.value, rhs.value], None, numeric_ty, arithmetic_effects(fop, right), Some(expr.span));
    }
    if matches!(op, BinOp::Div) && (lhs.ir_type != IrType::I64 || rhs.ir_type != IrType::I64) {
        let lhs = coerce_to_float(ctx, lhs, left);
        let rhs = coerce_to_float(ctx, rhs, right);
        return ctx.emit_value(
            Op::FDiv,
            vec![lhs.value, rhs.value],
            None,
            numeric_ty.clone(),
            arithmetic_effects(Op::FDiv, right),
            Some(expr.span),
        );
    }
    if lhs.ir_type == IrType::I64 && rhs.ir_type == IrType::I64 {
        // Two ints whose sum, difference, or product can overflow are boxed. The identity
        // cases stay plain ints. Both decisions come from `numeric_binary_result_type`.
        if numeric_ty == PhpType::Mixed {
            let checked_op = match op {
                BinOp::Add => Op::ICheckedAdd,
                BinOp::Sub => Op::ICheckedSub,
                BinOp::Mul => Op::ICheckedMul,
                _ => unreachable!("only overflow-capable integer arithmetic is boxed"),
            };
            return ctx.emit_value(
                checked_op,
                vec![lhs.value, rhs.value],
                None,
                numeric_ty,
                checked_op.default_effects(),
                Some(expr.span),
            );
        }
        // php's `int / int` keeps an exact quotient an `int` (`3600 / 60` is `int(60)`); the
        // checker types it `Mixed`, as it does an overflow-capable `+`/`-`/`*`/`**`.
        if matches!(op, BinOp::Div) && fallback_expr_type(expr) == PhpType::Mixed {
            return ctx.emit_value(
                Op::ICheckedDiv,
                vec![lhs.value, rhs.value],
                None,
                PhpType::Mixed,
                Op::ICheckedDiv.default_effects(),
                Some(expr.span),
            );
        }
        let iop = match op {
            BinOp::Add => Op::IAdd,
            BinOp::Sub => Op::ISub,
            BinOp::Mul => Op::IMul,
            BinOp::Div => Op::IDiv,
            BinOp::Mod => Op::ISMod,
            BinOp::Pow => Op::IPow,
            BinOp::BitAnd => Op::IBitAnd,
            BinOp::BitOr => Op::IBitOr,
            BinOp::BitXor => Op::IBitXor,
            BinOp::ShiftLeft => Op::IShl,
            BinOp::ShiftRight => Op::IShrA,
            _ => Op::MixedNumericBinop,
        };
        let result_type = if numeric_ty == PhpType::Float {
            IrType::F64
        } else {
            IrType::I64
        };
        let ownership = Ownership::for_php_type(&numeric_ty);
        let value = ctx
            .builder
            .emit_with_effects(iop, vec![lhs.value, rhs.value], None, result_type, numeric_ty, ownership, arithmetic_effects(iop, right), Some(expr.span))
            .expect("numeric binary produces a value");
        return LoweredValue { value, ir_type: result_type };
    }
    if let Some(mixed_op) = mixed_numeric_op(op) {
        let (lhs_ir, rhs_ir) = (lhs.ir_type, rhs.ir_type);
        let lhs = narrow_tagged_scalar_numeric_operand(ctx, lhs, rhs_ir, Some(expr.span));
        let rhs = narrow_tagged_scalar_numeric_operand(ctx, rhs, lhs_ir, Some(expr.span));
        let result = lower_mixed_numeric_binary(ctx, lhs, rhs, mixed_op, expr);
        release_binary_operand_temporary(ctx, lhs, expr.span);
        if rhs.value != lhs.value {
            release_binary_operand_temporary(ctx, rhs, expr.span);
        }
        return result;
    }
    ctx.emit_value(
        Op::RuntimeCall,
        vec![lhs.value, rhs.value],
        None,
        numeric_ty,
        effects_lookup::runtime_effects(),
        Some(expr.span),
    )
}

/// Returns whether a bitwise operand needs runtime string-versus-integer dispatch.
fn is_gradual_bitwise_operand(
    ctx: &LoweringContext<'_, '_>,
    value: LoweredValue,
) -> bool {
    let ty = ctx.builder.value_php_type(value.value);
    matches!(ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_))
        && !is_numeric_only_reduction(ctx, value)
        // An object with a native integer cast (SimpleXML) converts to its number first; the
        // string-versus-integer dispatch would read the object as 0. `coerce_bitwise_operands`
        // owns that conversion.
        && !(object_operators::can_contain_object(&ty) && program_has_native_int_casts(ctx))
}

/// Lowers `&`, `|` and `^` over boxed operands in a program that links an object with a native
/// integer cast. Two runtime strings combine byte by byte (php's string operators); every other
/// pair keeps the integer path that converts such an object to its number first. The guard is two
/// tag tests, so a non-string pair costs what it did before. Returns `None` when an operand can
/// never be a string, which leaves the caller's integer path in charge.
fn lower_string_guarded_bitwise(
    ctx: &mut LoweringContext<'_, '_>, lhs: LoweredValue, rhs: LoweredValue, op: &BinOp,
    left: &Expr, right: &Expr, expr: &Expr,
) -> Option<LoweredValue> {
    let mixed = IrType::Heap(IrHeapKind::Mixed);
    let may_be_string = |v: LoweredValue| v.ir_type == mixed || v.ir_type == IrType::Str;
    if !may_be_string(lhs) || !may_be_string(rhs) || (lhs.ir_type == IrType::Str && rhs.ir_type == IrType::Str) {
        return None;
    }
    let mixed_op = mixed_numeric_op(op)?;
    let at = expr.span;
    let mut guard: Option<LoweredValue> = None;
    for operand in [lhs, rhs] {
        if operand.ir_type != mixed { continue; }
        let is_string = ctx.emit_value(
            Op::TypePredicate, vec![operand.value],
            Some(Immediate::TypePredicate(crate::ir::PhpTypePredicate::String)),
            PhpType::Bool, Op::TypePredicate.default_effects(), Some(at),
        );
        guard = Some(match guard {
            None => is_string,
            Some(previous) => ctx.emit_value(Op::IBitAnd, vec![previous.value, is_string.value],
                None, PhpType::Bool, Op::IBitAnd.default_effects(), Some(at)),
        });
    }
    let guard = guard?;
    let temp = ctx.declare_owned_hidden_temp(PhpType::Mixed);
    let initialized = ctx.initialized_slots_snapshot();
    let strings = ctx.builder.create_named_block("bitwise.strings", vec![]);
    let integers = ctx.builder.create_named_block("bitwise.integers", vec![]);
    let merge = ctx.builder.create_named_block("bitwise.merge", vec![]);
    ctx.builder.terminate(Terminator::CondBr { cond: guard.value,
        then_target: strings, then_args: vec![], else_target: integers, else_args: vec![] });
    ctx.builder.position_at_end(strings);
    let result = lower_mixed_numeric_binary(ctx, lhs, rhs, mixed_op, expr);
    release_binary_operand_temporary(ctx, lhs, at);
    if rhs.value != lhs.value {
        release_binary_operand_temporary(ctx, rhs, at);
    }
    store_value_into_temp(ctx, &temp, PhpType::Mixed, result, at);
    branch_to(ctx, merge);
    let strings_initialized = ctx.initialized_slots_snapshot();
    ctx.builder.position_at_end(integers);
    ctx.restore_initialized_slots(initialized.clone());
    let (ilhs, irhs) = coerce_bitwise_operands(ctx, lhs, rhs, left, right, bitwise_op_text(op), expr);
    let iop = match op {
        BinOp::BitAnd => Op::IBitAnd,
        BinOp::BitOr => Op::IBitOr,
        _ => Op::IBitXor,
    };
    let number = ctx.emit_value(iop, vec![ilhs.value, irhs.value], None, PhpType::Int,
        arithmetic_effects(iop, right), Some(at));
    let boxed = ctx.emit_value(Op::MixedBox, vec![number.value], None, PhpType::Mixed,
        Op::MixedBox.default_effects(), Some(at));
    store_value_into_temp(ctx, &temp, PhpType::Mixed, boxed, at);
    branch_to(ctx, merge);
    let integers_initialized = ctx.initialized_slots_snapshot();
    ctx.builder.position_at_end(merge);
    ctx.restore_initialized_slots(merge_initialized_slots_for_expr(&initialized,
        strings_initialized, true, integers_initialized, true));
    Some(take_owned_temp(ctx, &temp, at))
}

/// Whether the program declares a class whose objects convert to integers natively.
fn program_has_native_int_casts(ctx: &LoweringContext<'_, '_>) -> bool {
    crate::ir_lower::class_scans::contract_classes(ctx).iter().any(|name| {
        elephc_builtin_contract::lookup_class(name).and_then(|class| class.operators)
            .and_then(|operators| operators.cast_method(elephc_builtin_contract::ObjectCast::Int)).is_some()
    })
}

/// Returns whether a boxed value is provably an `int|float`, never a string or an array.
///
/// That is the result of `array_sum()`/`array_product()` and of checked integer arithmetic
/// (`ichecked_add`, `mixed_numeric_binop` over numbers), seen through the ownership wrappers an
/// assignment adds. A bitwise operator reads such a value as the number it is; taking the
/// string-versus-integer dispatch for it hid the reduction and every checked integer from the
/// optimizer's integer sinks and `IntegerRange`.
fn is_numeric_only_reduction(ctx: &LoweringContext<'_, '_>, value: LoweredValue) -> bool {
    value_is_numeric_only(ctx, value.value, 0)
}

fn value_is_numeric_only(ctx: &LoweringContext<'_, '_>, value: ValueId, depth: u8) -> bool {
    if depth > 8 {
        return false;
    }
    if matches!(ctx.builder.value_php_type(value).codegen_repr(), PhpType::Int | PhpType::Float) {
        return true;
    }
    let Some(producer) = ctx.builder.value_defining_instruction(value) else {
        return false;
    };
    match producer.op {
        Op::Acquire | Op::MixedClone | Op::Move | Op::Borrow | Op::EnsureOwned
            if producer.immediate.is_none() =>
        {
            producer.operands.first().is_some_and(|&source| value_is_numeric_only(ctx, source, depth + 1))
        }
        Op::ICheckedAdd | Op::ICheckedSub | Op::ICheckedMul => true,
        Op::MixedNumericBinop => {
            matches!(
                producer.immediate,
                Some(Immediate::MixedNumericOp(
                    MixedNumericOp::Add | MixedNumericOp::Sub | MixedNumericOp::Mul
                ))
            ) && producer.operands.iter().all(|&operand| value_is_numeric_only(ctx, operand, depth + 1))
        }
        Op::RuntimeCall => matches!(
            producer.immediate,
            Some(Immediate::RuntimeCall(crate::ir::RuntimeCallTarget::Function(
                crate::ir::RuntimeFnId::ArraySum
                    | crate::ir::RuntimeFnId::ArrayProduct
                    | crate::ir::RuntimeFnId::ArrayMapSumAdd
                    | crate::ir::RuntimeFnId::ArrayMapSumAddSafe
            )))
        ),
        _ => false,
    }
}

/// Returns whether a lowered PHP type already has concrete array storage.
fn is_array_union_operand(ty: &PhpType) -> bool {
    matches!(ty, PhpType::Array(_) | PhpType::AssocArray { .. })
}

/// Returns whether a lowered operand needs runtime array-tag validation for `+`.
fn is_gradual_array_union_operand(ty: &PhpType) -> bool {
    matches!(ty, PhpType::Mixed | PhpType::Union(_))
}

/// Validates and clones a boxed gradual array into independently owned hash storage.
fn convert_gradual_array_union_operand(
    ctx: &mut LoweringContext<'_, '_>,
    source: LoweredValue,
    span: Span,
) -> LoweredValue {
    let converted = ctx.emit_value(
        Op::MixedToHash,
        vec![source.value],
        None,
        PhpType::AssocArray {
            key: Box::new(PhpType::Mixed),
            value: Box::new(PhpType::Mixed),
        },
        Op::MixedToHash.default_effects(),
        Some(span),
    );
    release_binary_operand_temporary(ctx, source, span);
    converted
}

/// Copies an indexed-array union operand into independently owned hash storage.
fn indexed_union_via_hash(
    ctx: &mut LoweringContext<'_, '_>,
    source: LoweredValue,
    span: Span,
) -> LoweredValue {
    let boxed = ctx.emit_value(
        Op::MixedBox,
        vec![source.value],
        None,
        PhpType::Mixed,
        Op::MixedBox.default_effects(),
        Some(span),
    );
    release_binary_operand_temporary(ctx, source, span);
    convert_gradual_array_union_operand(ctx, boxed, span)
}

/// The operator spelling php's "Unsupported operand types" message uses.
fn bitwise_op_text(op: &BinOp) -> &'static str {
    match op {
        BinOp::BitAnd => "&",
        BinOp::BitOr => "|",
        BinOp::BitXor => "^",
        BinOp::ShiftLeft => "<<",
        _ => ">>",
    }
}

/// Keeps both operands rooted until native integer adapters have finished borrowing them.
fn coerce_bitwise_operands(
    ctx: &mut LoweringContext<'_, '_>, lhs: LoweredValue, rhs: LoweredValue,
    left: &Expr, right: &Expr, op_text: &str, expr: &Expr,
) -> (LoweredValue, LoweredValue) {
    // Publishing scalar checked boxes changes their producer chain and blocks numeric
    // fusion. A program without native integer casts keeps its ordinary coercion path.
    let native_casts = program_has_native_int_casts(ctx);
    let possible_object = object_operators::can_contain_object(&ctx.builder.value_php_type(lhs.value))
        || object_operators::can_contain_object(&ctx.builder.value_php_type(rhs.value));
    if !native_casts || !possible_object {
        let (lhs_raw, rhs_raw) = (lhs, rhs);
        let lhs = coerce_arithmetic_operand_to_int(ctx, lhs_raw, rhs_raw, true, op_text, left);
        let rhs = coerce_arithmetic_operand_to_int(ctx, rhs_raw, lhs_raw, false, op_text, right);
        return (lhs, rhs);
    }
    let pins = pin_in_flight_owners(ctx, &[lhs.value, rhs.value], expr.span);
    let left_cast = object_operators::lower_object_numeric_cast(ctx, lhs, &CastType::Int, Some(left.span));
    let right_cast = object_operators::lower_object_numeric_cast(ctx, rhs, &CastType::Int, Some(right.span));
    unpin_in_flight_owners(ctx, pins, expr.span);
    let left_result = left_cast.unwrap_or_else(|| coerce_to_int(ctx, lhs, left));
    let right_result = right_cast.unwrap_or_else(|| coerce_to_int(ctx, rhs, right));
    if left_cast.is_some() { release_binary_operand_temporary(ctx, lhs, expr.span); }
    if right_cast.is_some() && (left_cast.is_none() || rhs.value != lhs.value) {
        release_binary_operand_temporary(ctx, rhs, expr.span);
    }
    (left_result, right_result)
}

/// Returns the EIR opcode and result type for PHP array union operands.
pub(super) fn array_union_plan(
    ctx: &LoweringContext<'_, '_>,
    lhs: ValueId,
    rhs: ValueId,
) -> Option<(Op, PhpType)> {
    let lhs_ty = ctx.builder.value_php_type(lhs).codegen_repr();
    let rhs_ty = ctx.builder.value_php_type(rhs).codegen_repr();
    match (&lhs_ty, &rhs_ty) {
        (PhpType::Array(left_elem), PhpType::Array(right_elem)) => {
            indexed_array_union_element_type(left_elem, right_elem)
                .map(|elem_ty| (Op::ArrayUnion, PhpType::Array(Box::new(elem_ty))))
        }
        (
            PhpType::AssocArray {
                key: left_key,
                value: left_value,
            },
            PhpType::AssocArray {
                key: right_key,
                value: right_value,
            },
        ) => Some((
            Op::HashUnion,
            PhpType::AssocArray {
                key: Box::new(assoc_union_key_type(left_key, right_key)),
                value: Box::new(array_union_value_type(left_value, right_value)),
            },
        )),
        (PhpType::Array(left_elem), PhpType::AssocArray { key, value }) => {
            Some((
                Op::ArrayHashUnion,
                PhpType::AssocArray {
                    key: Box::new(merge_array_key_types(PhpType::Int, key.codegen_repr())),
                    value: Box::new(array_union_value_type(left_elem, value)),
                },
            ))
        }
        (PhpType::AssocArray { key, value }, PhpType::Array(right_elem)) => {
            Some((
                Op::HashArrayUnion,
                PhpType::AssocArray {
                    key: Box::new(merge_array_key_types(key.codegen_repr(), PhpType::Int)),
                    value: Box::new(array_union_value_type(value, right_elem)),
                },
            ))
        }
        _ => None,
    }
}

/// Merges indexed-array element types supported by the current EIR storage model.
pub(super) fn indexed_array_union_element_type(left: &PhpType, right: &PhpType) -> Option<PhpType> {
    if left == right {
        return Some(left.clone());
    }
    if matches!(left, PhpType::Never) {
        return Some(right.codegen_repr());
    }
    if matches!(right, PhpType::Never) {
        return Some(left.codegen_repr());
    }
    let left = left.codegen_repr();
    let right = right.codegen_repr();
    if left == right {
        return Some(left);
    }
    None
}

/// Returns the merged key type for associative-array union operands.
pub(super) fn assoc_union_key_type(left: &PhpType, right: &PhpType) -> PhpType {
    let left = left.codegen_repr();
    let right = right.codegen_repr();
    if left == right {
        left
    } else {
        PhpType::Mixed
    }
}

/// Returns the merged value type for array union operands.
pub(super) fn array_union_value_type(left: &PhpType, right: &PhpType) -> PhpType {
    let left = left.codegen_repr();
    let right = right.codegen_repr();
    if left == right {
        left
    } else if matches!(left, PhpType::Never) {
        right
    } else if matches!(right, PhpType::Never) {
        left
    } else {
        PhpType::Mixed
    }
}

/// Returns true when runtime mixed numeric dispatch is needed before float coercion.
pub(super) fn should_use_mixed_numeric_binop(lhs: IrType, rhs: IrType) -> bool {
    !matches!(lhs, IrType::I64 | IrType::F64)
        || !matches!(rhs, IrType::I64 | IrType::F64)
}

/// Narrows a `?int` TaggedScalar operand to PHP's null-as-zero integer value.
///
/// A boxed Mixed operand used to box the TaggedScalar pair into a fresh heap cell before the
/// numeric helper. The pair is PHP int|null only, and the existing null-to-zero cast turns it
/// into a raw I64, which keeps the borrowed-integer-rhs path and lets the accumulator's numeric
/// domain proof accept the update as a plain integer.
fn narrow_tagged_scalar_numeric_operand(
    ctx: &mut LoweringContext<'_, '_>,
    operand: LoweredValue,
    other: IrType,
    span: Option<Span>,
) -> LoweredValue {
    if operand.ir_type != IrType::TaggedScalar || other != IrType::Heap(IrHeapKind::Mixed) {
        return operand;
    }
    super::unary_logic::lower_tagged_scalar_to_int(ctx, operand, span)
}

/// Emits a mixed-numeric EIR opcode with the operation immediate required by the backend.
pub(super) fn lower_mixed_numeric_binary(
    ctx: &mut LoweringContext<'_, '_>,
    lhs: LoweredValue,
    rhs: LoweredValue,
    op: MixedNumericOp,
    expr: &Expr,
) -> LoweredValue {
    ctx.emit_value(
        Op::MixedNumericBinop,
        vec![lhs.value, rhs.value],
        Some(Immediate::MixedNumericOp(op)),
        PhpType::Mixed,
        Op::MixedNumericBinop.default_effects(),
        Some(expr.span),
    )
}

/// Maps AST arithmetic to the mixed-numeric runtime helper set currently available.
pub(super) fn mixed_numeric_op(op: &BinOp) -> Option<MixedNumericOp> {
    match op {
        BinOp::Add => Some(MixedNumericOp::Add),
        BinOp::Sub => Some(MixedNumericOp::Sub),
        BinOp::Mul => Some(MixedNumericOp::Mul),
        BinOp::Pow => Some(MixedNumericOp::Pow),
        BinOp::Div => Some(MixedNumericOp::Div),
        BinOp::BitAnd => Some(MixedNumericOp::BitAnd),
        BinOp::BitOr => Some(MixedNumericOp::BitOr),
        BinOp::BitXor => Some(MixedNumericOp::BitXor),
        _ => None,
    }
}
