//! Purpose:
//! Static callable probes and eval-backed call_user_func fallbacks.
//!
//! Called from:
//! - `crate::ir_lower::expr`.
//!
//! Key details:
//! - Preserves source-order evaluation, EIR typing, effects, and ownership contracts.

use super::*;

/// Lowers direct function/static-method first-class callable probes for `is_callable()`.
pub(super) fn lower_static_is_callable(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    if php_symbol_key(name.trim_start_matches('\\')) != "is_callable" || args.len() != 1 {
        return None;
    }
    if crate::types::call_args::has_named_args(args) || args.iter().any(is_spread_arg) {
        return None;
    }
    // Eval can declare callable targets after static metadata has been built.
    if ctx.has_eval_barrier() {
        return None;
    }
    match &args[0].kind {
        ExprKind::FirstClassCallable(
            CallableTarget::Function(_) | CallableTarget::StaticMethod { .. },
        ) => Some(emit_bool_literal(ctx, true, Some(expr.span))),
        ExprKind::ArrayLiteral(items) => {
            let is_callable = static_array_callable_is_callable(ctx, items)?;
            Some(emit_bool_literal(ctx, is_callable, Some(expr.span)))
        }
        ExprKind::Variable(name) => {
            let target = ctx.static_callable_local(name)?;
            let is_callable = static_callable_binding_is_callable(ctx, &target)?;
            Some(emit_bool_literal(ctx, is_callable, Some(expr.span)))
        }
        _ => None,
    }
}

/// Returns whether straight-line callable-local metadata represents a callable, or `None` when
/// only the calling class scope can decide (see `static_method_callback_is_callable`).
pub(super) fn static_callable_binding_is_callable(
    ctx: &LoweringContext<'_, '_>,
    target: &StaticCallableBinding,
) -> Option<bool> {
    match target {
        StaticCallableBinding::StaticMethod { receiver, method }
        | StaticCallableBinding::StaticMethodDescriptor { receiver, method } => {
            match static_receiver_class_name(ctx, receiver) {
                Some(class_name) => static_method_callback_is_callable(ctx, &class_name, method),
                None => Some(false),
            }
        }
        StaticCallableBinding::UserFunction(_)
        | StaticCallableBinding::ExternFunction(_)
        | StaticCallableBinding::Builtin(_)
        | StaticCallableBinding::Closure { .. }
        | StaticCallableBinding::InstanceMethod { .. } => Some(true),
    }
}

/// Lowers static-string `call_user_func*` forms to direct call opcodes when possible.
pub(super) fn lower_static_call_user_func(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    match php_symbol_key(name.trim_start_matches('\\')).as_str() {
        "call_user_func" => {
            let callback_expr = args.first()?;
            let callback_args = &args[1..];
            if callback_args.is_empty() && is_static_get_defined_vars_callback(callback_expr) {
                return Some(lower_visible_defined_vars(ctx, expr));
            }
            if let Some(value) = lower_static_class_introspection_spread_call(
                ctx,
                callback_expr,
                callback_args,
                expr,
            ) {
                return Some(value);
            }
            let signature = callable_descriptor_signature_for_expr(ctx, callback_expr);
            if call_user_func_should_use_descriptor(ctx, callback_expr, callback_args, signature.as_ref()) {
                return lower_call_user_func_descriptor_invoke(
                    ctx,
                    callback_expr,
                    callback_args,
                    signature.as_ref(),
                    expr,
                );
            }
            if let Some(callback) = instance_call_user_func_callback(ctx, callback_expr) {
                return lower_instance_callable_call_user_func(
                    ctx,
                    callback_expr,
                    callback,
                    callback_args,
                    expr,
                );
            }
            if let Some(callback) = static_call_user_func_callback(ctx, callback_expr) {
                let by_value_args =
                    bind_call_user_func_args_by_value(ctx, &callback, callback_expr, callback_args, expr);
                return lower_static_callable_call(ctx, callback, &by_value_args, expr);
            }
            lower_eval_call_user_func_fallback(ctx, callback_expr, callback_args, expr)
        }
        "call_user_func_array" => {
            let [callback_arg, arg_array] = args else {
                return None;
            };
            if is_static_get_defined_vars_callback(callback_arg)
                && static_call_user_func_array_args(arg_array).is_some_and(|args| args.is_empty())
            {
                return Some(lower_visible_defined_vars(ctx, expr));
            }
            let unpacked = Expr::new(ExprKind::Spread(Box::new(arg_array.clone())), arg_array.span);
            if let Some(value) = lower_static_class_introspection_spread_call(
                ctx, callback_arg, &[unpacked], expr,
            ) {
                return Some(value);
            }
            if matches!(arg_array.kind, ExprKind::ArrayLiteralAssoc(_))
                && static_callable_binding_for_expr(ctx, callback_arg)
                    .is_some_and(|target| matches!(target, StaticCallableBinding::InstanceMethod { .. }))
            {
                return None;
            }
            if let Some(callback_args) = static_call_user_func_array_args(arg_array) {
                // `call_user_func_array` binds every value entry to a by-value temporary and
                // warns for a by-reference parameter. A direct call would alias the caller's
                // storage and drop the warning, so leave those signatures to the descriptor
                // invoker, which owns the by-value contract.
                let signature = callable_descriptor_signature_for_expr(ctx, callback_arg);
                if signature.as_ref().is_some_and(|sig| sig.ref_params.iter().any(|is_ref| *is_ref)) {
                    return None;
                }
                if callback_args.iter().any(|arg| is_native_selection_reference_argument(ctx, arg)) {
                    return lower_eval_call_user_func_array_fallback(ctx, callback_arg, arg_array, expr);
                }
                if let Some(callback) = instance_call_user_func_callback(ctx, callback_arg) {
                    return lower_instance_callable_call_user_func(
                        ctx,
                        callback_arg,
                        callback,
                        &callback_args,
                        expr,
                    );
                }
                if let Some(callback) = static_call_user_func_callback(ctx, callback_arg) {
                    return lower_static_callable_call(ctx, callback, &callback_args, expr);
                }
            }
            lower_eval_call_user_func_array_fallback(ctx, callback_arg, arg_array, expr)
        }
        _ => None,
    }
}

