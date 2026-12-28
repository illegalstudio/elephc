//! Purpose:
//! Direct function and builtin call lowering.
//!
//! Called from:
//! - `crate::ir_lower::expr`.
//!
//! Key details:
//! - Preserves source-order evaluation, EIR typing, effects, and ownership contracts.

use super::*;

/// Lowers a direct function, builtin, or extern call.
pub(super) fn lower_function_call(ctx: &mut LoweringContext<'_, '_>, name: &Name, args: &[Expr], expr: &Expr) -> LoweredValue {
    // An int-keyed hash read positionally (`...$a`, `vsprintf($f, $a)`) passes its values.
    let rewritten = super::int_keyed_hash_adapters::rewrite_function_call_args(ctx, name.as_str(), args);
    let args = rewritten.as_deref().unwrap_or(args);
    let value = lower_function_call_unviewed(ctx, name, args, expr);
    // `assert_options()` and the ini wrappers can store an `assert.callback` callback, which
    // the code that stored it binds to a descriptor right away.
    let value = super::assert_callback::bind_after_call(ctx, name.as_str(), value, expr.span);
    // A call returning a promotable `array<int>` may hand back hash storage; where the checker
    // typed the result as a whole value, it takes the kind-aware `array<mixed>` view. The result
    // is a fresh owner, so the conversion consumes it directly.
    let key = (ctx.loop_storage_scope.clone(), expr.span);
    let viewed = ctx.promotable_arrays.call_views.contains(&key)
        && !ctx.promotable_arrays.raw_sites.contains(&key);
    if viewed
        && matches!(ctx.builder.value_php_type(value.value).codegen_repr(),
            PhpType::Array(element) if element.codegen_repr() == PhpType::Int)
    {
        return ctx.emit_value(
            Op::ArrayToMixed,
            vec![value.value],
            None,
            PhpType::Array(Box::new(PhpType::Mixed)),
            Op::ArrayToMixed.default_effects(),
            Some(expr.span),
        );
    }
    value
}

