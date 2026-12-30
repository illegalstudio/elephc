//! Purpose:
//! Closure, invokable-object, and dynamic-method expression calls.
//!
//! Called from:
//! - `crate::ir_lower::expr`.
//!
//! Key details:
//! - Preserves source-order evaluation, EIR typing, effects, and ownership contracts.

use super::*;

/// Returns the `Class::method` a bound method callable's scalar-parameter checks name, or
/// `None` for any other target.
pub(super) fn instance_callable_guard_description(
    ctx: &LoweringContext<'_, '_>,
    target: &StaticCallableBinding,
) -> Option<String> {
    let StaticCallableBinding::InstanceMethod { class_name, method, .. } = target else {
        return None;
    };
    Some(super::scalar_param_guards::method_guard_description(ctx, class_name, method, false))
}

/// Returns whether a bound method callable may run an override of its static class's method.
///
/// The override owns its parameter defaults, variadic tail and return ownership, so such a call
/// goes through the descriptor's own invoker instead of binding arguments to the static method.
pub(super) fn instance_callable_may_run_override(
    ctx: &LoweringContext<'_, '_>,
    target: &StaticCallableBinding,
) -> bool {
    let StaticCallableBinding::InstanceMethod { class_name, method, .. } = target else {
        return false;
    };
    super::method_metadata::instance_method_is_overridden(ctx, class_name, &php_symbol_key(method))
}

/// Lowers the arguments a bound method callable binds with the method's signature.
///
/// They get the same scalar-parameter checks as the method call the callable stands for,
/// named by `guard_description`. The checker recorded no argument sites for such a call, so
/// the checks decide from the value types. Without a description nothing is checked.
pub(super) fn lower_bound_method_args(
    ctx: &mut LoweringContext<'_, '_>,
    signature: Option<&FunctionSig>,
    args: &[Expr],
    guard_description: Option<String>,
    span: Span,
) -> Vec<crate::ir::ValueId> {
    let previous_description = ctx.call_description.take();
    // Only a method no subclass overrides reaches this point, so no selection is published.
    let previous_dispatch = ctx.call_guard_dispatch.take();
    let previous_call_site = ctx.call_site_span;
    if let Some(description) = guard_description {
        ctx.call_description = Some(description);
        ctx.call_site_span = Some(span);
        ctx.scalar_guards_unrecorded = true;
    }
    let values = dynamic_spreads::lower_user_call_args(ctx, signature, args, "");
    ctx.scalar_guards_unrecorded = false;
    ctx.call_description = previous_description;
    ctx.call_guard_dispatch = previous_dispatch;
    ctx.call_site_span = previous_call_site;
    values
}

