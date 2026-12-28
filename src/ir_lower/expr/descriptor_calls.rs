//! Purpose:
//! Literal and dynamic callable descriptor expression calls.
//!
//! Called from:
//! - `crate::ir_lower::expr`.
//!
//! Key details:
//! - Preserves source-order evaluation, EIR typing, effects, and ownership contracts.

use super::*;

/// Lowers direct calls to literal callable arrays through descriptor metadata.
pub(super) fn lower_literal_callable_array_expr_call(
    ctx: &mut LoweringContext<'_, '_>,
    callee: &Expr,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    let ExprKind::ArrayLiteral(items) = &callee.kind else {
        return None;
    };
    if let Some(StaticCallableBinding::StaticMethodDescriptor { receiver, method }) =
        static_array_callable_descriptor_target(ctx, items)
    {
        return Some(lower_static_method_descriptor_call(ctx, &receiver, &method, args, expr));
    }
    let target = instance_array_callable_target(ctx, items)?;
    let signature = signature_for_static_callable_binding(ctx, target);
    let lowered_callee = lower_expr(ctx, callee);
    let result_type = signature
        .as_ref()
        .map(|sig| descriptor_invoker_result_type(Some(sig)))
        .unwrap_or_else(|| dynamic_callable_result_type(ctx, lowered_callee.value, expr));
    let mut lowered_callee = root_descriptor_callback(ctx, lowered_callee, result_type, expr.span);
    let arg_container = lower_untyped_descriptor_invoker_arg_container_for_callable(ctx, &mut lowered_callee, args, expr.span);
    Some(emit_callable_descriptor_invoke(
        ctx,
        lowered_callee,
        arg_container,
        false,
        expr.span,
    ))
}

/// Lowers an expression call once the callable expression is already evaluated.
pub(super) fn lower_expr_call_from_value(
    ctx: &mut LoweringContext<'_, '_>,
    callee: LoweredValue,
    args: &[Expr],
    expr: &Expr,
) -> LoweredValue {
    let result_type = dynamic_callable_result_type(ctx, callee.value, expr);
    let mut callee = root_descriptor_callback(ctx, callee, result_type, expr.span);
    let arg_container = lower_untyped_descriptor_invoker_arg_container_for_callable(ctx, &mut callee, args, expr.span);
    emit_callable_descriptor_invoke(ctx, callee, arg_container, false, expr.span)
}

/// Lowers explicit named arguments for signature-unknown descriptor invocations.
///
/// Every argument shape has a runtime container form, so this never declines: named arguments
/// and spreads build a key-normalized boxed hash, and plain positional arguments build an
/// indexed array. Callers rely on that totality, because the callback is already published in
/// the unwind chain by the time the container is built and there is no shape to fall back to.
///
/// A SPREAD always takes the hash container, whatever its static type says. Its keys bind by
/// name exactly as written-out named arguments do -- `new $c(...$named)` is `new $c(b: 8)` --
/// and the runtime walk (`lower_descriptor_unpack_source`) applies PHP's key rules to every
/// source, so a string-keyed array, a leading integer key, or a boxed operand whose storage is
/// only known at run time all bind correctly. Choosing the indexed container from the spelling
/// of the call alone is what raised `OperandTypeMismatch { expected: "Heap(Array)", actual:
/// Heap(Hash) }` for a variable hash operand (issue #685).
pub(super) fn lower_untyped_descriptor_invoker_arg_container(
    ctx: &mut LoweringContext<'_, '_>,
    args: &[Expr],
    span: Span,
) -> LoweredValue {
    let selections: Vec<_> = (0..args.len()).map(|_| None).collect();
    lower_untyped_descriptor_invoker_arg_container_with_selections(ctx, args, &selections, span)
}