/// Lowers a function call without the promotable-result view `lower_function_call` applies.
pub(super) fn lower_function_call_unviewed(ctx: &mut LoweringContext<'_, '_>, name: &Name, args: &[Expr], expr: &Expr) -> LoweredValue {
    if let Some(value) = constants::lower_silenced_constant_deprecation_call(ctx, name, expr) {
        return value;
    }
    let prepared_define_args = constants::register_static_define_call(ctx, name, args);
    let args = prepared_define_args.as_deref().unwrap_or(args);
    if let Some(value) = constants::lower_static_defined_call(ctx, name, args, expr) {
        return value;
    }
    if let Some(value) = constants::lower_static_constant_call(ctx, name, args, expr) {
        return value;
    }
    // A generic call names its TEMPLATE in the source; the checker already decided which
    // monomorphic instantiation this particular call resolves to, from argument types lowering
    // cannot consult before it has a signature. Swap in that name before anything else looks at
    // it, so every path below — the introspection shortcuts included — sees an ordinary user
    // function.
    // Keyed by the body's loop-storage scope, which the checker spells the same way; the EIR
    // owner name differs from it inside a closure (`__eir_closure_…`).
    let instantiated = ctx
        .generic_call_sites
        .get(&(ctx.loop_storage_scope.clone(), expr.span))
        .cloned();
    let canonical = instantiated.as_deref().unwrap_or_else(|| name.as_str());
    // Filter functions keep mixed parameters so weak-mode coercion can stay at runtime. A file
    // that declared strict_types gets the wrapper that validates the PHP signature before the
    // weak implementation runs. The wrapper itself is internal source, so its own call back into
    // the public function is not rewritten again.
    let canonical = if crate::source::current_strict_types() {
        crate::filter_prelude::strict::wrapper_name(canonical).unwrap_or(canonical)
    } else {
        canonical
    };
    // `forward_static_call*()` is `call_user_func*()` unless its static method callback keeps
    // the caller's called class.
    let forwarded_args;
    let (canonical, args) = match super::forward_static_calls::lower_forward_static_call(ctx, canonical, args, expr) {
        super::forward_static_calls::ForwardStaticCall::Lowered(value) => return value,
        super::forward_static_calls::ForwardStaticCall::AsCallUserFunc(equivalent, positional) => {
            forwarded_args = positional;
            (equivalent, forwarded_args.as_slice())
        }
        super::forward_static_calls::ForwardStaticCall::NotForwarding => (canonical, args),
    };
    if let Some(value) = lower_class_introspection(ctx, canonical, args, expr) {
        return value;
    }
    if let Some(value) = lower_get_defined_vars(ctx, canonical, args, expr) {
        return value;
    }
    if let Some(value) = lower_lazy_isset(ctx, canonical, args, expr) {
        return value;
    }
    if let Some(value) = lower_lazy_empty(ctx, canonical, args, expr) {
        return value;
    }
    if let Some(value) = lower_desugared_dynamic_method_call(ctx, canonical, args, expr) {
        return value;
    }
    if let Some(value) = lower_static_call_user_func(ctx, canonical, args, expr) {
        return value;
    }
    if let Some(value) = lower_dynamic_call_user_func(ctx, canonical, args, expr) {
        return value;
    }
    if let Some(value) = lower_dynamic_call_user_func_array(ctx, canonical, args, expr) {
        return value;
    }
    if let Some(value) = lower_register_shutdown_function(ctx, canonical, args, expr) {
        return value;
    }
    if let Some(value) = lower_register_tick_function(ctx, canonical, args, expr) {
        return value;
    }
    if let Some(value) = lower_unregister_tick_function(ctx, canonical, args, expr) {
        return value;
    }
    if let Some(value) = boxed_user_sort::lower_boxed_usort(ctx, canonical, args, expr) {
        return value;
    }
    if let Some(value) = exact_array_builtins::lower_in_place_call(ctx, canonical, args, expr) {
        return value;
    }
    // A mutating builtin whose by-reference array argument is a property, static property, or
    // container element is rewritten to `$tmp = <place>; f($tmp, ...); <place> = $tmp;` before
    // any builtin fast path runs, so the rewritten call reaches the local-variable
    // by-reference lowering that actually stores the copy-on-write result back.
    if let Some(value) = ref_place_args::lower_builtin_ref_place_call(ctx, name, args, expr) {
        return value;
    }
    if php_symbol_key(canonical.trim_start_matches('\\')) == "mb_convert_variables"
        && args.iter().any(is_spread_arg)
        && !ctx.functions.contains_key(canonical)
        && !ctx.extern_functions.contains_key(canonical)
    {
        let callback = Expr::new(ExprKind::StringLiteral("mb_convert_variables".to_string()), expr.span);
        let sig = crate::types::first_class_callable_builtin_sig_with_semantics("mb_convert_variables", ctx.semantic_profile);
        return lower_call_user_func_descriptor_invoke(ctx, &callback, args, sig.as_ref(), expr)
            .expect("mb_convert_variables descriptor invocation");
    }
    if let Some(value) = lower_static_array_map(ctx, canonical, args, expr) {
        return value;
    }
    if let Some(value) = lower_static_array_walk(ctx, canonical, args, expr) {
        return value;
    }
    if let Some(value) = lower_reduce_sum(ctx, canonical, args, expr) {
        return value;
    }
    if let Some(value) = lower_count_explode(ctx, canonical, args, expr) {
        return value;
    }
    if let Some(value) = lower_map_sum_add_declared_int(ctx, canonical, args, expr) {
        return value;
    }
    if let Some(value) = lower_map_sum_add(ctx, canonical, args, expr) {
        return value;
    }
    if let Some(value) = lower_filter_count_mod(ctx, canonical, args, expr) {
        return value;
    }
    if let Some(value) = lower_array_element_type_check(ctx, canonical, args, expr) {
        return value;
    }
    if php_symbol_key(canonical.trim_start_matches('\\')) == "unset" {
        if let Some(value) = lower_unset_locals(ctx, args, expr) {
            return value;
        }
    }
    if let Some(value) = lower_static_settype(ctx, canonical, args, expr) {
        return value;
    }
    if let Some(value) = array_push_spread::lower_array_push_spread(ctx, name, args, expr) {
        return value;
    }
    if let Some(value) = lower_static_array_push(ctx, canonical, args, expr) {
        return value;
    }
    if let Some(value) = lower_array_internal_pointer(ctx, canonical, args, expr) {
        return value;
    }
    if let Some(value) = lower_static_is_callable(ctx, canonical, args, expr) {
        return value;
    }
    if let Some(value) = lower_eval_function_probe(ctx, canonical, args, expr) {
        return value;
    }
    if let Some(value) = lower_eval_class_probe(ctx, canonical, args, expr) {
        return value;
    }
    // A user function may share a compiler-only builtin's name; the compiler's own synthesized
    // calls (no source span, inside the built-in `ArrayObject` methods) still reach the builtin.
    // Other synthesized calls, such as `ReflectionFunction::invoke()`, name the user function.
    let extension_builtin = source_prefers_extension_builtin(canonical)
        || (!expr.span.is_from_source()
            && ctx.current_class.as_deref().is_some_and(|class| {
                php_symbol_key(class.trim_start_matches('\\')) == "arrayobject"
            })
            && crate::types::checker::builtins::catalog::compiler_only_builtin(canonical));
    let sig = call_signature(ctx, canonical, extension_builtin);
    let is_extern = ctx.extern_functions.contains_key(canonical);
    let is_user_function = ctx.functions.contains_key(canonical) && !extension_builtin;
    if is_user_function {
        if let Some(signature) = sig.as_ref() {
            if let Some(rewrite) =
                ref_place_args::rewrite_direct_function_property_ref_args(ctx, signature, args)
            {
                let previous = ctx.call_description.replace(canonical.to_string());
                let previous_call_site = ctx.call_site_span.replace(expr.span);
                let result = lower_function_call(ctx, name, &rewrite.args, expr);
                ctx.call_description = previous;
                ctx.call_site_span = previous_call_site;
                ref_place_args::finish_ref_place_rewrite(ctx, rewrite, expr.span);
                return result;
            }
        }
    }
    if !is_extern && !is_user_function {
        if let Some(call) = super::prepared_builtin_refs::lower_dynamic_place_call(
            ctx, canonical, sig.as_ref(), args, expr, ctx.builtin_source_mode(),
        ) { return call; }
        if let Some(call) = lower_packed_builtin_call(ctx, canonical, sig.as_ref(), args, expr, ctx.builtin_source_mode()) {
            return call;
        }
        if let Some(call) = variadic_builtin_spread::lower_variadic_builtin_spread(
            ctx, canonical, sig.as_ref(), args, expr,
        ) {
            return call;
        }
    }
    // A by-reference-returning callee hands back a lease that has to survive this caller's own
    // cleanup, so its staging is published before the arguments are evaluated. Only the direct
    // user-call branch below transfers a cell; an extern, builtin or eval-dispatched call with
    // the same name returns an ordinary value and must not publish a record nothing retires.
    let reference_staging = if is_user_function && !is_extern {
        begin_reference_return_call(ctx, sig.as_ref(), expr.span)
    } else {
        None
    };
    // A fresh owned result is owned by nothing the unwind chain can see while the argument
    // roots, the evaluation intermediates and their PHP destructors retire, so its staging is
    // published here too, OUTSIDE every root those steps publish. `call_return_type` reads the
    // signature alone, so the type declared here is the exact type the call is emitted with.
    let user_return_alias = is_user_function.then(|| {
        ctx.return_alias_summaries
            .function(canonical)
            .cloned()
            .unwrap_or(ReturnArgAlias::Unknown)
    });
    let result_staging = match (is_user_function && !is_extern, user_return_alias.as_ref()) {
        (true, Some(return_alias)) => prepublish_user_call_result(
            ctx,
            sig.as_ref(),
            return_alias,
            &call_return_type(ctx, canonical, &[]),
            expr.span,
        ),
        _ => None,
    };
    // A by-value object parameter can reject a `Class|false`/`Class|null` argument at
    // binding time. Name the callee here so that guard's TypeError uses PHP's
    // `take(): Argument #1 ...` spelling instead of the generic `call()` fallback.
    // An extern's arguments clear any enclosing user call's name: its declared parameters
    // bind through the C ABI and are never checked by the PHP scalar parameter guard.
    let previous_call_site = ctx.call_site_span.replace(expr.span);
    let previous_description = if is_user_function {
        Some(ctx.call_description.replace(canonical.to_string()))
    } else if is_extern {
        Some(ctx.call_description.take())
    } else {
        None
    };
    let reference_property_guard_mark = ctx.reference_property_guards.len();
    begin_call_argument_evaluation(ctx);
    if !is_extern && !is_user_function
        && matches!(
            php_symbol_key(canonical.trim_start_matches('\\')).as_str(),
            "array_walk" | "array_walk_recursive"
        )
    {
        if let Some(arg) = args.first() {
            let arg = match &arg.kind {
                ExprKind::NamedArg { value, .. } => value.as_ref(),
                _ => arg,
            };
            if let ExprKind::Variable(name) = &arg.kind {
                super::call_arg_coercion::box_heap_element_array_local(ctx, name, arg.span);
            }
        }
    }
    if is_user_function {
        ctx.call_argument_evaluation_scopes.last_mut().expect("call argument scope")
            .live_property_reference_arguments = !args.iter().any(is_spread_arg);
    }
    let mut operands = if is_user_function {
        dynamic_spreads::lower_user_call_args(ctx, sig.as_ref(), args, canonical)
    } else if is_extern {
        lower_args_with_signature(ctx, sig.as_ref(), args)
    } else {
        lower_builtin_call_args(ctx, canonical, sig.as_ref(), args)
    };
    if !is_extern && !is_user_function {
        box_nullable_pointer_builtin_operands(ctx, sig.as_ref(), &mut operands, expr.span);
        box_object_builtin_operands(ctx, canonical, sig.as_ref(), &mut operands, expr.span);
        retype_array_push_values_for_pointer_storage(ctx, canonical, &mut operands, expr.span);
        boxed_iterable_source::unbox_boxed_iterator_source(
            ctx, canonical, &mut operands, expr.span,
        );
    }
    // A packed record address or a `null` passed where the signature (extern, builtin or user)
    // declares a pointer parameter becomes that pointer word; for `?ptr<T>` a null is the word
    // 0. The declared parameter type decides, never the name. By-reference parameters receive
    // the caller's storage instead.
    if let Some(signature) = sig.as_ref() {
        for (index, (operand, (_, expected))) in
            operands.iter_mut().zip(&signature.params).enumerate()
        {
            if signature.ref_params.get(index).copied().unwrap_or(false) {
                continue;
            }
            let value = lowered_value_from_id(ctx, *operand);
            *operand = ctx
                .retype_packed_address_for_pointer_sink(value, expected, Some(expr.span))
                .value;
        }
    }
    if let Some(previous) = previous_description {
        ctx.call_description = previous;
    }
    ctx.call_site_span = previous_call_site;
    let php_type = if is_extern || is_user_function {
        call_return_type(ctx, canonical, &operands)
    } else if let Some(php_type) =
        registry_builtin_result_type(ctx, canonical, args, &operands, expr.span)
    {
        php_type
    } else {
        call_return_type(ctx, canonical, &operands)
    };
    if is_extern {
        let evaluation_intermediates = finish_call_argument_evaluation(ctx, &mut operands);
        let data = ctx.intern_function_name(canonical);
        let call = ctx.emit_value(
            Op::ExternCall,
            operands.clone(),
            Some(Immediate::Data(data)),
            php_type,
            Op::ExternCall.default_effects(),
            Some(expr.span),
        );
        super::enum_argument_guards::drain_reference_property_guards(
            ctx,
            reference_property_guard_mark,
            expr.span,
        );
        // Extern string results are copied into independent PHP storage by the C ABI
        // adapter. Scalar and pointer results own no PHP argument storage either.
        release_owned_call_arg_temporaries(
            ctx,
            &operands,
            Some(call.value),
            &ReturnArgAlias::None,
            expr.span,
        );
        retire_call_argument_intermediates(ctx, &evaluation_intermediates);
        return call;
    }
    if is_user_function {
        let return_alias = user_return_alias
            .expect("a user function call resolved its return-alias summary before its arguments");
        let evaluation_intermediates = finish_user_call_argument_evaluation(ctx, &mut operands, &php_type);
        let roots = root_user_call_operands(
            ctx, &mut operands, sig.as_ref(), &return_alias, &php_type, expr.span,
        );
        let data = ctx.intern_function_name(canonical);
        let call = ctx.emit_value(
            Op::Call,
            operands.clone(),
            Some(Immediate::Data(data)),
            php_type,
            effects_lookup::user_call_effects(canonical),
            Some(expr.span),
        );
        ctx.invalidate_callable_user_function(canonical, sig.as_ref(), &operands);
        // Plain user calls release owned argument temporaries the same way method and
        // builtin calls do. The alias guard keeps a passthrough result (e.g. a function
        // that returns its own array argument typed `iterable`) from being freed.
        let call = finish_reference_return_call(
            ctx, call, sig.as_ref(), reference_staging.as_ref(), expr.span,
        );
        stage_call_result(ctx, result_staging.as_ref(), call, expr.span);
        super::enum_argument_guards::drain_reference_property_guards(
            ctx,
            reference_property_guard_mark,
            expr.span,
        );
        release_owned_call_arg_temporaries_with_roots(
            ctx, &operands, Some(call.value), &return_alias, sig.as_ref(), &roots, expr.span,
        );
        retire_call_argument_intermediates(ctx, &evaluation_intermediates);
        let call = take_prepublished_call_result(ctx, result_staging, call, expr.span);
        return finish_reference_return_value(ctx, call, reference_staging, expr.span);
    }
    if ctx.has_eval_barrier()
        && plain_positional_call_args(args)
        && canonical_builtin_function_name(canonical).is_none()
    {
        let evaluation_intermediates = finish_call_argument_evaluation(ctx, &mut operands);
        let dynamic_name = php_symbol_key(canonical.trim_start_matches('\\'));
        let data = ctx.intern_function_name(&dynamic_name);
        let call = ctx.emit_value(
            Op::EvalFunctionCall,
            operands,
            Some(Immediate::Data(data)),
            PhpType::Mixed,
            Op::EvalFunctionCall.default_effects(),
            Some(expr.span),
        );
        super::enum_argument_guards::drain_reference_property_guards(
            ctx,
            reference_property_guard_mark,
            expr.span,
        );
        retire_call_argument_intermediates(ctx, &evaluation_intermediates);
        return call;
    }
    let eval_literal = eval_literal_fragment(canonical, args);
    let evaluation_intermediates = finish_call_argument_evaluation(ctx, &mut operands);
    // Zend's direct positional implode fast path treats the operand as the array;
    // named, unpacked and callable invocations use the ordinary separator overload.
    let positional_implode = canonical_builtin_function_name(canonical).as_deref() == Some("implode")
        && args.len() == 1 && plain_positional_call_args(args);
    let call = emit_builtin_call_value_with_target(
        ctx, canonical, operands, php_type, expr.span, eval_literal,
        positional_implode.then_some(crate::ir::RuntimeCallTarget::PositionalImplode),
    );
    super::enum_argument_guards::drain_reference_property_guards(
        ctx,
        reference_property_guard_mark,
        expr.span,
    );
    retire_call_argument_intermediates(ctx, &evaluation_intermediates);
    let call = super::int_keyed_hash_adapters::reconcile_result(ctx, canonical, call, expr.span);
    super::int_keyed_hash_adapters::restore_pending_receiver_hash(ctx, expr.span);
    unbox_raw_word_builtin_result(ctx, call, expr.span)
}

