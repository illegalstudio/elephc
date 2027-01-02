//! Purpose:
//! Lowers the reflection prelude's raw slot primitives and constructorless allocation.
//!
//! Called from:
//! - `crate::ir_lower::reflection_metadata::lower_primitive()`.
//!
//! Key details:
//! - The class and property are compile-time names, so each primitive addresses one physical
//!   slot of the declaring class and never dispatches by name.
//! - Results are boxed: the accessors that contain these calls return `mixed`.

use super::*;

/// Lowers `get`, `set` or `initialized` on one instance or static property slot.
pub(in crate::ir_lower) fn lower_reflection_slot(
    ctx: &mut LoweringContext<'_, '_>,
    operation: &str,
    class: &str,
    property: &str,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    let null = Expr::new(ExprKind::Null, expr.span);
    let value = match operation {
        "get" => {
            let ty = instance_property_type(ctx, class, property)?;
            lower_reflection_property_get_value(ctx, class, property, ty, args, expr)?
        }
        "set" => {
            let ty = instance_property_type(ctx, class, property)?;
            lower_reflection_property_set_value(ctx, class, property, ty, args, expr)?
        }
        "initialized" => {
            // The probe names its property, so a private one of a lazy object needs the scope.
            let scope = ctx.current_class.replace(class.to_string());
            let value = lower_reflection_property_is_initialized(ctx, property, args, expr);
            ctx.current_class = scope;
            value?
        }
        "static_get" => {
            let (owner, ty) = reflection_class_static_property_target(ctx, class, property)?;
            lower_reflection_property_get_static_value(ctx, &owner, property, ty, &[], expr)?
        }
        "static_set" => {
            let (owner, _) = reflection_class_static_property_target(ctx, class, property)?;
            lower_reflection_property_set_static_value(ctx, &owner, property, &[null, args.first()?.clone()], expr)?
        }
        "static_initialized" => {
            let (owner, _) = reflection_class_static_property_target(ctx, class, property)?;
            lower_reflection_property_static_is_initialized(ctx, &owner, property, &[], expr)?
        }
        _ => return None,
    };
    Some(value)
}

/// Allocates an instance of the class named by a runtime string without running its constructor.
pub(in crate::ir_lower) fn lower_allocation_without_constructor(
    ctx: &mut LoweringContext<'_, '_>,
    class: &Expr,
    expr: &Expr,
) -> LoweredValue {
    let class_name = lower_expr(ctx, class);
    if let ExprKind::StringLiteral(name) = &class.kind {
        let data = ctx.intern_class_name(name);
        return ctx.emit_value(
            Op::DynamicObjectNewWithoutConstructorMixed,
            vec![class_name.value],
            Some(Immediate::FixedClass(data)),
            PhpType::Mixed,
            Op::DynamicObjectNewWithoutConstructorMixed.default_effects(),
            Some(expr.span),
        );
    }
    allocate_without_constructor(ctx, class_name, expr)
}

/// Allocates an instance of the class a runtime string names with every property uninitialized.
pub(in crate::ir_lower) fn lower_blank_allocation(
    ctx: &mut LoweringContext<'_, '_>,
    class: &Expr,
    expr: &Expr,
) -> LoweredValue {
    let class_name = lower_expr(ctx, class);
    let result = ctx.emit_value(
        Op::DynamicObjectNewWithoutConstructorMixed,
        vec![class_name.value],
        Some(Immediate::Bool(false)),
        PhpType::Mixed,
        Op::DynamicObjectNewWithoutConstructorMixed.default_effects(),
        Some(expr.span),
    );
    if ctx.value_is_owning_temporary(class_name) {
        crate::ir_lower::ownership::release_if_owned(ctx, class_name, Some(expr.span));
    }
    result
}

/// Lowers `__elephc_refl_op_lazy_part($a, $b, $selector)`, whose operands are borrowed cells.
pub(in crate::ir_lower) fn lower_lazy_part(
    ctx: &mut LoweringContext<'_, '_>,
    args: &[Expr],
    expr: &Expr,
) -> LoweredValue {
    let mut operands = Vec::new();
    for arg in &args[..2] {
        let value = lower_expr(ctx, arg);
        let boxed = match ctx.builder.value_php_type(value.value).codegen_repr() {
            PhpType::Mixed | PhpType::Union(_) => value,
            _ => ctx.box_value_as_mixed(value, PhpType::Mixed, Some(expr.span)),
        };
        operands.push(boxed);
    }
    let selector = lower_expr(ctx, &args[2]);
    let selector = coerce_to_int(ctx, selector, &args[2]);
    let operation = crate::ir::CoreBuiltinOp::LazyPart;
    let result = ctx.emit_value(
        Op::CoreBuiltin,
        vec![operands[0].value, operands[1].value, selector.value],
        Some(Immediate::I64(operation.as_i64())),
        PhpType::Mixed,
        operation.effects(),
        Some(expr.span),
    );
    for operand in operands {
        if ctx.value_needs_release_after_use(operand) {
            crate::ir_lower::ownership::release_if_owned(ctx, operand, Some(expr.span));
        }
    }
    result
}

