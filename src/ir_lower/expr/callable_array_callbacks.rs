//! Purpose:
//! Resolves `[$object, 'method']` callbacks of array builtins in the receiver's runtime class.
//!
//! Called from:
//! - `crate::ir_lower::expr::array_builtin_args` for every builtin callback argument.
//! - `crate::ir_lower::expr::function_calls` for `__elephc_normalize_callable()`.
//!
//! Key details:
//! - PHP looks the method up in the receiver's own class when the builtin is called, and a
//!   private method of the calling scope wins over a descendant's method of the same name.
//! - The user sorts and `array_walk()` enter a method chosen at compile time, so an array whose
//!   method depends on the receiver is handed to them as a descriptor instead.
//! - The other array builtins resolve the array at run time, in the calling scope only when it
//!   reaches them as a boxed value.

use super::*;

/// Returns whether the backend enters the callback of this builtin through a method label it
/// picks at compile time.
pub(super) fn binds_statically(name: &str) -> bool {
    matches!(
        php_symbol_key(name.trim_start_matches('\\')).as_str(),
        "usort" | "uasort" | "uksort" | "array_walk" | "array_walk_recursive"
    )
}

/// Returns whether a statically bound builtin can enter a method with these parameters itself.
///
/// The user sorts always pass two arguments; `array_walk()` passes the value, and the key only
/// to a method that declares it. Any other shape needs the method's descriptor, which supplies
/// the defaults of missing arguments and collects or drops the rest.
fn accepts_passed_arguments(builtin: &str, signature: &FunctionSig) -> bool {
    let declared = signature.params.len();
    let sorts = php_symbol_key(builtin.trim_start_matches('\\')).ends_with("sort");
    signature.variadic.is_none() && (declared == 2 || (declared == 1 && !sorts))
}

/// Returns whether a callable array must reach a statically bound builtin as a descriptor.
///
/// Only a literal `[$object, 'method']` keeps the direct entry, and only when the receiver
/// cannot select an override, the calling scope may call the method and its parameters match
/// what the builtin passes. An array read from a local is always converted: the backend cannot
/// recover one stored in another block.
pub(super) fn needs_descriptor(
    ctx: &LoweringContext<'_, '_>,
    builtin: &str,
    callback: &Expr,
) -> bool {
    if !is_receiver_callable_array(ctx, callback) {
        return false;
    }
    let literal = matches!(callback.kind, ExprKind::ArrayLiteral(_));
    match static_callable_binding_for_expr(ctx, callback) {
        Some(StaticCallableBinding::InstanceMethod { object, method, signature, .. }) => {
            !literal
                || !accepts_passed_arguments(builtin, &signature)
                || !callable_from_scope(ctx, &object, &method)
                || instance_callable_object_class(ctx, &object).is_none_or(|class_name| {
                    receiver_method_is_open(ctx, &class_name, &method)
                        || crate::types::receiver_methods::scope_private_shadows(
                            ctx.classes,
                            ctx.interfaces,
                            &class_name,
                            &php_symbol_key(&method),
                            ctx.current_class.as_deref(),
                        )
                })
        }
        Some(_) => false,
        // `__call()` has no method entry; the backend reports that callback at compile time.
        None => !receiver_answers_unknown_methods(ctx, callback),
    }
}

/// Returns whether the receiver of a literal callable array declares `__call()`.
fn receiver_answers_unknown_methods(ctx: &LoweringContext<'_, '_>, callback: &Expr) -> bool {
    let ExprKind::ArrayLiteral(items) = &callback.kind else { return false };
    items
        .first()
        .and_then(|receiver| instance_callable_object_class(ctx, receiver))
        .and_then(|class_name| ctx.classes.get(&class_name))
        .is_some_and(|info| info.methods.contains_key("__call"))
}