/// Returns a boxed builtin result as the `?ptr<T>` or `buffer<T>` word the checker typed the
/// call as.
///
/// `array_pop()` and `array_shift()` hand every element out boxed, a pointer or buffer element
/// as an integer-like cell and the null word (or an empty array) as PHP null, while the checker
/// types a pointer element as `?ptr<T>` and a buffer element as `buffer<T>`. The box is cast
/// back to the word (null casts to 0: the null pointer, or the invalid buffer handle) so field
/// access, comparisons, `?ptr<T>` parameters and buffer element reads see the word.
fn unbox_raw_word_builtin_result(
    ctx: &mut LoweringContext<'_, '_>,
    call: LoweredValue,
    span: Span,
) -> LoweredValue {
    if span.line == 0 {
        return call;
    }
    let Some(checked) = ctx.builtin_call_types.get(&span).cloned() else {
        return call;
    };
    let raw_word = crate::types::is_nullable_pointer_type(&checked)
        || matches!(checked, PhpType::Buffer(_));
    if !raw_word || ctx.builder.value_php_type(call.value).codegen_repr() != PhpType::Mixed {
        return call;
    }
    let word = coerce_to_int_at_span(ctx, call, Some(span));
    ctx.emit_value(Op::Move, vec![word.value], None, checked, Op::Move.default_effects(), Some(span))
}