/// Lowers a closure variable call.
pub(super) fn lower_closure_call(ctx: &mut LoweringContext<'_, '_>, var: &str, args: &[Expr], expr: &Expr) -> LoweredValue {
    if let Some(value) = lower_invokable_object_variable_call(ctx, var, args, expr) {
        return value;
    }
    let mut result_type = None;
    let mut instance_signature = None;
    let mut instance_return_alias = ReturnArgAlias::Unknown;
    // The `Class::method` the scalar-parameter checks name for a bound method callable.
    let mut instance_guard_description = None;
    let mut tracked_instance_descriptor_spread = false;
    // The receiver's static class and the method of a bound method callable.
    let mut bound_method = None;
    let mut may_run_override = false;
    let descriptor_signature = ctx.callable_param_signature(var).cloned();
    if let Some(target) = ctx.static_callable_local(var) {
        result_type = Some(static_callable_return_type(ctx, &target));
        instance_signature = instance_callable_signature(&target).cloned();
        if let StaticCallableBinding::InstanceMethod { class_name, method, .. } = &target {
            instance_guard_description = instance_callable_guard_description(ctx, &target);
            bound_method = Some((class_name.clone(), method.clone()));
            may_run_override = instance_callable_may_run_override(ctx, &target);
            // An override can return an argument the static class's method does not, so the
            // alias summary of the latter says nothing about an overridden call.
            if !may_run_override {
                instance_return_alias = class_method_return_arg_alias(
                    ctx,
                    class_name,
                    &php_symbol_key(method),
                )
                .unwrap_or(ReturnArgAlias::Unknown);
            }
        }
        tracked_instance_descriptor_spread = matches!(
            target,
            StaticCallableBinding::InstanceMethod {
                direct_call: true,
                ..
            }
        ) && instance_callable_args_need_descriptor_binder(ctx, args);
        if !tracked_instance_descriptor_spread {
            if let Some(value) = lower_closure_call_keeping_captures(ctx, var, &target, args, expr) {
                return value;
            }
            if let Some(value) = lower_static_callable_call(ctx, target, args, expr) {
                return value;
            }
        }
    }
    let callable = ctx.load_local(var, Some(expr.span));
    let callable = super::declared_callables::normalize_declared_callable(ctx, callable, expr.span);
    let result_type = result_type
        .or_else(|| {
            descriptor_signature
                .as_ref()
                .map(|sig| descriptor_invoker_result_type(Some(sig)))
        })
        .unwrap_or_else(|| dynamic_callable_result_type(ctx, callable.value, expr));
    if tracked_instance_descriptor_spread {
        return lower_call_user_func_descriptor_invoke_from_value(
            ctx,
            callable,
            args,
            instance_signature.as_ref(),
            expr,
            false,
        );
    }
    // Reference parameters need the caller's storage in the layout the parameter is compiled for,
    // which only a typed method call on the captured receiver prepares.
    if let Some((class_name, method)) = bound_method.as_ref().filter(|_| {
        instance_signature.as_ref().is_some_and(|sig| sig.ref_params.iter().any(|by_ref| *by_ref))
    }) {
        return super::bound_reference_calls::lower_bound_reference_call(
            ctx, callable, class_name, method, args, result_type, expr,
        );
    }
    if instance_signature.is_none() || may_run_override {
        // An argument can clear or replace the variable that lends the descriptor, so the call
        // takes its own reference first, as PHP does when it selects the closure.
        let mut callable = if args.iter().all(super::forward_static_calls::has_no_side_effects) {
            root_descriptor_callback(ctx, callable, result_type, expr.span)
        } else {
            root_descriptor_callback_across_arguments(ctx, callable, result_type, expr.span)
        };
        // A parameter's inferred signature can describe a different caller's callback.
        // XML read context must use the descriptor actually selected at this invocation.
        // An override keeps the passing modes of the method it replaces, so the static class's
        // signature still says that every argument here is passed by value.
        let argument_signature = descriptor_signature.as_ref().or(instance_signature.as_ref());
        let arg_container = if argument_signature.is_some()
            && !args.iter().any(|arg| may_be_native_selection_reference_argument(ctx, arg))
        {
            lower_descriptor_invoker_arg_container_for_call_user_func(
                ctx,
                args,
                argument_signature,
                true,
                expr.span,
            )
        } else {
            lower_untyped_descriptor_invoker_arg_container_for_callable(ctx, &mut callable, args, expr.span)
        };
        return emit_callable_descriptor_invoke(ctx, callable, arg_container, false, expr.span);
    }
    let result_staging = prepublish_user_call_result(
        ctx,
        instance_signature.as_ref(),
        &instance_return_alias,
        &result_type,
        expr.span,
    );
    let reference_property_guard_mark = ctx.reference_property_guards.len();
    begin_call_argument_evaluation(ctx);
    let mut arg_values = lower_bound_method_args(
        ctx, instance_signature.as_ref(), args, instance_guard_description, expr.span,
    );
    let evaluation_intermediates = finish_call_argument_evaluation(ctx, &mut arg_values);
    let roots = root_user_call_operands(
        ctx,
        &mut arg_values,
        instance_signature.as_ref(),
        &instance_return_alias,
        &result_type,
        expr.span,
    );
    let mut operands = vec![callable.value];
    operands.extend(arg_values.iter().copied());
    // A first-class `__construct` callable is opaque at this point; php-src binds the
    // invocation site's `strict_types`, so publish it after the arguments are evaluated.
    super::object_construction::publish_call_strictness(ctx, expr.span);
    let call = ctx.emit_value(
        Op::ClosureCall,
        operands,
        callable_profile_immediate(),
        result_type,
        Op::ClosureCall.default_effects(),
        Some(expr.span),
    );
    stage_call_result(ctx, result_staging.as_ref(), call, expr.span);
    super::enum_argument_guards::drain_reference_property_guards(
        ctx,
        reference_property_guard_mark,
        expr.span,
    );
    release_owned_call_arg_temporaries_with_roots(
        ctx,
        &arg_values,
        Some(call.value),
        &instance_return_alias,
        instance_signature.as_ref(),
        &roots,
        expr.span,
    );
    retire_call_argument_intermediates(ctx, &evaluation_intermediates);
    take_prepublished_call_result(ctx, result_staging, call, expr.span)
}