/// Returns whether an expression is an array that may hold `[$object, 'method']`: a literal
/// pair whose first element is not a class name, or a local list of boxed values.
fn is_receiver_callable_array(ctx: &LoweringContext<'_, '_>, callback: &Expr) -> bool {
    match &callback.kind {
        ExprKind::ArrayLiteral(items) => matches!(items.as_slice(), [receiver, _]
            if !matches!(receiver.kind,
                ExprKind::StringLiteral(_) | ExprKind::ClassConstant { .. })),
        ExprKind::Variable(name) => matches!(ctx.local_type(name).codegen_repr(),
            PhpType::Array(element) if element.codegen_repr() == PhpType::Mixed),
        _ => false,
    }
}

/// Returns whether the calling scope may call the method the receiver's static class selects.
///
/// A method that class does not declare answers `true`: only an override can be selected.
fn callable_from_scope(ctx: &LoweringContext<'_, '_>, object: &Expr, method: &str) -> bool {
    let Some(class_name) = instance_callable_object_class(ctx, object) else { return false };
    let method_key = php_symbol_key(method);
    let Some(selected) = crate::types::receiver_methods::method_for_runtime_class(
        ctx.classes, ctx.interfaces, &class_name, &method_key, ctx.current_class.as_deref(),
    ) else {
        return true;
    };
    ctx.classes.get(selected.impl_class).is_some_and(|info| {
        class_introspection::class_method_visible(ctx, selected.impl_class, info, &method_key)
    })
}

/// Lowers `__elephc_normalize_callable()` over an `[$object, 'method']` array.
///
/// A tracked method the calling scope may call becomes the descriptor the receiver's runtime
/// class selects. Any other array is boxed and resolved at run time in the calling scope, and
/// a value that names no callable method throws PHP's `TypeError`.
pub(super) fn lower_array_normalization(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    args: &[Expr],
) -> Option<LoweredValue> {
    let [callback] = args else { return None };
    if php_symbol_key(name.trim_start_matches('\\')) != "__elephc_normalize_callable"
        || !is_receiver_callable_array(ctx, callback)
    {
        return None;
    }
    if let Some(StaticCallableBinding::InstanceMethod { object, method, direct_call: true, .. }) =
        static_callable_binding_for_expr(ctx, callback)
    {
        if callable_from_scope(ctx, &object, &method) {
            let target = CallableTarget::Method { object, method };
            return Some(lower_callable_array_value(ctx, &target, callback));
        }
    }
    let span = callback.span;
    let array = lower_expr(ctx, callback);
    let boxed = coerce_value_for_temp(ctx, array, &PhpType::Mixed, span);
    let (boxed, owner) = root_closure_bind_operand(ctx, boxed, span);
    let descriptor = ctx.emit_owned_value(
        Op::NormalizeCallable, vec![boxed.value], Some(Immediate::BuiltinCallback),
        PhpType::Callable, Op::NormalizeCallable.default_effects(), Some(span),
    );
    if let Some(owner) = owner {
        retire_owned_call_operand(ctx, owner, span);
    }
    Some(descriptor)
}

/// Boxes raw callable-array operands of the array builtins that resolve them at run time.
///
/// A raw array is resolved by a module-wide helper that knows public methods only. A boxed one
/// is resolved at the call, which tries the calling class's own private and protected methods
/// first. Outside a class both answers agree, so nothing is boxed.
pub(super) fn box_scoped_operands(
    ctx: &mut LoweringContext<'_, '_>,
    canonical: &str,
    callback_positions: &[usize],
    args: &[Expr],
    mut operands: Vec<crate::ir::ValueId>,
) -> Vec<crate::ir::ValueId> {
    // `array_map()` resolves a raw callable array in the calling scope itself.
    if ctx.current_class.is_none()
        || !canonical.starts_with("array_")
        || canonical == "array_map"
        || binds_statically(canonical)
    {
        return operands;
    }
    for &position in callback_positions {
        let Some(&operand) = operands.get(position) else { continue };
        if !matches!(ctx.builder.value_php_type(operand).codegen_repr(), PhpType::Array(_)) {
            continue;
        }
        let span = args.get(position).map_or_else(Span::dummy, |arg| arg.span);
        let source = lowered_value_from_id(ctx, operand);
        let boxed = coerce_value_for_temp(ctx, source, &PhpType::Mixed, span);
        operands[position] = root_evaluated_call_argument(ctx, boxed, span).value;
    }
    operands
}