/// Retypes the values of an `array_push()` call into pointer storage, as `$a[] = ...` does.
///
/// The builtin is recognized by its runtime target, never its name. A packed record address
/// becomes the `ptr<T>` word, and `null` the word 0 when the receiver already stores pointers;
/// the receiver's own type decides, so a record address pushed into an `int` array is not
/// turned into a pointer slot.
fn retype_array_push_values_for_pointer_storage(
    ctx: &mut LoweringContext<'_, '_>,
    canonical: &str,
    operands: &mut [crate::ir::ValueId],
    span: Span,
) {
    let is_array_push = crate::builtins::registry::lookup(canonical.trim_start_matches('\\'))
        .is_some_and(|def| {
            matches!(
                def.spec.semantics.lowering,
                crate::builtins::semantics::BuiltinLowering::Runtime(
                    crate::ir::RuntimeCallTarget::Function(crate::ir::RuntimeFnId::ArrayPush)
                )
            )
        });
    let Some((receiver, values)) = operands.split_first_mut().filter(|_| is_array_push) else {
        return;
    };
    let container_ty = ctx.builder.value_php_type(*receiver);
    for value in values {
        let lowered = lowered_value_from_id(ctx, *value);
        *value = ctx
            .retype_value_for_container_element(&container_ty, lowered, Some(span))
            .value;
    }
}

/// Boxes each `?ptr<T>` operand a builtin binds to a by-value `mixed` parameter.
///
/// The boxer stores address 0 as PHP null and a live address as an integer, the Mixed shape
/// `json_encode`, `var_dump`, `serialize`, `is_numeric` and `intval` read a nullable value in.
/// Every route to a builtin (a direct call, a static callable such as `call_user_func`, a
/// variable function or a pipe) runs this, so they agree; the declared parameter type decides,
/// never the builtin's name. Operands past the declared parameters take a variadic last
/// parameter's type.
pub(super) fn box_nullable_pointer_builtin_operands(
    ctx: &mut LoweringContext<'_, '_>,
    sig: Option<&FunctionSig>,
    operands: &mut [crate::ir::ValueId],
    span: Span,
) {
    let Some(signature) = sig else {
        return;
    };
    for (index, operand) in operands.iter_mut().enumerate() {
        if signature.ref_params.get(index).copied().unwrap_or(false) {
            continue;
        }
        let expected = match signature.params.get(index) {
            Some((_, expected)) => expected,
            None if signature.variadic.is_some() => match signature.params.last() {
                Some((_, expected)) => expected,
                None => continue,
            },
            None => continue,
        };
        if expected.codegen_repr() != PhpType::Mixed {
            continue;
        }
        let value = lowered_value_from_id(ctx, *operand);
        if crate::types::is_nullable_pointer_type(&ctx.builder.value_php_type(value.value)) {
            *operand = ctx.box_value_as_mixed(value, PhpType::Mixed, Some(span)).value;
        }
    }
}

/// Boxes each by-value object argument of a builtin that binds its arguments itself at run
/// time (`RuntimeFnId::binds_arguments_at_runtime`).
///
/// That binding tests `Stringable`, calls `__toString()` and names a refused object's runtime
/// class from a boxed value, the form a `mixed` argument already has, so an object whose class
/// is known statically is boxed the same way. The box is an owned operand, released after the
/// call like the boxes of [`box_nullable_pointer_builtin_operands`], which every route to a
/// builtin also runs.
///
/// Boxing consumes the producer's reference, so an exception guard the argument evaluation put
/// on the object is removed first: left in place, a throw from the call would release that
/// reference a second time. The box takes over as the guarded operand, so the same throw
/// releases the box instead, and the post-call release unguards it like any other argument.
/// Each box's guard goes right after the guard of the nearest earlier guarded operand (or
/// heads the call's group), so a throw still releases the arguments in parameter order, as
/// php-src frees a call's arguments.
pub(super) fn box_object_builtin_operands(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    sig: Option<&FunctionSig>,
    operands: &mut [crate::ir::ValueId],
    span: Span,
) {
    let Some(signature) = sig.filter(|_| builtin_binds_arguments_at_runtime(name)) else {
        return;
    };
    ctx.begin_argument_guard_scope();
    for (index, operand) in operands.iter_mut().enumerate() {
        if !signature.ref_params.get(index).copied().unwrap_or(false)
            && matches!(ctx.builder.value_php_type(*operand).codegen_repr(), PhpType::Object(_))
        {
            ctx.unguard_call_argument(*operand, span);
            let value = lowered_value_from_id(ctx, *operand);
            let boxed = ctx.box_value_as_mixed(value, PhpType::Mixed, Some(span));
            ctx.guard_call_argument(boxed, index, span);
            *operand = boxed.value;
        } else {
            ctx.order_after_call_argument_guard(*operand, index);
        }
    }
    ctx.end_argument_guard_scope();
}

/// Returns whether the registry builtin `name` binds its arguments itself, at run time
/// (`RuntimeFnId::binds_arguments_at_runtime`).
pub(super) fn builtin_binds_arguments_at_runtime(name: &str) -> bool {
    crate::builtins::registry::lookup(name.trim_start_matches('\\')).is_some_and(|def| matches!(
        def.spec.semantics.lowering,
        crate::builtins::semantics::BuiltinLowering::Runtime(
            crate::ir::RuntimeCallTarget::Function(target)
                | crate::ir::RuntimeCallTarget::ProfiledFunction { target, .. },
        ) if target.binds_arguments_at_runtime()
    ))
}