/// Lowers a direct `$closure(...)` call whose arguments may drop the closure being called.
///
/// The direct call passes the captured values the closure's descriptor retains. PHP selects the
/// closure before it evaluates the arguments, so `$f($f = null)`, or an argument call that clears
/// the global `$f`, must not free those captures before the body reads them. The descriptor is
/// therefore retained in an unwind-visible slot from before the arguments until the call
/// returns, which is also where PHP drops the last reference to such a closure.
///
/// Returns `None` before emitting anything when the call needs no such owner or is not direct.
fn lower_closure_call_keeping_captures(
    ctx: &mut LoweringContext<'_, '_>,
    var: &str,
    target: &StaticCallableBinding,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    let StaticCallableBinding::Closure { captures, .. } = target else {
        return None;
    };
    let borrows_captures = captures.iter().any(|capture| {
        Ownership::php_type_needs_lifetime_tracking(&ctx.builder.value_php_type(capture.value))
    });
    if !borrows_captures
        || args.iter().all(super::forward_static_calls::has_no_side_effects)
        || !static_callable_call_lowers_directly(ctx, target)
        || !crate::ir_lower::loop_closures::direct_call_is_eligible(ctx, target, args, expr.span)
    {
        return None;
    }
    // Retiring the descriptor can run destructors that throw, so the result is staged outside it.
    let result_staging = prepublish_static_callable_call_result(ctx, target, expr.span);
    let callable = ctx.load_local(var, Some(expr.span));
    let (_, descriptor_owner) = root_value_for_later_use(ctx, callable, expr.span);
    let value = lower_static_callable_call(ctx, target.clone(), args, expr)
        .expect("a directly callable static binding lowers its call");
    stage_call_result(ctx, result_staging.as_ref(), value, expr.span);
    if let Some(slot) = descriptor_owner {
        retire_owned_call_operand(ctx, slot, expr.span);
    }
    Some(take_prepublished_call_result(ctx, result_staging, value, expr.span))
}

/// Returns whether a tracked instance callable has an unpack source the direct ABI cannot bind.
///
/// The split is by physical storage, not by PHP type. A physically indexed `Array(_)` source
/// carries dense positional keys by construction, and a static associative literal names its
/// parameters at compile time, so both already have signature-aware direct lowering. Every other
/// shape must take the descriptor walk: a declared `array` parameter is boxed Mixed storage whose
/// runtime string keys PHP binds by parameter NAME, and a Traversable must be expanded through
/// `getIterator()`. Neither can be passed as one method operand without changing PHP semantics.
fn instance_callable_args_need_descriptor_binder(
    ctx: &LoweringContext<'_, '_>,
    args: &[Expr],
) -> bool {
    args.iter().any(|arg| match &arg.kind {
        ExprKind::Spread(source) => {
            indexed_spread_source_type(ctx, source).is_none()
                && !matches!(source.kind, ExprKind::ArrayLiteralAssoc(_))
        }
        _ => false,
    })
}

