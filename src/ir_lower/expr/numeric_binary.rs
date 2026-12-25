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
    let lhs = lower_expr(ctx, left);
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
        |ctx| object_operators::lower_with_borrowed_operands(ctx, lhs, rhs, expr.span,
            |ctx, lhs, rhs| lower_numeric_binary_values(ctx, lhs, op, rhs, left, right, expr))) {
        return result;
    }
    lower_numeric_binary_values(ctx, lhs, op, rhs, left, right, expr)
}

/// Lowers the scalar/array path after an internal object handler has been excluded.
fn lower_numeric_binary_values(
    ctx: &mut LoweringContext<'_, '_>, lhs: LoweredValue, op: &BinOp, rhs: LoweredValue,
    left: &Expr, right: &Expr, expr: &Expr,
) -> LoweredValue {
    if matches!(op, BinOp::Add) {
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
        // A declared `array` (either storage shape until run time) is a boxed cell. Its union
        // with a concrete array boxes that side too, so the runtime unions two boxed arrays.
        let lhs_ty = ctx.builder.value_php_type(lhs.value).codegen_repr();
        let rhs_ty = ctx.builder.value_php_type(rhs.value).codegen_repr();
        let concrete = |ty: &PhpType| matches!(ty, PhpType::Array(_) | PhpType::AssocArray { .. });
        let boxed = |ty: &PhpType| matches!(ty, PhpType::Mixed | PhpType::Union(_));
        if (concrete(&lhs_ty) && boxed(&rhs_ty)) || (boxed(&lhs_ty) && concrete(&rhs_ty)) {
            let lhs = if concrete(&lhs_ty) {
                ctx.box_value_as_mixed(lhs, PhpType::Mixed, Some(expr.span))
            } else {
                lhs
            };
            let rhs = if concrete(&rhs_ty) {
                ctx.box_value_as_mixed(rhs, PhpType::Mixed, Some(expr.span))
            } else {
                rhs
            };
            let result = lower_mixed_numeric_binary(ctx, lhs, rhs, MixedNumericOp::Add, expr);
            release_binary_operand_temporary(ctx, lhs, expr.span);
            if rhs.value != lhs.value {
                release_binary_operand_temporary(ctx, rhs, expr.span);
            }
            return result;
        }
    }
    guard_array_operands(ctx, lhs, op, rhs, expr);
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
        let lhs = coerce_to_int(ctx, lhs, expr);
        let rhs = coerce_to_int(ctx, rhs, expr);
        return ctx.emit_value(
            Op::ISMod,
            vec![lhs.value, rhs.value],
            None,
            numeric_ty,
            arithmetic_effects(Op::ISMod, right),
            Some(expr.span),
        );
    }
    if matches!(
        op,
        BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor | BinOp::ShiftLeft | BinOp::ShiftRight
    ) {
        let (lhs, rhs) = coerce_bitwise_operands(ctx, lhs, rhs, left, right, expr);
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

/// Keeps both operands rooted until native integer adapters have finished borrowing them.
fn coerce_bitwise_operands(
    ctx: &mut LoweringContext<'_, '_>, lhs: LoweredValue, rhs: LoweredValue,
    left: &Expr, right: &Expr, expr: &Expr,
) -> (LoweredValue, LoweredValue) {
    // Publishing scalar checked boxes changes their producer chain and blocks numeric
    // fusion. A program without native integer casts keeps its ordinary coercion path.
    let native_casts = ctx.classes.keys().any(|name| {
        elephc_builtin_contract::lookup_class(name).and_then(|class| class.operators)
            .and_then(|operators| operators.cast_method(elephc_builtin_contract::ObjectCast::Int)).is_some()
    });
    let possible_object = object_operators::can_contain_object(&ctx.builder.value_php_type(lhs.value))
        || object_operators::can_contain_object(&ctx.builder.value_php_type(rhs.value));
    if !native_casts || !possible_object {
        return (coerce_to_int(ctx, lhs, left), coerce_to_int(ctx, rhs, right));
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
    let narrowed = super::unary_logic::lower_tagged_scalar_to_int(ctx, operand, span);
    // Told apart from a written `(int)` cast, whose operand PHP's array `TypeError` names `int`.
    ctx.builder.set_value_origin(narrowed.value, crate::ir::PassOrigin::NullAsZeroOperand);
    narrowed
}

/// Emits a mixed-numeric EIR opcode with the operation immediate required by the backend.
///
/// `+`, `-` and `*` over an operand that may hold an array can throw PHP's `TypeError`
/// (`Unsupported operand types`) from the operator runtime entry. The owned temporaries of both
/// operands are pinned for the unwinding path, and the instruction carries `MAY_THROW`
/// when it pinned one or sits inside a `try` of this function, where passes must not move state
/// across the throw. Otherwise a throw only leaves the frame: the AST optimizer already keeps the
/// operator and its caller's `catch`, and loads of `mixed` locals keep the effects and shape the
/// numeric fast paths and concat-scratch coalescing rely on.
pub(super) fn lower_mixed_numeric_binary(
    ctx: &mut LoweringContext<'_, '_>,
    lhs: LoweredValue,
    rhs: LoweredValue,
    op: MixedNumericOp,
    expr: &Expr,
) -> LoweredValue {
    let array_operands: Vec<crate::ir::ValueId> = [lhs.value, rhs.value]
        .into_iter()
        .filter(|value| may_hold_array_value(ctx, *value))
        .collect();
    let array_operator = !matches!(op, MixedNumericOp::Pow) && !array_operands.is_empty();
    // The other side's owned temporary is pinned too: the `TypeError` unwinds past a string
    // temporary beside the array as well (`s() + $array`).
    let pins = if array_operator {
        let owners = operator_owners(ctx, lhs.value, rhs.value);
        pin_in_flight_owners(ctx, &owners, expr.span)
    } else {
        Vec::new()
    };
    let may_throw = array_operator && (!pins.is_empty() || ctx.has_active_try_handler());
    let effects = if may_throw {
        Op::MixedNumericBinop.default_effects() | crate::ir::Effects::MAY_THROW
    } else {
        Op::MixedNumericBinop.default_effects()
    };
    let result = ctx.emit_value(
        Op::MixedNumericBinop,
        vec![lhs.value, rhs.value],
        Some(Immediate::MixedNumericOp(op)),
        PhpType::Mixed,
        effects,
        Some(expr.span),
    );
    unpin_in_flight_owners(ctx, pins, expr.span);
    result
}

/// Emits the array guard of a `/`, `%` or `**` whose operand may hold an array (#2810).
///
/// PHP refuses an array operand of these operators with `TypeError: Unsupported operand types:
/// <left> <op> <right>` before converting anything, while their numeric lowering casts each
/// operand to a number and would answer `[1] / 2` with `float(0)`. The guard runs first and
/// leaves the numeric path unchanged. The owned temporaries of both operands are pinned across
/// it (a boxed number by `guard_array_operator_operands`, after the loop passes), so an
/// unwinding `TypeError` releases them, as for `+`, `-` and `*`.
fn guard_array_operands(
    ctx: &mut LoweringContext<'_, '_>,
    lhs: LoweredValue,
    op: &BinOp,
    rhs: LoweredValue,
    expr: &Expr,
) {
    let guarded = match op {
        BinOp::Div => crate::ir::OperandGuardOp::Div,
        BinOp::Mod => crate::ir::OperandGuardOp::Mod,
        BinOp::Pow => crate::ir::OperandGuardOp::Pow,
        _ => return,
    };
    let array_operands: Vec<crate::ir::ValueId> = [lhs.value, rhs.value]
        .into_iter()
        .filter(|value| may_hold_array_value(ctx, *value))
        .collect();
    if array_operands.is_empty() {
        return;
    }
    // The other side's owned temporary is unwound too (`s() / $array`).
    let owners = operator_owners(ctx, lhs.value, rhs.value);
    let pins = pin_in_flight_owners(ctx, &owners, expr.span);
    ctx.emit_void(
        Op::MixedOperatorGuard,
        vec![lhs.value, rhs.value],
        Some(Immediate::I64(guarded.immediate())),
        Op::MixedOperatorGuard.default_effects(),
        Some(expr.span),
    );
    unpin_in_flight_owners(ctx, pins, expr.span);
}

/// Returns the operands of an operator that may throw for an array whose owned temporaries
/// must be pinned across it, in operand order.
///
/// A boxed number from inner arithmetic (`$i * 3`) beside a non-array operand is left out: the
/// loop and stack-cell passes match its unpinned shape, and
/// `ir_passes::guard_array_operator_operands` publishes it once they are done. Every other
/// owned temporary (a fresh string, a call result) is pinned here.
fn operator_owners(
    ctx: &LoweringContext<'_, '_>,
    lhs: crate::ir::ValueId,
    rhs: crate::ir::ValueId,
) -> Vec<crate::ir::ValueId> {
    [lhs, rhs]
        .into_iter()
        .filter(|value| may_hold_array_value(ctx, *value) || !boxed_number(ctx, *value))
        .collect()
}

/// Returns whether `value` is the boxed result of checked or Mixed numeric arithmetic.
fn boxed_number(ctx: &LoweringContext<'_, '_>, value: crate::ir::ValueId) -> bool {
    ctx.builder.value_defining_instruction(value).is_some_and(|inst| {
        matches!(
            inst.op,
            Op::ICheckedAdd | Op::ICheckedSub | Op::ICheckedMul | Op::ICheckedPow | Op::MixedNumericBinop
        )
    })
}

/// Returns whether an operand may hold a PHP array at run time. A checked integer operation, and a
/// Mixed `-`, `*` or `**`, yield a number whatever their boxed type says; a Mixed `+` yields an
/// array only as the union of two operands that may both hold one.
fn may_hold_array_value(ctx: &LoweringContext<'_, '_>, value: crate::ir::ValueId) -> bool {
    if let Some(inst) = ctx.builder.value_defining_instruction(value) {
        match inst.op {
            Op::ICheckedAdd | Op::ICheckedSub | Op::ICheckedMul | Op::ICheckedPow => return false,
            Op::MixedNumericBinop => {
                if !matches!(inst.immediate, Some(Immediate::MixedNumericOp(MixedNumericOp::Add))) {
                    return false;
                }
                let operands = inst.operands.clone();
                return operands.iter().all(|operand| may_hold_array_value(ctx, *operand));
            }
            _ => {}
        }
    }
    may_hold_array(&ctx.builder.value_php_type(value))
}

/// Returns whether a value of this static type may hold a PHP array at run time.
fn may_hold_array(ty: &PhpType) -> bool {
    match ty.codegen_repr() {
        PhpType::Mixed | PhpType::Iterable | PhpType::Array(_) | PhpType::AssocArray { .. } => true,
        PhpType::Union(members) => members.iter().any(may_hold_array),
        _ => false,
    }
}

/// Maps AST arithmetic to the mixed-numeric runtime helper set currently available.
pub(super) fn mixed_numeric_op(op: &BinOp) -> Option<MixedNumericOp> {
    match op {
        BinOp::Add => Some(MixedNumericOp::Add),
        BinOp::Sub => Some(MixedNumericOp::Sub),
        BinOp::Mul => Some(MixedNumericOp::Mul),
        BinOp::Pow => Some(MixedNumericOp::Pow),
        _ => None,
    }
}