/// Raises PHP's `Function NAME() is deprecated since V, REASON` for a registry builtin.
///
/// The contract's versioned deprecation is the source: it is raised when the selected PHP
/// profile is at or past that version, after the arguments were evaluated and before the
/// call runs, which is where php-src's `zend_deprecated_function()` sits. Prelude-provided
/// functions raise theirs from their own body and never reach this path.
fn emit_registry_builtin_deprecation(
    ctx: &mut LoweringContext<'_, '_>,
    def: &crate::builtins::registry::BuiltinDef,
    span: Span,
) {
    if ctx.builder.function().flags.suppress_builtin_deprecation {
        return;
    }
    let Some(message) = crate::builtins::registry::active_deprecation_message(
        def,
        crate::codegen_support::compile_php_version(),
    ) else {
        return;
    };
    super::emit_constant_deprecation(ctx, &message, span);
}

/// Converts an int, float or bool operand of a `Str -> Str` runtime builtin to a string.
///
/// The `UnaryString` targets (`strtoupper()`, `strrev()`, `addslashes()`, ...) have a fixed
/// `Str` parameter in EIR, while the argument coercion leaves scalar sources unconverted for
/// the runtime helpers that accept any scalar. The conversion is the one `(string)` emits, so
/// `strtoupper(1.5)` reads `"1.5"` as PHP's coercive mode does.
fn convert_unary_string_scalar_operand(
    ctx: &mut LoweringContext<'_, '_>,
    def: &crate::builtins::registry::BuiltinDef,
    operands: &mut [crate::ir::ValueId],
    span: Span,
) {
    if !matches!(
        def.spec.semantics.lowering,
        crate::builtins::semantics::BuiltinLowering::Runtime(
            crate::ir::RuntimeCallTarget::UnaryString(_)
        )
    ) {
        return;
    }
    let Some(operand) = operands.first_mut() else {
        return;
    };
    let source = ctx.builder.value_php_type(*operand).codegen_repr();
    if !matches!(source, PhpType::Int | PhpType::Float | PhpType::Bool) {
        return;
    }
    *operand = ctx
        .emit_value(
            Op::Cast,
            vec![*operand],
            Some(Immediate::CastTarget(IrType::Str)),
            PhpType::Str,
            Op::Cast.default_effects(),
            Some(span),
        )
        .value;
}

/// Emits a builtin call and releases owned temporary arguments after the call consumes them.
pub(super) fn emit_builtin_call_value(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    operands: Vec<crate::ir::ValueId>,
    php_type: PhpType,
    span: Span,
    eval_literal: Option<&str>,
) -> LoweredValue {
    let source_mode = ctx.builtin_source_mode();
    emit_builtin_call_value_with_source_mode(ctx, name, operands, php_type, span, eval_literal, source_mode)
}

/// Emits a builtin with a separate invocation contract while retaining physical argument semantics.
pub(super) fn emit_builtin_call_value_with_source_mode(
    ctx: &mut LoweringContext<'_, '_>, name: &str, operands: Vec<crate::ir::ValueId>,
    php_type: PhpType, span: Span, eval_literal: Option<&str>, source_mode: crate::source::SourceMode,
) -> LoweredValue {
    emit_builtin_call_value_with_source_mode_and_target(ctx, name, operands, php_type, span, eval_literal, source_mode, None)
}

/// Retains a positional overload target without dropping the caller's semantic source mode.
fn emit_builtin_call_value_with_target(
    ctx: &mut LoweringContext<'_, '_>, name: &str, operands: Vec<crate::ir::ValueId>,
    php_type: PhpType, span: Span, eval_literal: Option<&str>, target: Option<crate::ir::RuntimeCallTarget>,
) -> LoweredValue {
    let source_mode = ctx.builtin_source_mode();
    emit_builtin_call_value_with_source_mode_and_target(ctx, name, operands, php_type, span, eval_literal, source_mode, target)
}