/// Lowers `$object(...)` when the local object has an `__invoke` method.
pub(super) fn lower_invokable_object_variable_call(
    ctx: &mut LoweringContext<'_, '_>,
    var: &str,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    let object = Expr::new(ExprKind::Variable(var.to_string()), expr.span);
    lower_invokable_object_expr_call(ctx, &object, args, expr)
}

/// Lowers invokable object calls through the normal method-call path.
pub(super) fn lower_invokable_object_expr_call(
    ctx: &mut LoweringContext<'_, '_>,
    callee: &Expr,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    if !is_invokable_object_expr(ctx, callee) {
        return None;
    }
    Some(lower_method_call(
        ctx,
        callee,
        "__invoke",
        args,
        Op::MethodCall,
        expr,
        true,
    ))
}

/// Returns true when an expression is known to evaluate to an object with `__invoke`.
pub(super) fn is_invokable_object_expr(
    ctx: &LoweringContext<'_, '_>,
    callee: &Expr,
) -> bool {
    instance_callable_object_class(ctx, callee)
        .and_then(|class_name| class_method_signature(ctx, &class_name, "__invoke"))
        .is_some()
}

/// Lowers a direct call to a statically typed `FFI\CData` function pointer.
///
/// php-src's CData `get_closure` handler makes a function-pointer CData callable, so
/// `$fn(...)` must invoke the bridge instead of the generic descriptor path.
fn lower_ffi_cdata_direct_call(
    ctx: &mut LoweringContext<'_, '_>,
    callee: &Expr,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    if !super::callable_probes::is_ffi_cdata_expr(ctx, callee)
        || !ctx.classes.contains_key("FFI\\CData")
        || crate::types::call_args::has_named_args(args)
        || args.iter().any(is_spread_arg)
    {
        return None;
    }
    // Park the evaluated function pointer in a local so the synthesized helper call reads it
    // once, then hand the positional arguments to the prelude's CData invoker.
    let callback = lower_expr(ctx, callee);
    let callback_ty = ctx.builder.value_php_type(callback.value).codegen_repr();
    let temp = crate::names::generated_local_name(&format!(
        "__elephc_ffi_callback_{}_{}",
        expr.span.line, expr.span.col
    ));
    ctx.declare_local(&temp, callback_ty.clone());
    ctx.store_local(&temp, callback, callback_ty, Some(expr.span));
    let callee = Expr::new(ExprKind::Variable(temp), expr.span);
    let args_array = Expr::new(ExprKind::ArrayLiteral(args.to_vec()), expr.span);
    let call = Expr::new(
        ExprKind::StaticMethodCall {
            receiver: StaticReceiver::Named(Name::from("FFI".to_string())),
            method: "__elephc_invoke_array".to_string(),
            args: vec![callee, args_array],
        },
        expr.span,
    );
    Some(lower_expr(ctx, &call))
}