/// Binds the arguments `call_user_func()` hands a by-reference parameter by value.
///
/// `call_user_func()` never passes a reference: php warns `NAME(): Argument #N ($param) must be
/// passed by reference, value given` and gives the callee a copy, so `call_user_func('preg_replace',
/// ..., $count)` leaves `$count` at 0. The argument is evaluated, copied into a hidden temp that
/// the direct call may write to, and the warning is raised for it.
fn bind_call_user_func_args_by_value(
    ctx: &mut LoweringContext<'_, '_>,
    target: &StaticCallableBinding,
    callback_expr: &Expr,
    callback_args: &[Expr],
    expr: &Expr,
) -> Vec<Expr> {
    let signature = match target {
        StaticCallableBinding::UserFunction(function_name) => ctx.functions.get(function_name).cloned(),
        StaticCallableBinding::Builtin(function_name) => {
            crate::types::builtin_call_sig(&php_symbol_key(function_name.trim_start_matches('\\')))
        }
        _ => None,
    };
    let (Some(signature), ExprKind::StringLiteral(callee)) = (signature, &callback_expr.kind) else {
        return callback_args.to_vec();
    };
    if crate::types::call_args::has_named_args(callback_args) || callback_args.iter().any(is_spread_arg) {
        return callback_args.to_vec();
    }
    let callee = callee.trim_start_matches('\\');
    let mut bound = Vec::with_capacity(callback_args.len());
    for (index, arg) in callback_args.iter().enumerate() {
        if !signature.ref_params.get(index).copied().unwrap_or(false) {
            bound.push(arg.clone());
            continue;
        }
        let value = lower_expr(ctx, arg);
        let value_type = ctx.builder.value_php_type(value.value);
        let temp = ctx.declare_hidden_temp(value_type.clone());
        store_value_into_temp(ctx, &temp, value_type, value, arg.span);
        let message = ctx.intern_string(&format!(
            "Warning: {callee}(): Argument #{} (${}) must be passed by reference, value given\n",
            index + 1,
            signature.params[index].0,
        ));
        ctx.emit_void(
            Op::Warn,
            Vec::new(),
            Some(Immediate::Data(message)),
            Op::Warn.default_effects(),
            Some(expr.span),
        );
        bound.push(Expr::new(ExprKind::Variable(temp), arg.span));
    }
    bound
}

/// Recognizes the PHP-permitted explicit callback spelling for `get_defined_vars()`.
fn is_static_get_defined_vars_callback(callback: &Expr) -> bool {
    let ExprKind::StringLiteral(name) = &callback.kind else {
        return false;
    };
    php_symbol_key(name.trim_start_matches('\\')) == "get_defined_vars"
}