/// Shares builtin operand ownership across semantic modes and source-selected overloads.
fn emit_builtin_call_value_with_source_mode_and_target(
    ctx: &mut LoweringContext<'_, '_>, name: &str, operands: Vec<crate::ir::ValueId>,
    php_type: PhpType, span: Span, eval_literal: Option<&str>, source_mode: crate::source::SourceMode,
    target: Option<crate::ir::RuntimeCallTarget>,
) -> LoweredValue {
    if eval_literal.is_none() {
        if let Some(def) = crate::builtins::registry::lookup(name) {
            emit_registry_builtin_deprecation(ctx, def, span);
            let mut operands = operands;
            convert_unary_string_scalar_operand(ctx, def, &mut operands, span);
            super::array_builtin_args::validate_typed_array_push_operands(ctx, def, &operands, span);
            let roots = root_non_aliasing_callback_operands(ctx, def, &mut operands, &php_type, span);
            // A builtin whose effects carry MAY_THROW can reach a codegen guard that jumps
            // straight to __rt_throw_current while these operands are still pure SSA. Pin them
            // in the unwind chain for the duration of the call so a caught guard releases them
            // exactly once instead of stranding them.
            let pins = pin_throwing_builtin_operands(ctx, def, &operands, &roots, &php_type, span, source_mode);
            let lowered = if let Some(target) = target {
                let value = ctx.emit_value(
                    Op::RuntimeCall, operands.clone(), Some(Immediate::RuntimeCall(target)),
                    php_type.clone(), crate::ir::RuntimeFnId::Implode.effects(), Some(span),
                );
                crate::builtins::semantics::LoweredBuiltinValue { value: value.value }
            } else {
                crate::builtins::semantics::lower_registry_call_with_source_mode(
                    ctx,
                    def,
                    &operands,
                    &php_type,
                    span,
                    source_mode,
                )
                .unwrap_or_else(|error| {
                    panic!(
                        "checked builtin {} failed backend-neutral EIR lowering at {}:{}: {}",
                        def.name,
                        span.line,
                        span.col,
                        error,
                    )
                })
            };
            let raw_call = LoweredValue {
                value: lowered.value,
                ir_type: ctx.builder.value_type(lowered.value),
            };
            // Substring and trim calls can return interior views into their source string. When source-order
            // evaluation transferred a pinned temporary into the final call operand, letting
            // that pin flow through the result would either leak its base allocation forever
            // or free an interior pointer. Persist the view before retiring the base owner so
            // the result has an ordinary independent string lifetime.
            let stabilizes_evaluation_pin = matches!(
                def.spec.semantics.lowering,
                crate::builtins::semantics::BuiltinLowering::Runtime(
                    crate::ir::RuntimeCallTarget::Function(crate::ir::RuntimeFnId::Substr
                        | crate::ir::RuntimeFnId::Trim | crate::ir::RuntimeFnId::Ltrim
                        | crate::ir::RuntimeFnId::Rtrim | crate::ir::RuntimeFnId::Chop)
                        | crate::ir::RuntimeCallTarget::ProfiledFunction {
                            target: crate::ir::RuntimeFnId::Substr | crate::ir::RuntimeFnId::Trim
                                | crate::ir::RuntimeFnId::Ltrim | crate::ir::RuntimeFnId::Rtrim
                                | crate::ir::RuntimeFnId::Chop,
                            ..
                        },
                ),
            ) && matches!(
                def.spec.semantics.result_ownership,
                crate::builtins::semantics::BuiltinResultOwnership::MayAliasArguments,
            ) && ctx.builder.value_php_type(raw_call.value).codegen_repr() == PhpType::Str
                && operands.first().is_some_and(|operand| {
                    value_is_call_argument_evaluation_pin(ctx, *operand)
                        || ctx.borrowed_string_call_operands.contains(operand)
                        || ctx.value_is_owning_mixed_string_cast(*operand)
                });
            let call = if stabilizes_evaluation_pin {
                ctx.emit_owned_value(
                    Op::StrPersist,
                    vec![raw_call.value],
                    None,
                    PhpType::Str,
                    Op::StrPersist.default_effects(),
                    Some(span),
                )
            } else {
                raw_call
            };
            // A lowering hook that ends in a min/max selection returns a detached copy of the
            // winner, whatever the builtin's static contract says about its other forms.
            let detached_copy = ctx.builder.value_defining_op(call.value) == Some(Op::MixedMinMax);
            // Consumers make lifetime decisions during lowering, before final
            // ownership refinement. In particular, Fresh strings already own
            // heap storage and must not be persisted again as concat scratch.
            if (detached_copy || matches!(
                def.spec.semantics.result_ownership,
                crate::builtins::semantics::BuiltinResultOwnership::Fresh,
            )) && Ownership::php_type_needs_lifetime_tracking(
                &ctx.builder.value_php_type(call.value),
            ) {
                ctx.builder.set_value_ownership(call.value, Ownership::Owned);
            }
            let return_alias = if stabilizes_evaluation_pin || detached_copy {
                ReturnArgAlias::None
            } else {
                match def.spec.semantics.result_ownership {
                    crate::builtins::semantics::BuiltinResultOwnership::NonHeap
                    | crate::builtins::semantics::BuiltinResultOwnership::Fresh
                    | crate::builtins::semantics::BuiltinResultOwnership::Independent => {
                        ReturnArgAlias::None
                    }
                    crate::builtins::semantics::BuiltinResultOwnership::Aliases(indexes) => {
                        ReturnArgAlias::Parameters(indexes.iter().copied().collect())
                    }
                    crate::builtins::semantics::BuiltinResultOwnership::Borrowed
                    | crate::builtins::semantics::BuiltinResultOwnership::MayAliasArguments => {
                        ReturnArgAlias::Unknown
                    }
                }
            };
            unpin_in_flight_owners(ctx, pins, span);
            for (_, slot) in roots.iter().rev() {
                retire_owned_call_operand(ctx, *slot, span);
            }
            let unrooted = operands.iter().enumerate()
                .filter(|(index, _)| !roots.iter().any(|(root, _)| root == index))
                .filter(|(index, _)| !builtin_consumes_mutating_ref_operand(def, *index))
                .map(|(_, value)| *value).collect::<Vec<_>>();
            release_owned_call_arg_temporaries(
                ctx,
                &unrooted,
                Some(call.value),
                &return_alias,
                span,
            );
            return call;
        }
    }
    let is_eval = php_symbol_key(name.trim_start_matches('\\')) == "eval";
    let mut operands = operands;
    let eval_source_owner = if is_eval {
        operands.first().copied().and_then(|code| {
            let source = LoweredValue { value: code, ir_type: ctx.builder.value_type(code) };
            let (source, owner) = root_owned_call_operand(ctx, source, span);
            operands[0] = source.value;
            owner
        })
    } else {
        None
    };
    let (op, immediate, effects) = if let Some(fragment) = eval_literal {
        (
            Op::EvalLiteralCall,
            Some(Immediate::ProfiledData {
                data: ctx.intern_string(fragment),
                profile: crate::source::EvalSourceProfile::new(crate::php_only::is_enabled(), ctx.semantic_profile),
            }),
            Op::EvalLiteralCall.default_effects(),
        )
    } else {
        let data = ctx.intern_function_name(name);
        let construct_key = php_symbol_key(name.trim_start_matches('\\'));
        let immediate = if construct_key == "eval" {
            Immediate::ProfiledData {
                data,
                profile: crate::source::EvalSourceProfile::new(crate::php_only::is_enabled(), ctx.semantic_profile),
            }
        } else if matches!(construct_key.as_str(), "exit" | "die")
            && crate::source::current_strict_types()
        {
            // A statically known float/null/bool status is rejected before codegen in strict
            // mode, but a boxed `mixed` status still needs the per-tag strict check at run
            // time, so the call site's profile travels with the call.
            Immediate::StrictExit(data)
        } else {
            Immediate::Data(data)
        };
        (
            Op::LanguageConstructCall,
            Some(immediate),
            effects_lookup::language_construct_effects(name),
        )
    };
    // PHP 8.5's exit/die are functions with a `string|int $status` signature. Weak call sites
    // coerce bool/float/null, but strict call sites raise a catchable TypeError. The argument
    // has already been lowered for its side effects, so replace the exit with that throw.
    let exit_name = php_symbol_key(name.trim_start_matches('\\'));
    if matches!(exit_name.as_str(), "exit" | "die") && crate::source::current_strict_types() {
        if let Some(status) = operands.first().copied() {
            if let Some(value) = lower_strict_exit_type_error(ctx, &exit_name, status, span) {
                return value;
            }
        }
    }
    let eval_needs_barrier = match eval_literal {
        Some(fragment) => eval_literal_needs_barrier(ctx, fragment),
        None => true,
    };
    if is_eval {
        ctx.begin_argument_guard_scope();
        for (parameter, value) in operands.iter().copied().enumerate() {
            let source = LoweredValue {
                value,
                ir_type: ctx.builder.value_type(value),
            };
            if ctx.value_is_owning_temporary(source)
                && !ctx.has_call_argument_guard(source.value)
            {
                ctx.guard_call_argument(source, parameter, span);
            }
        }
        ctx.end_argument_guard_scope();
    }
    if is_eval && (eval_needs_barrier || eval_literal.is_some_and(|fragment|
        eval_literal_scope_barrier_writes(ctx, fragment).is_some()))
    {
        crate::ir_lower::reference_local_validators::prepare_eval_bindings(ctx, span);
    }
    let call = ctx.emit_value(
        op,
        operands.clone(),
        immediate,
        php_type,
        effects,
        Some(span),
    );
    // Scope widening can make the already-lowered source load an owned string cast.
    // Eval guards that owner through exceptional exits, then releases it normally here.
    if let Some(slot) = eval_source_owner {
        // The argument guard sits above the root and must not survive this call.
        ctx.unguard_call_argument(operands[0], span);
        retire_owned_call_operand(ctx, slot, span);
    } else {
        release_owned_call_arg_temporaries(
            ctx,
            &operands,
            Some(call.value),
            if is_eval { &ReturnArgAlias::None } else { &ReturnArgAlias::Unknown },
            span,
        );
    }
    if is_eval {
        ctx.mark_eval_executed();
        if eval_needs_barrier {
            crate::ir_lower::eval_reference_layouts::refuse_unboxed_array_aliases(ctx, span, None);
            ctx.apply_eval_barrier();
        } else if let Some(write_names) = eval_literal
            .and_then(|fragment| eval_literal_scope_barrier_writes(ctx, fragment))
        {
            crate::ir_lower::eval_reference_layouts::refuse_unboxed_array_aliases(ctx, span, Some(&write_names));
            ctx.apply_eval_scope_barrier(&write_names);
        }
    }
    call
}