/// Builds the runtime binder container with every plain argument evaluated by value.
///
/// `ReflectionClass::newInstance*` forwards arguments by value (a by-reference constructor
/// parameter gets php-src's "must be passed by reference, value given" warning), unlike
/// `new $class(...)`, so caller variables must not be captured as reference markers here.
pub(super) fn lower_untyped_descriptor_invoker_arg_container_by_value(
    ctx: &mut LoweringContext<'_, '_>,
    args: &[Expr],
    span: Span,
) -> LoweredValue {
    let selections: Vec<_> = (0..args.len()).map(|_| None).collect();
    lower_untyped_descriptor_invoker_arg_container_with_selections_by_value(
        ctx, args, &selections, span, true,
    )
}

/// Reads selected passing modes before building a direct signature-unknown call's arguments.
pub(super) fn lower_untyped_descriptor_invoker_arg_container_for_callable(
    ctx: &mut LoweringContext<'_, '_>, callback: &mut RootedDescriptorCallback,
    args: &[Expr], span: Span,
) -> LoweredValue {
    let selections = descriptor_native_selections::prepare(ctx, callback, args, span);
    lower_untyped_descriptor_invoker_arg_container_with_selections(ctx, args, &selections, span)
}

/// Builds the ordinary runtime binder container with optional XML selection contexts.
fn lower_untyped_descriptor_invoker_arg_container_with_selections(
    ctx: &mut LoweringContext<'_, '_>, args: &[Expr],
    selections: &[Option<descriptor_native_selections::SelectionArgument>], span: Span,
) -> LoweredValue {
    lower_untyped_descriptor_invoker_arg_container_with_selections_by_value(
        ctx, args, selections, span, false,
    )
}

/// Shared container builder; `by_value` evaluates plain arguments as values instead of
/// reference markers (reflection construction mode).
fn lower_untyped_descriptor_invoker_arg_container_with_selections_by_value(
    ctx: &mut LoweringContext<'_, '_>, args: &[Expr],
    selections: &[Option<descriptor_native_selections::SelectionArgument>], span: Span,
    by_value: bool,
) -> LoweredValue {
    if crate::types::call_args::has_named_args(args)
        || descriptor_args_need_runtime_unpack_keys(args)
    {
        return lower_untyped_descriptor_invoker_hash_container(ctx, args, selections, span, by_value);
    }
    lower_untyped_descriptor_invoker_indexed_container(ctx, args, selections, span, by_value)
}

/// Registers exceptional cleanup for an owning descriptor or argument container.
pub(super) fn guard_descriptor_container(ctx: &mut LoweringContext<'_, '_>, value: LoweredValue, span: Span) {
    ctx.begin_argument_guard_scope();
    ctx.guard_call_argument(value, 0, span);
    ctx.end_argument_guard_scope();
}

/// Protects an owned callback while its arguments are evaluated.
pub(super) fn guard_owned_descriptor_callback(ctx: &mut LoweringContext<'_, '_>, callback: LoweredValue, span: Span) {
    if ctx.value_is_owning_temporary(callback) && !ctx.has_call_argument_guard(callback.value) {
        guard_descriptor_container(ctx, callback, span);
    }
}

/// Builds an indexed descriptor-invoker container for signature-unknown calls.
fn lower_untyped_descriptor_invoker_indexed_container(
    ctx: &mut LoweringContext<'_, '_>,
    args: &[Expr],
    selections: &[Option<descriptor_native_selections::SelectionArgument>],
    span: Span,
    by_value: bool,
) -> LoweredValue {
    let elem_ty = PhpType::Mixed;
    let array_ty = PhpType::Array(Box::new(elem_ty.clone()));
    let array = ctx.emit_value(
        Op::ArrayNew,
        Vec::new(),
        Some(Immediate::Capacity(args.len() as u32)),
        array_ty.clone(),
        Op::ArrayNew.default_effects(),
        Some(span),
    );
    let owner = publish_constructed_container(ctx, array, span);
    for (index, arg) in args.iter().enumerate() {
        let value = lower_untyped_descriptor_arg_with_selection_by_value(ctx, arg, selections[index].as_ref(), by_value);
        let array = load_published_container(
            ctx,
            owner,
            array_ty.clone(),
            arg.span,
        );
        ctx.emit_void(
            Op::ArrayPush,
            vec![array.value, value.value],
            None,
            Op::ArrayPush.default_effects(),
            Some(arg.span),
        );
        ctx.refresh_argument_array_guard(array, arg.span);
        crate::ir_lower::stmt::release_indexed_array_write_operand(ctx, Some(&elem_ty), value, arg.span);
    }
    take_published_container(ctx, owner, array_ty, span)
}