/// Specializes statically selected class introspection before generic descriptor dispatch.
fn lower_static_class_introspection_spread_call(
    ctx: &mut LoweringContext<'_, '_>,
    callback_expr: &Expr,
    callback_args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    let callback = static_call_user_func_callback(ctx, callback_expr)?;
    let StaticCallableBinding::Builtin(function_name) = &callback else {
        return None;
    };
    if !matches!(
        php_symbol_key(function_name.trim_start_matches('\\')).as_str(),
        "get_class_vars" | "get_class_methods"
    ) {
        return None;
    }
    lower_static_callable_call(ctx, callback, callback_args, expr)
}

/// Lowers unresolved string callbacks after an eval barrier through the eval function table.
pub(super) fn lower_eval_call_user_func_fallback(
    ctx: &mut LoweringContext<'_, '_>,
    callback_expr: &Expr,
    callback_args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    if !ctx.has_eval_barrier() || !plain_positional_call_args(callback_args) {
        return None;
    }
    let ExprKind::StringLiteral(callback_name) = &callback_expr.kind else {
        return None;
    };
    if callback_name.contains("::")
        || resolve_static_string_callable(ctx, callback_name).is_some()
    {
        return None;
    }
    let dynamic_name = php_symbol_key(callback_name.trim_start_matches('\\'));
    let data = ctx.intern_function_name(&dynamic_name);
    let operands = lower_args(ctx, callback_args);
    let result = ctx.emit_value(
        Op::EvalFunctionCall,
        operands.clone(),
        Some(Immediate::Data(data)),
        PhpType::Mixed,
        Op::EvalFunctionCall.default_effects(),
        Some(expr.span),
    );
    release_owned_call_arg_temporaries(
        ctx,
        &operands,
        Some(result.value),
        &ReturnArgAlias::None,
        expr.span,
    );
    Some(result)
}

/// Lowers unresolved `call_user_func_array()` string callbacks through the eval table.
pub(super) fn lower_eval_call_user_func_array_fallback(
    ctx: &mut LoweringContext<'_, '_>,
    callback_expr: &Expr,
    arg_array: &Expr,
    expr: &Expr,
) -> Option<LoweredValue> {
    if !ctx.has_eval_barrier() {
        return None;
    }
    let ExprKind::StringLiteral(callback_name) = &callback_expr.kind else {
        return None;
    };
    if callback_name.contains("::")
        || resolve_static_string_callable(ctx, callback_name).is_some()
    {
        return None;
    }
    let dynamic_name = php_symbol_key(callback_name.trim_start_matches('\\'));
    let data = ctx.intern_function_name(&dynamic_name);
    let arg_array = lower_expr(ctx, arg_array);
    let boxed_arg_array = coerce_eval_function_arg_array(ctx, arg_array, expr.span);
    let result = ctx.emit_value(
        Op::EvalFunctionCallArray,
        vec![boxed_arg_array.value],
        Some(Immediate::Data(data)),
        PhpType::Mixed,
        Op::EvalFunctionCallArray.default_effects(),
        Some(expr.span),
    );
    release_owned_call_arg_temporaries(
        ctx,
        &[boxed_arg_array.value],
        Some(result.value),
        &ReturnArgAlias::None,
        expr.span,
    );
    Some(result)
}

/// Boxes a post-barrier dynamic-call argument container for the eval bridge ABI.
///
/// Boxing goes through `box_value_as_mixed` so an owning temporary container -- an array literal
/// spread straight into the call -- hands its reference to the box instead of keeping a second one
/// alive (issue #484). The box it returns is itself an owning temporary, and the bridge borrows the
/// container rather than taking it, so the caller pairs this with
/// `release_owned_call_arg_temporaries` once the call has returned. Releasing the box is neutral
/// for the elements the container spreads: `__rt_mixed_from_array_kind` retains only the container
/// and `__rt_mixed_free_deep` decrefs that same container.
pub(super) fn coerce_eval_function_arg_array(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    span: Span,
) -> LoweredValue {
    if matches!(
        ctx.builder.value_php_type(value.value).codegen_repr(),
        PhpType::Mixed | PhpType::Union(_)
    ) {
        return value;
    }
    ctx.box_value_as_mixed(value, PhpType::Mixed, Some(span))
}