/// Lowers a strict `exit()`/`die()` status that violates PHP's `string|int` signature.
///
/// Returns the terminating throw when the lowered status is provably a `float`, `null`, or
/// boolean, and `None` when the call keeps its ordinary exit lowering. PHP reports boolean
/// statuses by their literal name, so a non-constant boolean dispatches on its runtime value
/// instead of naming the `bool` type.
fn lower_strict_exit_type_error(
    ctx: &mut LoweringContext<'_, '_>,
    exit_name: &str,
    status: ValueId,
    span: Span,
) -> Option<LoweredValue> {
    match ctx.builder.value_php_type(status).codegen_repr() {
        PhpType::Float => Some(throw_strict_exit_type_error(ctx, exit_name, "float", span)),
        PhpType::Void => Some(throw_strict_exit_type_error(ctx, exit_name, "null", span)),
        PhpType::False => Some(throw_strict_exit_type_error(ctx, exit_name, "false", span)),
        PhpType::Bool => {
            if let Some(instruction) = ctx.builder.value_defining_instruction(status) {
                if instruction.op == Op::ConstBool {
                    if let Some(Immediate::Bool(value)) = instruction.immediate {
                        let actual = if value { "true" } else { "false" };
                        return Some(throw_strict_exit_type_error(ctx, exit_name, actual, span));
                    }
                }
            }
            // A dynamic boolean still reports its literal name. Snapshot the already-evaluated
            // status in a hidden local so the ternary re-reads it without repeating side effects.
            let status_ir_type = ctx.builder.value_type(status);
            let temp = ctx.declare_synthetic_php_local(PhpType::Bool);
            ctx.store_local(
                &temp,
                LoweredValue {
                    value: status,
                    ir_type: status_ir_type,
                },
                PhpType::Bool,
                Some(span),
            );
            let condition = Expr::new(ExprKind::Variable(temp), span);
            let actual = Expr::new(
                ExprKind::Ternary {
                    condition: Box::new(condition),
                    then_expr: Box::new(Expr::new(ExprKind::StringLiteral("true".into()), span)),
                    else_expr: Box::new(Expr::new(ExprKind::StringLiteral("false".into()), span)),
                },
                span,
            );
            Some(throw_strict_exit_type_error_expr(ctx, exit_name, actual, span))
        }
        _ => None,
    }
}

/// Emits one catchable `TypeError` naming the rejected `exit()`/`die()` status value.
fn throw_strict_exit_type_error(
    ctx: &mut LoweringContext<'_, '_>,
    exit_name: &str,
    actual: &str,
    span: Span,
) -> LoweredValue {
    throw_strict_exit_type_error_expr(
        ctx,
        exit_name,
        Expr::new(ExprKind::StringLiteral(actual.to_string()), span),
        span,
    )
}

/// Emits one catchable `TypeError` whose status name may be selected at runtime.
fn throw_strict_exit_type_error_expr(
    ctx: &mut LoweringContext<'_, '_>,
    exit_name: &str,
    actual: Expr,
    span: Span,
) -> LoweredValue {
    let message = crate::synthetic_class::e_concat_all(vec![
        Expr::new(
            ExprKind::StringLiteral(format!(
                "{exit_name}(): Argument #1 ($status) must be of type string|int, "
            )),
            span,
        ),
        actual,
        Expr::new(ExprKind::StringLiteral(" given".into()), span),
    ]);
    let exception = Expr::new(
        ExprKind::NewObject {
            class_name: Name::unqualified("TypeError"),
            args: vec![message],
        },
        span,
    );
    let throw = Expr::new(ExprKind::Throw(Box::new(exception)), span);
    lower_expr(ctx, &throw)
}

/// Returns whether a typed builtin backend consumes one by-reference operand owner.
///
/// `array_multisort()` is unusual among the mutating builtins: its backend separates and
/// republishes two receivers, and a concrete array read from widened Mixed local storage owns a
/// detached payload lease. The backend consumes that lease during COW/storeback, including the
/// explicit duplicate lease retirement when both arguments name the same place. Ordinary
/// post-call cleanup must therefore leave those two owners to the backend while retaining the
/// normal cleanup contract for every other builtin operand.
fn builtin_consumes_mutating_ref_operand(
    def: &crate::builtins::registry::BuiltinDef,
    parameter_index: usize,
) -> bool {
    if !def.ref_params.get(parameter_index).copied().unwrap_or(false) {
        return false;
    }
    matches!(
        def.spec.semantics.lowering,
        crate::builtins::semantics::BuiltinLowering::Runtime(
            crate::ir::RuntimeCallTarget::Function(crate::ir::RuntimeFnId::ArrayMultisort)
                | crate::ir::RuntimeCallTarget::ProfiledFunction {
                    target: crate::ir::RuntimeFnId::ArrayMultisort,
                    ..
                },
        )
    )
}