/// Builds an associative descriptor-invoker container for named or named/spread calls.
fn lower_untyped_descriptor_invoker_hash_container(
    ctx: &mut LoweringContext<'_, '_>,
    args: &[Expr],
    selections: &[Option<descriptor_native_selections::SelectionArgument>],
    span: Span,
    by_value: bool,
) -> LoweredValue {
    let hash_ty = PhpType::AssocArray {
        key: Box::new(PhpType::Mixed),
        value: Box::new(PhpType::Mixed),
    };
    let hash = ctx.emit_value(
        Op::HashNew,
        Vec::new(),
        Some(Immediate::Capacity(args.len() as u32)),
        hash_ty.clone(),
        Op::HashNew.default_effects(),
        Some(span),
    );
    let owner = publish_constructed_container(ctx, hash, span);
    let state = begin_descriptor_unpack(ctx, owner, hash_ty.clone(), span);
    for (index, arg) in args.iter().enumerate() {
        match &arg.kind {
            ExprKind::NamedArg { name, value } => {
                let key = lower_string_literal(ctx, name, arg);
                let value = lower_untyped_descriptor_arg_with_selection_by_value(ctx, value, selections[index].as_ref(), by_value);
                bind_descriptor_unpack_named(ctx, &state, key, value, None, arg.span);
            }
            ExprKind::Spread(inner) => {
                let source = lower_expr(ctx, inner);
                lower_descriptor_unpack_source(ctx, &state, source, arg.span, None);
            }
            _ => {
                let value = lower_untyped_descriptor_arg_with_selection_by_value(ctx, arg, selections[index].as_ref(), by_value);
                bind_descriptor_unpack_positional(ctx, &state, value, None, arg.span);
            }
        }
    }
    let hash = load_published_container(ctx, owner, hash_ty, span);
    let boxed = ctx.box_value_as_mixed(hash, PhpType::Mixed, Some(span));
    retire_owned_call_operand(ctx, owner, span);
    boxed
}

/// Selects write context only for an XML argument whose resolved parameter binds by reference.
fn lower_untyped_descriptor_arg_with_selection(
    ctx: &mut LoweringContext<'_, '_>, arg: &Expr,
    selection: Option<&descriptor_native_selections::SelectionArgument>,
) -> LoweredValue {
    lower_untyped_descriptor_arg_with_selection_by_value(ctx, arg, selection, false)
}

/// Like [`lower_untyped_descriptor_arg_with_selection`], but `by_value` evaluates the argument
/// as a plain value even when it is a caller variable (no reference marker).
fn lower_untyped_descriptor_arg_with_selection_by_value(
    ctx: &mut LoweringContext<'_, '_>, arg: &Expr,
    selection: Option<&descriptor_native_selections::SelectionArgument>,
    by_value: bool,
) -> LoweredValue {
    match selection {
        Some(selection) if !by_value => descriptor_native_selections::lower(ctx, arg, selection),
        _ if by_value => {
            let value = lower_expr(ctx, arg);
            coerce_descriptor_invoker_mixed_value(ctx, value, arg.span)
        }
        _ => lower_untyped_descriptor_invoker_arg_value(ctx, arg),
    }
}