/// Lowers an expression call.
pub(super) fn lower_expr_call(ctx: &mut LoweringContext<'_, '_>, callee: &Expr, args: &[Expr], expr: &Expr) -> LoweredValue {
    if let Some(value) = lower_invokable_object_expr_call(ctx, callee, args, expr) {
        return value;
    }
    if let Some(value) = lower_ffi_cdata_direct_call(ctx, callee, args, expr) {
        return value;
    }
    if let Some(value) = lower_first_class_callable_expr_call(ctx, callee, args, expr) {
        return value;
    }
    if let Some(value) = lower_literal_callable_array_expr_call(ctx, callee, args, expr) {
        return value;
    }
    if let Some(callback) = static_call_user_func_callback(ctx, callee) {
        if let Some(value) = lower_static_callable_call(ctx, callback, args, expr) {
            return value;
        }
    }
    if let Some(callback) = static_assignment_callable_target(ctx, callee) {
        lower_expr(ctx, callee);
        if let Some(value) = lower_static_callable_call(ctx, callback, args, expr) {
            return value;
        }
    }
    // `Closure::bind(fn &() => $this->prop, $obj, $obj)()` invokes the bound closure. Lower it
    // as a direct call to the closure with `$obj` boxed as its `$this` capture, so a
    // by-reference return passes the property's ref-cell pointer through (the generic runtime
    // descriptor invoker boxes results and cannot).
    if let Some(value) = lower_bound_closure_immediate_call(ctx, callee, args, expr) {
        return value;
    }
    // A pending binding describes the expression lowered last. Only a callee that can itself
    // produce one (a closure literal or a rebinding call) may hand it to this call; a binding
    // left by an earlier statement or by a closure passed as an argument inside the callee
    // (`keep(fn () => 1)()`, `describe(fn ...); keep("x")("y")`) must not select the target.
    ctx.clear_pending_static_callable_result();
    let lowered_callee = lower_expr(ctx, callee);
    if !callee_may_publish_static_binding(callee) {
        ctx.clear_pending_static_callable_result();
    }
    // An immediately-invoked closure literal (`(fn &() => …)()`) registers its static
    // callable binding while lowering. Call it directly through the static-callable path
    // (as `$f()` does) so the closure body's signature — including a by-reference return —
    // drives the call instead of the generic descriptor-invoke path, which cannot return
    // every result type.
    //
    // The direct call passes the closure's captured values, not its descriptor, so that
    // descriptor is unused by the invocation, but it is what keeps a captured environment
    // alive, and it must not be leaked either. Publish it for the duration of the call and
    // retire it afterwards, which also covers a throw from an argument or from the callee.
    // The binding is checked for direct callability first, so no instruction is emitted for
    // a call that then has to fall back to the descriptor path below.
    if let Some(target) = ctx.take_pending_static_callable_result() {
        if static_callable_call_lowers_directly(ctx, &target) {
            // Retiring the descriptor destroys the captured environment, which runs PHP
            // destructors that can throw into a catch in this same frame. The call's own owned
            // result is staged in a record published OUTSIDE the descriptor record, so it is
            // retired exactly once by that unwind instead of being stranded.
            let result_staging =
                prepublish_static_callable_call_result(ctx, &target, expr.span);
            let (_, descriptor_owner) = root_owned_call_operand(ctx, lowered_callee, expr.span);
            let value = lower_static_callable_call(ctx, target, args, expr)
                .expect("a directly callable static binding lowers its call");
            stage_call_result(ctx, result_staging.as_ref(), value, expr.span);
            if let Some(slot) = descriptor_owner {
                retire_owned_call_operand(ctx, slot, expr.span);
            }
            return take_prepublished_call_result(ctx, result_staging, value, expr.span);
        }
    }
    let lowered_callee =
        super::declared_callables::normalize_declared_callable(ctx, lowered_callee, expr.span);
    let result_type = dynamic_callable_result_type(ctx, lowered_callee.value, expr);
    let mut lowered_callee = root_descriptor_callback(ctx, lowered_callee, result_type, expr.span);
    let arg_container = lower_untyped_descriptor_invoker_arg_container_for_callable(ctx, &mut lowered_callee, args, expr.span);
    emit_callable_descriptor_invoke(ctx, lowered_callee, arg_container, false, expr.span)
}

/// Returns whether lowering `callee` itself can publish the static binding of its result: a
/// closure literal or first-class callable (also through an assignment), or a
/// `Closure::bind` / `->bindTo()` rebinding of one.
fn callee_may_publish_static_binding(callee: &Expr) -> bool {
    match &callee.kind {
        ExprKind::Closure { .. } | ExprKind::FirstClassCallable(_) => true,
        // `($f = function () {...})()` evaluates to the assigned closure.
        ExprKind::Assignment { value, .. } => callee_may_publish_static_binding(value),
        ExprKind::StaticMethodCall { method, .. } => php_symbol_key(method) == "bind",
        ExprKind::MethodCall { method, .. } => php_symbol_key(method) == "bindto",
        _ => false,
    }
}