/// Resolves a migrated registry builtin's result type from the same descriptor as the checker.
///
/// Used for a builtin lowered at its own call site, so the checker's per-span result type is
/// authoritative and is passed through to the resolver.
pub(super) fn registry_builtin_result_type(
    ctx: &LoweringContext<'_, '_>,
    name: &str,
    args: &[Expr],
    operands: &[crate::ir::ValueId],
    span: Span,
) -> Option<PhpType> {
    // Synthetic builtin-class and prelude AST nodes share the dummy 0:0
    // span, so the checker map cannot identify an individual call there.
    // Use the typed runtime target's representation-safe fallback instead
    // of accepting whichever synthetic call last occupied that key.
    let checked = if span.line != 0 {
        ctx.builtin_call_types
            .get(&span)
            .map(|checked| normalize_value_php_type(checked.clone()))
    } else {
        None
    };
    resolve_registry_builtin_result_type(ctx, name, args, operands, span, checked)
}

/// Is a builtin's declared return type an acceptable stand-in for what the checker inferred?
///
/// Narrowing is fine in one direction only. A checked `int` falling back to a declared `mixed`
/// costs precision: `mixed` is the universal boxed representation of a PHP *value*, and lowering
/// knows how to carry any value in one. A checked `pointer` or `buffer` falling back to `mixed`
/// is not a loss of precision but a change of REPRESENTATION — a raw descriptor is not a boxed
/// cell — and codegen has no way to notice. Six builtins declared `mixed` while checking as
/// `Pointer` or `Callable`, which stayed harmless only for as long as every one of their call
/// sites could be found in the checker's per-span map; the day the PDO prelude stopped being
/// parsed, none of them could be, and all 276 PDO tests failed at once.
fn declared_type_is_a_safe_fallback(declared: &PhpType, checked: Option<&PhpType>) -> bool {
    let Some(checked) = checked else {
        return true;
    };
    /// Distinguishes PHP value representations from extension-only raw descriptors.
    fn is_a_php_value(ty: &PhpType) -> bool {
        !matches!(
            ty,
            PhpType::Pointer(_) | PhpType::Buffer(_) | PhpType::Packed(_) | PhpType::Callable
        )
    }
    is_a_php_value(checked) == is_a_php_value(declared)
}

/// Is a boxed builtin result cast back to the raw word the checker typed the call as?
///
/// `array_pop()` and `array_shift()` declare `mixed` (an empty array yields null) and check as
/// their element type, which for an array of pointers is `?ptr<T>` and for an array of buffers
/// `buffer<T>`: raw words, not boxed cells. The declared `mixed` is the representation the call
/// really produces, and `unbox_raw_word_builtin_result` casts that box back to the word after
/// every call the checker filed, so this pair is a conversion the lowering owns rather than a
/// fallback that changes representation.
fn raw_word_result_is_unboxed(
    def: &crate::builtins::registry::BuiltinDef,
    checked: Option<&PhpType>,
) -> bool {
    let Some(checked) = checked else {
        return false;
    };
    matches!(
        def.spec.semantics.lowering,
        crate::builtins::semantics::BuiltinLowering::Runtime(crate::ir::RuntimeCallTarget::Function(
            crate::ir::RuntimeFnId::ArrayPop | crate::ir::RuntimeFnId::ArrayShift
        ))
    ) && matches!(def.return_type, PhpType::Mixed)
        && (crate::types::is_nullable_pointer_type(checked) || matches!(checked, PhpType::Buffer(_)))
}

/// Resolves a registry builtin's result type from its descriptor, its lowered operands, and the
/// checker's result type for this very call when one is available.
///
/// `checked` must be `None` whenever the caller cannot prove the checker examined *this* builtin
/// at `span`; the resolver then derives a representation-safe type from the typed runtime target
/// instead of trusting a type that may describe a different call.
pub(super) fn resolve_registry_builtin_result_type(
    ctx: &LoweringContext<'_, '_>,
    name: &str,
    args: &[Expr],
    operands: &[crate::ir::ValueId],
    span: Span,
    checked: Option<PhpType>,
) -> Option<PhpType> {
    resolve_registry_builtin_result_type_with_source_mode(ctx, name, args, operands, span, checked, ctx.builtin_source_mode())
}

/// Resolves the invocation contract without adopting the argument expressions' source policy.
pub(super) fn resolve_registry_builtin_result_type_with_source_mode(
    ctx: &LoweringContext<'_, '_>, name: &str, args: &[Expr], operands: &[crate::ir::ValueId],
    span: Span, checked: Option<PhpType>, source_mode: crate::source::SourceMode,
) -> Option<PhpType> {
    // A value-list runtime that read an int-keyed hash's values builds a packed list. The call
    // is emitted with that type and converted to the checked hash after it returns.
    if let Some(emitted) = super::int_keyed_hash_adapters::emitted_result_type(
        ctx,
        name,
        operands,
        checked.as_ref(),
    ) {
        return Some(emitted);
    }
    let def = crate::builtins::registry::lookup(name)?;
    debug_assert!(
        declared_type_is_a_safe_fallback(&def.return_type, checked.as_ref())
            || raw_word_result_is_unboxed(def, checked.as_ref()),
        "builtin `{name}` checks as {:?} but declares {:?}. Every path that cannot name this \
         call — a callable dispatched at runtime, a span the checker never filed — falls back to \
         the DECLARED type, so a declaration of a different representation is a miscompile \
         waiting for one of them.",
        checked,
        def.return_type,
    );
    let arg_types = operands
        .iter()
        .map(|operand| ctx.builder.value_php_type(*operand))
        .collect::<Vec<_>>();
    let input = crate::builtins::semantics::BuiltinSemanticInput {
        semantic_profile: ctx.semantic_profile,
        source_mode,
        name: def.name,
        args,
        arg_types: &arg_types,
        span,
    };
    let resolved = match def.spec.semantics.result_type {
        crate::builtins::semantics::BuiltinResultType::Checked => {
            let crate::builtins::semantics::BuiltinLowering::Runtime(
                crate::ir::RuntimeCallTarget::Function(target),
            ) = def.spec.semantics.lowering
            else {
                return checked;
            };
            // The checker types an untyped user-function parameter from its call sites, while EIR
            // gives it the dynamic boxed-Mixed ABI contract, so a checked type can describe a
            // narrower element layout than the operands actually carry. A runtime target that
            // copies an argument's layout rejects such a type and re-derives its own.
            if let Some(checked) = checked {
                if target.checked_result_type_fits_operands(&arg_types, &checked) {
                    return Some(checked);
                }
            }
            target.fallback_result_type(&arg_types, &def.return_type)
        }
        crate::builtins::semantics::BuiltinResultType::Declared => def.return_type.clone(),
        crate::builtins::semantics::BuiltinResultType::Shared(resolve) => resolve(&input),
    };
    Some(normalize_value_php_type(resolved))
}