/// Lowers one untyped descriptor argument, preserving variables as ref markers.
pub(super) fn lower_untyped_descriptor_invoker_arg_value(
    ctx: &mut LoweringContext<'_, '_>,
    arg: &Expr,
) -> LoweredValue {
    let value = match &arg.kind {
        ExprKind::Variable(name) => {
            // Type checking authorizes this promotion only for signature-unknown calls, where
            // the runtime descriptor decides whether the marker binds by value or by reference.
            // Canonicalize eligible caller locals before capturing their address. The runtime
            // invoker adapts this boxed storage when the selected target has a concrete ref type.
            if ctx.boxed_reference_promotion_is_authorized(name, arg.span)
                && !ctx.is_ref_bound_local(name)
                && ctx.local_is_promotable_to_ref_cell(name)
            {
                ctx.promote_local_mixed_ref_cell(name, Some(arg.span));
            }
            lower_invoker_ref_arg_marker(ctx, name, arg.span)
        }
        _ => lower_expr(ctx, arg),
    };
    coerce_descriptor_invoker_mixed_value(ctx, value, arg.span)
}

/// Boxes a descriptor-invoker argument value into the Mixed slot shape.
pub(super) fn coerce_descriptor_invoker_mixed_value(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    span: Span,
) -> LoweredValue {
    if ctx.builder.value_php_type(value.value).codegen_repr() == PhpType::Mixed {
        return value;
    }
    ctx.box_value_as_mixed(value, PhpType::Mixed, Some(span))
}

/// Returns the result storage type for an indirect callable with no static signature.
pub(super) fn dynamic_callable_result_type(
    ctx: &LoweringContext<'_, '_>,
    callable: ValueId,
    expr: &Expr,
) -> PhpType {
    match ctx.builder.value_php_type(callable).codegen_repr() {
        PhpType::Callable | PhpType::Str | PhpType::Array(_) | PhpType::Mixed | PhpType::Union(_) => PhpType::Mixed,
        _ => fallback_expr_type(expr),
    }
}

/// Resolves an assignment-expression callee whose assigned value is a static callable.
pub(super) fn static_assignment_callable_target(
    ctx: &LoweringContext<'_, '_>,
    callee: &Expr,
) -> Option<StaticCallableBinding> {
    let ExprKind::Assignment { target, value, .. } = &callee.kind else {
        return None;
    };
    if !matches!(target.kind, ExprKind::Variable(_)) {
        return None;
    }
    static_callable_binding_for_expr(ctx, value).and_then(direct_static_callable_binding)
}

/// Lowers direct invocation of a literal first-class callable target.
pub(super) fn lower_first_class_callable_expr_call(
    ctx: &mut LoweringContext<'_, '_>,
    callee: &Expr,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    match &callee.kind {
        ExprKind::FirstClassCallable(CallableTarget::Function(name)) => {
            if builtin_callable_needs_runtime_arity(name, args) { return None; }
            Some(lower_function_call(ctx, name, args, expr))
        }
        ExprKind::FirstClassCallable(CallableTarget::StaticMethod { receiver, method }) => {
            Some(lower_static_method_call(ctx, receiver, method, args, expr))
        }
        ExprKind::FirstClassCallable(target @ CallableTarget::Method { .. }) => {
            let signature = static_callable_binding_for_expr(ctx, callee)
                .and_then(|target| signature_for_static_callable_binding(ctx, target));
            let callable = lower_first_class_callable(ctx, target, callee);
            guard_owned_descriptor_callback(ctx, callable, expr.span);
            let result_type = signature
                .as_ref()
                .map(|signature| normalize_value_php_type(crate::types::eir_value_php_type(&signature.return_type)))
                .unwrap_or_else(|| dynamic_callable_result_type(ctx, callable.value, expr));
            let mut callable = root_descriptor_callback(ctx, callable, result_type, expr.span);
            let arg_container =
                lower_untyped_descriptor_invoker_arg_container_for_callable(ctx, &mut callable, args, expr.span);
            Some(emit_callable_descriptor_invoke(
                ctx,
                callable,
                arg_container,
                false,
                expr.span,
            ))
        }
        _ => None,
    }
}