/// Lowers `__elephc_refl_op_lazy_word($address, $value, $mode)` over three raw integers.
pub(in crate::ir_lower) fn lower_lazy_word(
    ctx: &mut LoweringContext<'_, '_>,
    args: &[Expr],
    expr: &Expr,
) -> LoweredValue {
    let operands = args[..3]
        .iter()
        .map(|arg| {
            let value = lower_expr(ctx, arg);
            coerce_to_int(ctx, value, arg).value
        })
        .collect();
    let operation = crate::ir::CoreBuiltinOp::LazyWord;
    ctx.emit_value(
        Op::CoreBuiltin,
        operands,
        Some(Immediate::I64(operation.as_i64())),
        PhpType::Int,
        operation.effects(),
        Some(expr.span),
    )
}

/// Emits the constructorless allocation and retires an owned class-name operand.
pub(super) fn allocate_without_constructor(
    ctx: &mut LoweringContext<'_, '_>,
    class_name: LoweredValue,
    expr: &Expr,
) -> LoweredValue {
    let pins = pin_in_flight_owners(ctx, &[class_name.value], expr.span);
    let result = ctx.emit_value(
        Op::DynamicObjectNewWithoutConstructorMixed,
        vec![class_name.value],
        None,
        PhpType::Mixed,
        Op::DynamicObjectNewWithoutConstructorMixed.default_effects(),
        Some(expr.span),
    );
    unpin_in_flight_owners(ctx, pins, expr.span);
    if ctx.value_is_owning_temporary(class_name) {
        crate::ir_lower::ownership::release_if_owned(ctx, class_name, Some(expr.span));
    }
    result
}

/// Lowers `reference($array, $position)`: the identity of an element's reference set, or 0.
pub(in crate::ir_lower) fn lower_array_reference_id(
    ctx: &mut LoweringContext<'_, '_>,
    args: &[Expr],
    expr: &Expr,
) -> LoweredValue {
    let array = lower_expr(ctx, &args[0]);
    let position = lower_expr(ctx, &args[1]);
    let position = coerce_to_int(ctx, position, &args[1]);
    ctx.emit_value(
        Op::CoreBuiltin,
        vec![array.value, position.value],
        Some(Immediate::I64(crate::ir::CoreBuiltinOp::ArrayReferenceId.as_i64())),
        PhpType::Int,
        crate::ir::CoreBuiltinOp::ArrayReferenceId.effects(),
        Some(expr.span),
    )
}

/// Lowers `__elephc_refl_op_place`, which gives an exception the position of the code it stands for.
pub(in crate::ir_lower) fn lower_throwable_place(
    ctx: &mut LoweringContext<'_, '_>,
    args: &[Expr],
    expr: &Expr,
) -> LoweredValue {
    let throwable = lower_expr(ctx, &args[0]);
    let line = lower_expr(ctx, &args[1]);
    let line = coerce_to_int(ctx, line, &args[1]);
    let text = lower_expr(ctx, &args[2]);
    let frame = lower_expr(ctx, &args[3]);
    let operation = crate::ir::CoreBuiltinOp::PlaceThrowable;
    ctx.emit_value(
        Op::CoreBuiltin,
        vec![throwable.value, line.value, text.value, frame.value],
        Some(Immediate::I64(operation.as_i64())),
        PhpType::Void,
        operation.effects(),
        Some(expr.span),
    )
}

/// Lowers `__elephc_refl_op_from`, whose second argument is a call made from the line its first
/// argument names: a call without a position keeps the line published before it.
pub(in crate::ir_lower) fn lower_call_from_line(
    ctx: &mut LoweringContext<'_, '_>,
    args: &[Expr],
    expr: &Expr,
) -> LoweredValue {
    let line = lower_expr(ctx, &args[0]);
    let line = coerce_to_int(ctx, line, &args[0]);
    let operation = crate::ir::CoreBuiltinOp::PublishCallLine;
    ctx.emit_void(
        Op::CoreBuiltin,
        vec![line.value],
        Some(Immediate::I64(operation.as_i64())),
        operation.effects(),
        Some(expr.span),
    );
    let mut call = args[1].clone();
    remove_positions(&mut call);
    lower_expr(ctx, &call)
}

/// Takes the position away from a call and its plain arguments, whose own evaluation would
/// publish another line.
fn remove_positions(expr: &mut Expr) {
    expr.span = crate::span::Span::dummy();
    match &mut expr.kind {
        ExprKind::NewDynamic { args, .. } => args.iter_mut().for_each(remove_positions),
        ExprKind::Spread(inner) => remove_positions(inner),
        _ => {}
    }
}

/// Lowers an operation that reads a boxed runtime value with an integer selector or mask:
/// `__elephc_refl_op_closure`, `__elephc_refl_op_coroutine` or `__elephc_refl_op_trace`.
pub(in crate::ir_lower) fn lower_reflection_reader(
    ctx: &mut LoweringContext<'_, '_>,
    operation: crate::ir::CoreBuiltinOp,
    returns: PhpType,
    args: &[Expr],
    expr: &Expr,
) -> LoweredValue {
    let subject = lower_expr(ctx, &args[0]);
    let selector = lower_expr(ctx, &args[1]);
    let selector = coerce_to_int(ctx, selector, &args[1]);
    let result = ctx.emit_value(
        Op::CoreBuiltin,
        vec![subject.value, selector.value],
        Some(Immediate::I64(operation.as_i64())),
        returns,
        operation.effects(),
        Some(expr.span),
    );
    // The operation borrows its subject and answers with storage of its own.
    if ctx.value_needs_release_after_use(subject) {
        crate::ir_lower::ownership::release_if_owned(ctx, subject, Some(expr.span));
    }
    result
}