/// Recognizes the parser's internal `call_user_func([$object, $method], ...)`
/// desugaring for ordinary dynamic method syntax without changing explicit calls.
pub(super) fn lower_desugared_dynamic_method_call(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    if php_symbol_key(name.trim_start_matches('\\')) != "call_user_func" {
        return None;
    }
    let callback = args.first()?;
    if callback.span != expr.span {
        return None;
    }
    let ExprKind::ArrayLiteral(items) = &callback.kind else {
        return None;
    };
    let [object, method] = items.as_slice() else {
        return None;
    };
    Some(lower_dynamic_method_expr_call(
        ctx,
        object,
        method,
        &args[1..],
        expr,
    ))
}

/// Lowers `$object->{$method}(...)` as a dynamic method call, preserving PHP's
/// receiver/name evaluation before the null check and lazy argument evaluation.
pub(super) fn lower_dynamic_method_expr_call(
    ctx: &mut LoweringContext<'_, '_>,
    object: &Expr,
    method: &Expr,
    args: &[Expr],
    expr: &Expr,
) -> LoweredValue {
    let object_expr = object;
    let cdata_receiver = super::callable_probes::is_ffi_cdata_expr(ctx, object_expr);
    let may_hold_cdata = super::callable_probes::may_hold_ffi_cdata(ctx, object_expr);
    let object = lower_expr(ctx, object_expr);
    let method = lower_expr(ctx, method);
    let method_type = ctx.builder.value_php_type(method.value);
    let method_name = ctx.declare_hidden_temp(method_type.clone());
    store_value_into_temp(ctx, &method_name, method_type, method, expr.span);
    if cdata_receiver
        && crate::strict_php::current_source_mode() != crate::source::SourceMode::Internal
    {
        crate::ir_lower::expr::nullable_method_calls::release_owning_receiver_temporary(
            ctx,
            object,
            expr.span,
        );
        return crate::ir_lower::stmt::lower_throw_access_error_expr_as(
            ctx,
            "Object of type FFI\\CData does not support method calls",
            expr.span,
            PhpType::Mixed,
        );
    }
    let method_expr = Expr::new(ExprKind::Variable(method_name), expr.span);
    if may_hold_cdata
        && ctx.classes.contains_key("FFI\\CData")
        && crate::strict_php::current_source_mode() != crate::source::SourceMode::Internal
    {
        return lower_mixed_cdata_dynamic_method_call(ctx, object, &method_expr, args, expr);
    }
    let object_type = ctx.builder.value_php_type(object.value).codegen_repr();
    if !matches!(object_type, PhpType::Object(_))
        && !value_is_nullable(ctx, object.value)
        && !value_may_carry_container_miss(ctx, object.value)
    {
        return lower_dynamic_method_call_with_receiver(ctx, object, &method_expr, args, expr);
    }
    lower_nullable_dynamic_method_expr_call(ctx, object, &method_expr, args, expr)
}

/// Branches a dynamic method call whose `mixed` receiver may hold CData.
///
/// The receiver and method name are already evaluated. A CData receiver raises php-src's
/// method-call Error; every other value keeps the ordinary callable-array dispatch.
pub(super) fn lower_mixed_cdata_dynamic_method_call(
    ctx: &mut LoweringContext<'_, '_>,
    object: LoweredValue,
    method: &Expr,
    args: &[Expr],
    expr: &Expr,
) -> LoweredValue {
    let object_ty = ctx.builder.value_php_type(object.value).codegen_repr();
    let object_local = ctx.declare_hidden_temp(object_ty.clone());
    let retained = crate::ir_lower::ownership::acquire_if_refcounted(ctx, object, Some(expr.span));
    ctx.store_local(&object_local, retained, object_ty, Some(expr.span));
    if ctx.value_is_owning_temporary(object) {
        crate::ir_lower::ownership::release_if_owned(ctx, object, Some(expr.span));
    }
    let class = ctx.intern_class_name("FFI\\CData");
    let probe = ctx.load_local(&object_local, Some(expr.span));
    let is_cdata = ctx.emit_value(
        Op::InstanceOf,
        vec![probe.value],
        Some(Immediate::Data(class)),
        PhpType::Bool,
        Op::InstanceOf.default_effects(),
        Some(expr.span),
    );
    let cdata_block = ctx.builder.create_named_block("dynamic_method.cdata", Vec::new());
    let call_block = ctx.builder.create_named_block("dynamic_method.call", Vec::new());
    let merge = ctx.builder.create_named_block("dynamic_method.merge", Vec::new());
    let temp = ctx.declare_owned_hidden_temp(PhpType::Mixed);
    ctx.builder.terminate(Terminator::CondBr {
        cond: is_cdata.value,
        then_target: cdata_block,
        then_args: Vec::new(),
        else_target: call_block,
        else_args: Vec::new(),
    });

    ctx.builder.position_at_end(cdata_block);
    let thrown = crate::ir_lower::stmt::lower_throw_access_error_expr_as(
        ctx,
        "Object of type FFI\\CData does not support method calls",
        expr.span,
        PhpType::Mixed,
    );
    store_value_into_temp(ctx, &temp, PhpType::Mixed, thrown, expr.span);
    branch_to(ctx, merge);

    ctx.builder.position_at_end(call_block);
    let receiver = ctx.load_local(&object_local, Some(expr.span));
    let call = super::nullable_method_calls::lower_dynamic_method_call_with_receiver(
        ctx, receiver, method, args, expr,
    );
    store_value_into_temp(ctx, &temp, PhpType::Mixed, call, expr.span);
    branch_to(ctx, merge);

    ctx.builder.position_at_end(merge);
    take_owned_temp(ctx, &temp, expr.span)
}

/// Splits a dynamic method call so a null receiver throws before lowering any
/// call argument, while the already evaluated runtime method name is preserved.
pub(super) fn lower_nullable_dynamic_method_expr_call(
    ctx: &mut LoweringContext<'_, '_>,
    object: LoweredValue,
    method: &Expr,
    args: &[Expr],
    expr: &Expr,
) -> LoweredValue {
    let fatal_block = ctx
        .builder
        .create_named_block("dynamic_method.null.fatal", Vec::new());
    let call_block = ctx
        .builder
        .create_named_block("dynamic_method.non_null.call", Vec::new());
    let is_null = ctx.emit_value(
        Op::IsNull,
        vec![object.value],
        None,
        PhpType::Bool,
        Op::IsNull.default_effects(),
        Some(expr.span),
    );
    ctx.builder.terminate(Terminator::CondBr {
        cond: is_null.value,
        then_target: fatal_block,
        then_args: Vec::new(),
        else_target: call_block,
        else_args: Vec::new(),
    });

    ctx.builder.position_at_end(fatal_block);
    terminate_dynamic_method_call_on_null(ctx, method, expr);

    ctx.builder.position_at_end(call_block);
    lower_dynamic_method_call_with_receiver(ctx, object, method, args, expr)
}

/// Throws a catchable PHP `Error` with the runtime dynamic method name.
pub(super) fn terminate_dynamic_method_call_on_null(
    ctx: &mut LoweringContext<'_, '_>,
    method: &Expr,
    expr: &Expr,
) {
    let prefix = Expr::new(
        ExprKind::StringLiteral("Call to a member function ".to_string()),
        expr.span,
    );
    let prefix_and_method = Expr::new(
        ExprKind::BinaryOp {
            left: Box::new(prefix),
            op: BinOp::Concat,
            right: Box::new(method.clone()),
        },
        expr.span,
    );
    let suffix = Expr::new(ExprKind::StringLiteral("() on null".to_string()), expr.span);
    let message = Expr::new(
        ExprKind::BinaryOp {
            left: Box::new(prefix_and_method),
            op: BinOp::Concat,
            right: Box::new(suffix),
        },
        expr.span,
    );
    let message = lower_expr(ctx, &message);
    let message = ctx.emit_value(
        Op::StrPersist,
        vec![message.value],
        None,
        PhpType::Str,
        Op::StrPersist.default_effects(),
        Some(expr.span),
    );
    ctx.emit_void(
        Op::ThrowErrorValue,
        vec![message.value],
        None,
        Op::ThrowErrorValue.default_effects(),
        Some(expr.span),
    );
    ctx.builder.terminate(Terminator::Unreachable);
}
