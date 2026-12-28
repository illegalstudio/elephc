//! Purpose:
//! ReflectionClass construction and reflected function invocation.
//!
//! Called from:
//! - `crate::ir_lower::expr`.
//!
//! Key details:
//! - Preserves source-order evaluation, EIR typing, effects, and ownership contracts.

use super::*;

/// Evaluates a rejected reflection construction's argument list for its PHP-visible effects.
///
/// PHP evaluates every constructor argument before the constructor is invoked, so the
/// `ReflectionException` a non-public constructor raises comes after the argument expressions
/// ran. The direct lowering would otherwise return from its visibility guard without reaching
/// `lower_args_with_signature`; this walks the discarded list instead. A value that terminates
/// the block (`throw`, `exit`) stops the remaining arguments, exactly like PHP.
fn evaluate_discarded_reflection_arguments(ctx: &mut LoweringContext<'_, '_>, args: &[Expr]) {
    for arg in args {
        if ctx.builder.insertion_block_is_terminated() {
            return;
        }
        let value = lower_expr(ctx, arg);
        release_discarded_branch_value(ctx, value, arg.span);
    }
}

/// Lowers `ReflectionClass::newInstance()` by constructing the reflected class name.
pub(super) fn lower_reflection_class_new_instance(
    ctx: &mut LoweringContext<'_, '_>,
    object_expr: Option<&Expr>,
    object: LoweredValue,
    args: &[Expr],
    expr: &Expr,
) -> LoweredValue {
    if let Some(object_expr) = object_expr {
        if let Some(class_name) = reflection_class_reflected_class(ctx, object_expr) {
            let trimmed = class_name.trim_start_matches('\\');
            if let Some((owner_name, owner)) =
                crate::types::constructor_owner(&ctx.classes, trimmed)
            {
                let visibility = owner
                    .method_visibilities
                    .get(&crate::names::php_symbol_key("__construct"));
                if let Some(visibility) = visibility {
                    if *visibility != crate::parser::ast::Visibility::Public {
                        // PHP binds the constructor arguments before it invokes the constructor,
                        // so a non-public constructor's error comes after every argument
                        // expression ran. The normal path below evaluates the same list after
                        // this guard; a rejected call has to do it here instead.
                        evaluate_discarded_reflection_arguments(ctx, args);
                        // An inherited PRIVATE constructor is not inherited: PHP still
                        // refuses the descendant with `Call to private Owner::__construct()
                        // from scope Descendant`, while reflection's own non-public message
                        // covers the class that declares the constructor and protected
                        // inheritance.
                        let owner_is_class = owner_name
                            .trim_start_matches('\\')
                            .eq_ignore_ascii_case(trimmed);
                        if !owner_is_class
                            && *visibility == crate::parser::ast::Visibility::Private
                        {
                            if ctx.value_is_owning_temporary(object) {
                                crate::ir_lower::ownership::release_if_owned(
                                    ctx,
                                    object,
                                    Some(expr.span),
                                );
                            }
                            let message = format!(
                                "Call to private {}::__construct() from scope {}",
                                owner_name.trim_start_matches('\\'),
                                trimmed
                            );
                            return crate::ir_lower::stmt::lower_throw_access_exception_expr_as(
                                ctx,
                                "Error",
                                &message,
                                expr.span,
                                PhpType::Mixed,
                            );
                        }
                        if ctx.value_is_owning_temporary(object) {
                            crate::ir_lower::ownership::release_if_owned(
                                ctx,
                                object,
                                Some(expr.span),
                            );
                        }
                        return crate::ir_lower::stmt::lower_throw_access_exception_expr_as(
                            ctx,
                            "ReflectionException",
                            &format!(
                                "Access to non-public constructor of class {}",
                                trimmed
                            ),
                            expr.span,
                            PhpType::Mixed,
                        );
                    }
                }
            }
        }
    }
    let args = reflection_class_new_instance_args(args);
    let constructor_sig =
        reflection_class_new_instance_constructor_signature(ctx, object_expr, &args).cloned();
    if args.iter().any(is_spread_arg)
        || (crate::types::call_args::has_named_args(&args) && constructor_sig.is_none())
    {
        return lower_reflection_class_new_instance_unsupported(ctx, expr);
    }
    let class_name = lower_property_get_from_value(ctx, object, "__name", Op::PropGet, expr);
    let result_type = PhpType::Mixed;
    let result_staging = prepublish_user_call_result(
        ctx,
        constructor_sig.as_ref(),
        &ReturnArgAlias::None,
        &result_type,
        expr.span,
    );
    let class_name_pins = pin_in_flight_owners(ctx, &[class_name.value], expr.span);
    let reference_property_guard_mark = ctx.reference_property_guards.len();
    begin_call_argument_evaluation(ctx);
    let mut arg_values = lower_args_with_signature(ctx, constructor_sig.as_ref(), &args);
    let evaluation_intermediates = finish_call_argument_evaluation(ctx, &mut arg_values);
    let roots = root_user_call_operands(
        ctx,
        &mut arg_values,
        constructor_sig.as_ref(),
        &ReturnArgAlias::None,
        &result_type,
        expr.span,
    );
    let mut operands = vec![class_name.value];
    operands.extend(arg_values.iter().copied());
    // Reflection invokes the constructor as an internal caller: php-src keeps coercive
    // binding there even when the file calling `newInstance*` declared strict_types.
    crate::ir_lower::expr::object_construction::publish_call_strictness_value(
        ctx,
        expr.span,
        false,
    );
    let object = ctx.emit_value(
        Op::DynamicObjectNewMixed,
        operands,
        Some(Immediate::ReflectionConstruction),
        result_type,
        Op::DynamicObjectNewMixed.default_effects(),
        Some(expr.span),
    );
    stage_call_result(ctx, result_staging.as_ref(), object, expr.span);
    super::enum_argument_guards::drain_reference_property_guards(
        ctx,
        reference_property_guard_mark,
        expr.span,
    );
    release_owned_call_arg_temporaries_with_roots(
        ctx,
        &arg_values,
        None,
        &ReturnArgAlias::None,
        constructor_sig.as_ref(),
        &roots,
        expr.span,
    );
    retire_call_argument_intermediates(ctx, &evaluation_intermediates);
    unpin_in_flight_owners(ctx, class_name_pins, expr.span);
    if ctx.value_is_owning_temporary(class_name) {
        crate::ir_lower::ownership::release_if_owned(ctx, class_name, Some(expr.span));
    }
    take_prepublished_call_result(ctx, result_staging, object, expr.span)
}

/// Lowers `ReflectionClass::newInstanceArgs()` by unpacking one static argument array.
pub(super) fn lower_reflection_class_new_instance_args(
    ctx: &mut LoweringContext<'_, '_>,
    object_expr: Option<&Expr>,
    object: LoweredValue,
    args: &[Expr],
    expr: &Expr,
) -> LoweredValue {
    let Some(forwarded_args) = reflection_class_new_instance_args_array(ctx, args) else {
        return lower_reflection_class_new_instance_args_unsupported(ctx, expr);
    };
    // When the reflected class is statically known, construct it directly. The dynamic class
    // ladder has to compile every possible constructor at this site's argument types; a
    // statically-known class avoids both that over-approximation and runtime class dispatch.
    if let Some(object_expr) = object_expr {
        if let Some(class_name) = reflection_class_reflected_class(ctx, object_expr) {
            // Abstract classes and non-public constructors keep the reflective runtime path,
            // which raises PHP's ReflectionException instead of a source-scope visibility error.
            // Every non-public constructor keeps the reflective runtime path, which
            // raises PHP's ReflectionException (own or inherited protected) or the
            // `Call to private Owner::__construct()` Error (inherited private).
            let non_public_constructor = crate::types::constructor_owner(
                &ctx.classes,
                class_name.trim_start_matches('\\'),
            )
            .is_some_and(|(_, owner)| {
                owner
                    .method_visibilities
                    .get(&crate::names::php_symbol_key("__construct"))
                    .is_some_and(|visibility| {
                        *visibility != crate::parser::ast::Visibility::Public
                    })
            });
            if ctx.classes.get(class_name.trim_start_matches('\\')).is_some_and(|info| {
                info.is_abstract
            }) || non_public_constructor {
                return lower_reflection_class_new_instance(
                    ctx, Some(object_expr), object, &forwarded_args, expr,
                );
            }
            let class_name = crate::names::Name::from_parts(
                crate::names::NameKind::FullyQualified,
                class_name
                    .trim_start_matches('\\')
                    .split('\\')
                    .map(str::to_string)
                    .collect(),
            );
            if ctx.value_is_owning_temporary(object) {
                crate::ir_lower::ownership::release_if_owned(ctx, object, Some(expr.span));
            }
            let constructor = Expr::new(
                ExprKind::NewObject {
                    class_name,
                    args: forwarded_args,
                },
                expr.span,
            );
            return lower_expr(ctx, &constructor);
        }
    }
    lower_reflection_class_new_instance(ctx, object_expr, object, &forwarded_args, expr)
}

/// Lowers `ReflectionClass::newInstanceWithoutConstructor()` to constructorless allocation.
pub(super) fn lower_reflection_class_new_instance_without_constructor(
    ctx: &mut LoweringContext<'_, '_>,
    object_expr: Option<&Expr>,
    object: LoweredValue,
    args: &[Expr],
    expr: &Expr,
) -> LoweredValue {
    if !args.is_empty() {
        return lower_reflection_class_new_instance_without_constructor_unsupported(ctx, expr);
    }
    if let Some(class_name) = object_expr.and_then(|object| reflection_class_reflected_class(ctx, object)) {
        if is_final_internal_class(&class_name) {
            let message = format!(
                "Class {} is an internal class marked as final that cannot be instantiated without invoking its constructor",
                class_name.trim_start_matches('\\')
            );
            let exception = Expr::new(
                ExprKind::NewObject {
                    class_name: Name::unqualified("ReflectionException"),
                    args: vec![Expr::new(ExprKind::StringLiteral(message), expr.span)],
                },
                expr.span,
            );
            let placeholder = lower_null(ctx, expr);
            let exception = lower_expr(ctx, &exception);
            ctx.builder.terminate(Terminator::Throw {
                value: exception.value,
            });
            // A value-context call still lowers the surrounding expression. Continue in an
            // unreachable block so the caller has a well-formed insertion point.
            let unreachable = ctx
                .builder
                .create_named_block("reflection_without_constructor_unreachable", Vec::new());
            ctx.builder.position_at_end(unreachable);
            return placeholder;
        }
    }
    let class_name = lower_property_get_from_value(ctx, object, "__name", Op::PropGet, expr);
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

/// Returns whether `class_name` is one of the contract's internal-final classes.
fn is_final_internal_class(class_name: &str) -> bool {
    let key = php_symbol_key(class_name.trim_start_matches('\\'));
    elephc_builtin_contract::INTERNAL_FINAL_CLASSES
        .iter()
        .any(|name| php_symbol_key(name) == key)
}

/// Lowers live static-property value access for statically-known `ReflectionClass` calls.
pub(super) fn lower_reflection_class_static_property_value_call(
    ctx: &mut LoweringContext<'_, '_>,
    object_expr: Option<&Expr>,
    method: &str,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    let class_name = reflection_class_reflected_class(ctx, object_expr?)?;
    match php_symbol_key(method).as_str() {
        "getstaticproperties" => {
            lower_reflection_class_get_static_properties(ctx, &class_name, args, expr)
        }
        "getstaticpropertyvalue" => {
            lower_reflection_class_get_static_property_value(ctx, &class_name, args, expr)
        }
        "setstaticpropertyvalue" => {
            lower_reflection_class_set_static_property_value(ctx, &class_name, args, expr)
        }
        _ => None,
    }
}

/// Lowers statically-known filtered ReflectionClass member-list calls.
pub(super) fn lower_reflection_class_member_list_call(
    ctx: &mut LoweringContext<'_, '_>,
    object_expr: Option<&Expr>,
    method: &str,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    let class_name = reflection_class_reflected_class(ctx, object_expr?)?;
    let (member_class, items): (&str, Vec<Expr>) = match php_symbol_key(method).as_str() {
        "getproperties" => {
            let filter = reflection_class_get_properties_filter_arg(ctx, args)?;
            (
                "ReflectionProperty",
                reflection_class_property_names_for_filter(ctx, &class_name, filter)?
                    .into_iter()
                    .map(|property| {
                        reflection_member_constructor_expr(
                            "ReflectionProperty",
                            &class_name,
                            &property,
                            expr.span,
                        )
                    })
                    .collect::<Vec<_>>(),
            )
        }
        "getmethods" => {
            let filter = reflection_class_get_methods_filter_arg(ctx, args)?;
            (
                "ReflectionMethod",
                reflection_class_method_names_for_filter(ctx, &class_name, filter)?
                    .into_iter()
                    .map(|method| {
                        reflection_member_constructor_expr(
                            "ReflectionMethod",
                            &class_name,
                            &method,
                            expr.span,
                        )
                    })
                    .collect::<Vec<_>>(),
            )
        }
        _ => return None,
    };
    Some(lower_reflection_member_array(
        ctx,
        member_class,
        &items,
        expr,
    ))
}

/// Lowers a statically materialized Reflection member list with an explicit element type.
pub(super) fn lower_reflection_member_array(
    ctx: &mut LoweringContext<'_, '_>,
    member_class: &str,
    items: &[Expr],
    expr: &Expr,
) -> LoweredValue {
    let elem_ty = PhpType::Object(member_class.to_string());
    let array_ty = PhpType::Array(Box::new(elem_ty.clone()));
    let array = ctx.emit_value(
        Op::ArrayNew,
        Vec::new(),
        Some(Immediate::Capacity(items.len() as u32)),
        array_ty,
        Op::ArrayNew.default_effects(),
        Some(expr.span),
    );
    for item in items {
        let value = lower_expr(ctx, item);
        ctx.emit_void(
            Op::ArrayPush,
            vec![array.value, value.value],
            None,
            Op::ArrayPush.default_effects(),
            Some(item.span),
        );
        release_value_after_retaining_insert(ctx, Some(&elem_ty), value, item.span);
    }
    array
}

/// Builds a direct Reflection member constructor expression for known metadata.
pub(super) fn reflection_member_constructor_expr(
    reflection_class: &str,
    reflected_class: &str,
    member: &str,
    span: Span,
) -> Expr {
    Expr::new(
        ExprKind::NewObject {
            class_name: Name::unqualified(reflection_class),
            args: vec![
                Expr::new(ExprKind::StringLiteral(reflected_class.to_string()), span),
                Expr::new(ExprKind::StringLiteral(member.to_string()), span),
            ],
        },
        span,
    )
}

/// Returns whether the checker proved the method receiver at `call_span` is a
/// `ReflectionFunction`. Reference binding boxes the runtime value to `Mixed`, so the
/// lowered value type no longer carries the class even though the checked type does.
fn checked_reflection_function_invoke_receiver(
    ctx: &LoweringContext<'_, '_>,
    call_span: Span,
) -> bool {
    ctx.member_receiver_types
        .get(&(ctx.loop_storage_scope.clone(), call_span))
        .and_then(Option::as_ref)
        .and_then(singular_object_class)
        .is_some_and(|(class, _)| class_extends_class(ctx, class, "ReflectionFunction"))
}

/// Returns whether a receiver expression can hold a `ReflectionFunction` (or subclass).
///
/// Ordinary objects with their own `invoke()`/`invokeArgs()` methods must keep normal
/// dispatches. A delayed or conditional `global` local or a reference-bound local is boxed
/// to `Mixed`, so the checker's top-level environment or method receiver type supplies the
/// class fact when available.
fn is_reflection_function_invoke_receiver(
    ctx: &LoweringContext<'_, '_>,
    object_expr: &Expr,
    object: &LoweredValue,
    call_span: Span,
) -> bool {
    let object_ty = ctx.builder.value_php_type(object.value);
    if let Some((class, _)) = singular_object_class(&object_ty) {
        return class_extends_class(ctx, class, "ReflectionFunction");
    }
    if checked_reflection_function_invoke_receiver(ctx, call_span) {
        return true;
    }
    match &object_expr.kind {
        ExprKind::NewObject { class_name, .. } => class_extends_class(
            ctx,
            class_name.as_str().trim_start_matches('\\'),
            "ReflectionFunction",
        ),
        // A conditional/delayed `global` local can hold any receiver on the unexecuted path,
        // so the top-level environment must NOT turn a same-named global into a local proof.
        _ => false,
    }
}

/// Lowers runtime-target `ReflectionFunction::invoke()`/`invokeArgs()` on a receiver whose
/// class is known while the reflected function name is only read at run time.
pub(super) fn lower_reflection_function_dynamic_invoke(
    ctx: &mut LoweringContext<'_, '_>,
    object: LoweredValue,
    method: &str,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    match reflector_dynamic_invoke_arguments(method, args) {
        Some(forwarded) => {
            let name = lower_property_get_from_value(ctx, object, "name", Op::PropGet, expr);
            Some(super::descriptor_calls::lower_expr_call_from_value(
                ctx,
                name,
                &forwarded,
                expr,
            ))
        }
        None => Some(lower_reflection_function_invoke_unsupported(
            ctx,
            &php_symbol_key(method),
            expr,
        )),
    }
}

/// Tries the dynamic reflector invocation used by mixed-receiver dispatch, declining argument
/// shapes that the strict reflection entry point reports as an unsupported lowering.
pub(super) fn try_lower_reflection_function_dynamic_invoke(
    ctx: &mut LoweringContext<'_, '_>,
    object: LoweredValue,
    method: &str,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    let forwarded = reflector_dynamic_invoke_arguments(method, args)?;
    let name = lower_property_get_from_value(ctx, object, "name", Op::PropGet, expr);
    Some(super::descriptor_calls::lower_expr_call_from_value(
        ctx,
        name,
        &forwarded,
        expr,
    ))
}

/// Builds the descriptor-call arguments for a runtime-target ReflectionFunction invocation.
fn reflector_dynamic_invoke_arguments(method: &str, args: &[Expr]) -> Option<Vec<Expr>> {
    let method_key = php_symbol_key(method);
    match method_key.as_str() {
        "invoke" => Some(args.to_vec()),
        "invokeargs" => {
            let normalized = reflection_class_new_instance_args(args);
            if normalized.iter().any(is_spread_arg) {
                return None;
            }
            let [single] = normalized.as_slice() else {
                return None;
            };
            let array_expr = match &single.kind {
                ExprKind::NamedArg { name, value } if php_symbol_key(name) == "args" => {
                    value.as_ref().clone()
                }
                ExprKind::NamedArg { .. } => return None,
                _ => single.clone(),
            };
            let span = array_expr.span;
            Some(vec![Expr::new(ExprKind::Spread(Box::new(array_expr)), span)])
        }
        _ => None,
    }
}

/// Lowers reflected function invocation for `ReflectionFunction` receivers.
pub(super) fn lower_reflection_function_invoke_call(
    ctx: &mut LoweringContext<'_, '_>,
    object_expr: Option<&Expr>,
    object: LoweredValue,
    method: &str,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    let method_key = php_symbol_key(method);
    let object_expr = object_expr?;
    if !matches!(method_key.as_str(), "invoke" | "invokeargs") {
        return None;
    }
    let Some(function_name) = reflection_function_reflected_target(ctx, object_expr) else {
        // The reflected target is no longer statically known (for example after a global
        // rebind): read the object's runtime function name and dispatch dynamically. Only a
        // receiver statically known to be a ReflectionFunction may enter this path.
        if !is_reflection_function_invoke_receiver(ctx, object_expr, &object, expr.span) {
            return None;
        }
        return lower_reflection_function_dynamic_invoke(ctx, object, method, args, expr);
    };
    let mut runtime_spread = false;
    let forwarded_args = match method_key.as_str() {
        "invoke" => reflection_function_invoke_args(ctx, args),
        "invokeargs" => match reflection_function_invoke_args_array(ctx, args) {
            Some(forwarded) => forwarded,
            None => {
                let Some(array_expr) = reflection_function_invoke_args_runtime_array_expr(args)
                else {
                    return Some(lower_reflection_function_invoke_unsupported(
                        ctx,
                        &method_key,
                        expr,
                    ));
                };
                // Box the runtime array as Mixed so ordinary dynamic-spread lowering keeps
                // PHP's parameter type guards (for example strlen(array) TypeError).
                let value = lower_expr(ctx, &array_expr);
                let temp = ctx.declare_synthetic_php_local(PhpType::Mixed);
                ctx.store_local(&temp, value, PhpType::Mixed, Some(array_expr.span));
                runtime_spread = true;
                let source = Expr::new(ExprKind::Variable(temp), array_expr.span);
                vec![Expr::new(ExprKind::Spread(Box::new(source)), array_expr.span)]
            }
        },
        _ => return None,
    };
    let name = Name::from(function_name.clone());
    if runtime_spread || forwarded_args.iter().any(is_spread_arg) {
        // The specialized count wrapper is only reachable through the runtime callable
        // descriptor path for a dynamic spread; generic spread lowering has a separate
        // Count policy. Other targets keep direct spread guard semantics.
        if php_symbol_key(&function_name).as_str() == "count" {
            let target = Expr::new(ExprKind::StringLiteral(function_name), expr.span);
            let callee = lower_expr(ctx, &target);
            return Some(super::descriptor_calls::lower_expr_call_from_value(
                ctx,
                callee,
                &forwarded_args,
                expr,
            ));
        }
        if let Some(signature) = first_class_builtin_signature(&function_name) {
            return Some(lower_reflection_builtin_function_call(
                ctx,
                &function_name,
                &signature,
                &forwarded_args,
                expr,
            ));
        }
        return Some(lower_function_call(ctx, &name, &forwarded_args, expr));
    }
    if let Some(signature) = first_class_builtin_signature(name.as_str()) {
        return Some(lower_reflection_builtin_function_call(
            ctx,
            name.as_str(),
            &signature,
            &forwarded_args,
            expr,
        ));
    }
    Some(lower_function_call(ctx, &name, &forwarded_args, expr))
}

/// Returns PHP's arity or named-argument error when forwarded reflection arguments cannot
/// bind against the reflected builtin's signature. Reflection bypasses the checker's arity
/// validation, so lowering must turn a missing operand into a catchable PHP error instead of
/// handing the backend fewer operands than the registry lowering requires.
fn reflection_builtin_argument_error(
    ctx: &LoweringContext<'_, '_>,
    function_name: &str,
    signature: &FunctionSig,
    args: &[Expr],
    span: Span,
) -> Option<(&'static str, String)> {
    let regular = crate::types::call_args::regular_param_count(signature);
    let required = crate::types::call_args::required_param_count(signature);
    let maximum = if signature.variadic.is_some() { usize::MAX } else { regular };
    let has_named = crate::types::call_args::has_named_args(args);
    let expanded = crate::types::call_args::expand_planned_positional_spreads(args);
    let dynamic_spread = args.iter().any(is_spread_arg) && expanded.is_none();
    if !has_named && !dynamic_spread {
        let given = expanded.as_deref().map_or(args.len(), <[Expr]>::len);
        if given < required || given > maximum {
            return Some((
                "ArgumentCountError",
                super::callable_resolution::callable_arity_message(
                    function_name,
                    required,
                    maximum,
                    given,
                ),
            ));
        }
        return None;
    }
    if dynamic_spread {
        return None;
    }
    let binding = crate::types::call_args::required_argument_binding_signature(signature);
    let plan = crate::types::call_args::plan_call_args_with_regular_param_count_and_assoc_spreads(
        &binding,
        args,
        span,
        regular,
        false,
        signature.variadic.is_some() && !crate::func_args::sig_collects_surplus_args(signature),
        &assoc_spread_sources(ctx, args),
    );
    match plan {
        Ok(_) => None,
        Err(crate::types::call_args::CallArgPlanError::MissingRequired { .. }) => Some((
            "ArgumentCountError",
            super::callable_resolution::callable_arity_message(
                function_name,
                required,
                maximum,
                args.len(),
            ),
        )),
        Err(crate::types::call_args::CallArgPlanError::UnknownNamed { name, .. }) => {
            Some(("Error", format!("Unknown named parameter ${name}")))
        }
        Err(crate::types::call_args::CallArgPlanError::Duplicate { name, .. }) => Some((
            "Error",
            format!("Named parameter ${name} overwrites previous argument"),
        )),
        Err(_) => None,
    }
}

/// Lowers reflected invocation of a supported callable builtin.
pub(super) fn lower_reflection_builtin_function_call(
    ctx: &mut LoweringContext<'_, '_>,
    function_name: &str,
    signature: &FunctionSig,
    args: &[Expr],
    expr: &Expr,
) -> LoweredValue {
    if let Some((exception_class, message)) =
        reflection_builtin_argument_error(ctx, function_name, signature, args, expr.span)
    {
        super::callable_resolution::lower_callable_guard_arguments(ctx, args);
        return crate::ir_lower::stmt::lower_throw_access_exception_expr_as(
            ctx,
            exception_class,
            &message,
            expr.span,
            PhpType::Mixed,
        );
    }
    // A dynamic spread argument bypasses the checker, so enable the signature's scalar
    // parameter guards before binding its runtime elements; otherwise an array could coerce
    // to a string warning instead of raising PHP's TypeError.
    if args.iter().any(is_spread_arg) {
        let mut guarded_sig = signature.clone();
        for (index, (_, ty)) in guarded_sig.params.iter().enumerate() {
            if matches!(ty.codegen_repr(), PhpType::Int | PhpType::Float | PhpType::Str | PhpType::Bool) {
                guarded_sig.declared_params[index] = true;
            }
        }
        let previous_description = ctx.call_description.replace(function_name.to_string());
        let bound = super::dynamic_spreads::lower_boxed_spread_args(
            ctx,
            &guarded_sig,
            args,
            function_name,
            false,
        );
        ctx.call_description = previous_description;
        if let Some(operands) = bound {
            let php_type = registry_builtin_result_type(ctx, function_name, args, &operands, expr.span)
                .unwrap_or_else(|| call_return_type(ctx, function_name, &operands));
            let call = emit_builtin_call_value(ctx, function_name, operands, php_type, expr.span, None);
            super::int_keyed_hash_adapters::restore_pending_receiver_hash(ctx, expr.span);
            return call;
        }
    }
    let operands = lower_builtin_call_args(ctx, function_name, Some(signature), args);
    let php_type = registry_builtin_result_type(ctx, function_name, args, &operands, expr.span)
        .unwrap_or_else(|| call_return_type(ctx, function_name, &operands));
    let call = emit_builtin_call_value(
        ctx,
        function_name,
        operands,
        php_type,
        expr.span,
        None,
    );
    // `usort` and `array_unshift` of an int-keyed hash ran on a packed copy; the local takes
    // its rebuilt hash right after the call, before anything else reads it.
    super::int_keyed_hash_adapters::restore_pending_receiver_hash(ctx, expr.span);
    call
}

/// Returns direct `ReflectionFunction::invoke(...$args)` arguments after static spread expansion.
///
/// A tracked local holding a literal argument array is expanded just like a literal spread so a
/// compile-time-known empty array reaches the builtin arity check instead of lowering `void`
/// array elements, and extra known arguments report PHP's arity error before a call is emitted.
pub(super) fn reflection_function_invoke_args(
    ctx: &LoweringContext<'_, '_>,
    args: &[Expr],
) -> Vec<Expr> {
    let expanded = reflection_class_new_instance_args(args);
    let mut forwarded = Vec::with_capacity(expanded.len());
    for (index, arg) in expanded.iter().enumerate() {
        if let ExprKind::Spread(inner) = &arg.kind {
            if let ExprKind::Variable(name) = &inner.kind {
                if let Some(tracked) = ctx.reflection_arg_array_local(name) {
                    // An earlier argument can mutate the tracked array before the spread
                    // evaluates (for example `invoke($args[0] = "new", ...$args)`), so reuse
                    // its literal contents only when every earlier argument is read-only for
                    // that local; otherwise keep the runtime spread for current PHP semantics.
                    let earlier_can_write = expanded[..index]
                        .iter()
                        .any(|earlier| expr_may_modify_local(earlier, name));
                    if !earlier_can_write {
                        forwarded.extend(tracked);
                        continue;
                    }
                }
            }
        }
        forwarded.push(arg.clone());
    }
    forwarded
}

/// Returns whether evaluating `expr` may write a local named `name`, directly or through a
/// call that can mutate by-reference/global storage.
fn expr_may_modify_local(expr: &Expr, name: &str) -> bool {
    match &expr.kind {
        ExprKind::StringLiteral(_)
        | ExprKind::IntLiteral(_)
        | ExprKind::FloatLiteral(_)
        | ExprKind::BoolLiteral(_)
        | ExprKind::Null
        | ExprKind::Variable(_)
        | ExprKind::ConstRef(_)
        | ExprKind::ClassConstant { .. }
        | ExprKind::ScopedConstantAccess { .. }
        | ExprKind::MagicConstant(_)
        | ExprKind::This
        | ExprKind::FirstClassCallable(_) => false,
        ExprKind::Assignment { target, value, prelude, .. } => {
            !prelude.is_empty()
                || lvalue_writes_local(target, name)
                || expr_may_modify_local(value, name)
        }
        ExprKind::PreIncrement(target)
        | ExprKind::PostIncrement(target)
        | ExprKind::PreDecrement(target)
        | ExprKind::PostDecrement(target) => target == name,
        ExprKind::ArrayAccess { array, index } => {
            expr_may_modify_local(array, name) || expr_may_modify_local(index, name)
        }
        ExprKind::NamedArg { value, .. }
        | ExprKind::Spread(value)
        | ExprKind::ErrorSuppress(value)
        | ExprKind::Reference(value)
        | ExprKind::Negate(value)
        | ExprKind::Not(value)
        | ExprKind::BitNot(value)
        | ExprKind::Cast { expr: value, .. }
        | ExprKind::PtrCast { expr: value, .. } => expr_may_modify_local(value, name),
        ExprKind::BinaryOp { left, right, .. } => {
            expr_may_modify_local(left, name) || expr_may_modify_local(right, name)
        }
        ExprKind::NullCoalesce { value, default }
        | ExprKind::ShortTernary { value, default } => {
            expr_may_modify_local(value, name) || expr_may_modify_local(default, name)
        }
        ExprKind::Ternary { condition, then_expr, else_expr } => {
            expr_may_modify_local(condition, name)
                || expr_may_modify_local(then_expr, name)
                || expr_may_modify_local(else_expr, name)
        }
        ExprKind::ArrayLiteral(items) => {
            items.iter().any(|item| expr_may_modify_local(item, name))
        }
        ExprKind::ArrayLiteralAssoc(items) => {
            items.iter().any(|(key, value)| {
                expr_may_modify_local(key, name) || expr_may_modify_local(value, name)
            })
        }
        ExprKind::ArrayLiteralMixed(items) => items
            .iter()
            .flat_map(|entry| entry.exprs())
            .any(|value| expr_may_modify_local(value, name)),
        // Calls, closures, includes, throws and other side-effecting forms may reach the local
        // through by-reference arguments, captures, globals or object hooks.
        _ => true,
    }
}

/// Returns whether an assignment target's root lvalue is the local `name`.
fn lvalue_writes_local(target: &Expr, name: &str) -> bool {
    match &target.kind {
        ExprKind::Variable(variable) => variable == name,
        ExprKind::ArrayAccess { array, .. }
        | ExprKind::PropertyAccess { object: array, .. }
        | ExprKind::NullsafePropertyAccess { object: array, .. }
        | ExprKind::DynamicPropertyAccess { object: array, .. }
        | ExprKind::NullsafeDynamicPropertyAccess { object: array, .. } => {
            lvalue_writes_local(array, name)
        }
        ExprKind::NamedArg { value, .. }
        | ExprKind::Reference(value)
        | ExprKind::ErrorSuppress(value) => lvalue_writes_local(value, name),
        // Destructuring targets contain lvalues of their own.
        ExprKind::ArrayLiteral(items) => items.iter().any(|item| lvalue_writes_local(item, name)),
        ExprKind::ArrayLiteralAssoc(items) => items
            .iter()
            .any(|(key, value)| lvalue_writes_local(key, name) || lvalue_writes_local(value, name)),
        ExprKind::ArrayLiteralMixed(items) => items
            .iter()
            .flat_map(|entry| entry.exprs())
            .any(|value| lvalue_writes_local(value, name)),
        _ => false,
    }
}

/// Extracts the argument list passed to `ReflectionFunction::invokeArgs($args)`.
pub(super) fn reflection_function_invoke_args_array(
    ctx: &LoweringContext<'_, '_>,
    args: &[Expr],
) -> Option<Vec<Expr>> {
    let args = reflection_class_new_instance_args(args);
    if args.iter().any(is_spread_arg) {
        return None;
    }
    if !crate::types::call_args::has_named_args(&args) {
        return match args.as_slice() {
            [forwarded] => reflection_class_new_instance_args_value(ctx, forwarded),
            _ => None,
        };
    }
    let sig = ctx
        .classes
        .get("ReflectionFunction")
        .and_then(|class_info| class_info.methods.get(&php_symbol_key("invokeArgs")))?;
    let call_span = args
        .first()
        .map(|arg| arg.span)
        .unwrap_or_else(crate::span::Span::dummy);
    let plan = crate::types::call_args::plan_call_args_with_regular_param_count_and_assoc_spreads(
        sig,
        &args,
        call_span,
        crate::types::call_args::regular_param_count(sig),
        false,
        true,
        &assoc_spread_sources(ctx, &args),
    )
    .ok()?;
    if plan.has_spread_args() {
        return None;
    }
    let forwarded_arg = planned_regular_arg_expr(plan.regular_args.first()?)?;
    reflection_class_new_instance_args_value(ctx, forwarded_arg)
}

/// Extracts a runtime argument array passed to `ReflectionFunction::invokeArgs($args)`
/// when the array's literal contents are no longer statically tracked.
fn reflection_function_invoke_args_runtime_array_expr(args: &[Expr]) -> Option<Expr> {
    let args = reflection_class_new_instance_args(args);
    if args.iter().any(is_spread_arg) {
        return None;
    }
    let [single] = args.as_slice() else {
        return None;
    };
    match &single.kind {
        ExprKind::NamedArg { name, value } if php_symbol_key(name) == "args" => {
            Some(value.as_ref().clone())
        }
        ExprKind::NamedArg { .. } => None,
        _ => Some(single.clone()),
    }
}

/// Emits a runtime fatal for ReflectionFunction invocation forms not yet lowered.
pub(super) fn lower_reflection_function_invoke_unsupported(
    ctx: &mut LoweringContext<'_, '_>,
    method_key: &str,
    expr: &Expr,
) -> LoweredValue {
    let method_name = if method_key == "invokeargs" {
        "invokeArgs"
    } else {
        "invoke"
    };
    let message = ctx.intern_string(&format!(
        "Fatal error: unsupported ReflectionFunction::{}() target or argument forwarding\n",
        method_name
    ));
    let live = ctx.builder.create_named_block("reflection.invoke.unsupported.live", Vec::new());
    let fatal = ctx.builder.create_named_block("reflection.invoke.unsupported.fatal", Vec::new());
    let flag = crate::ir_lower::expr::emit_bool_literal(ctx, true, Some(expr.span));
    ctx.builder.terminate(Terminator::CondBr {
        cond: flag.value,
        then_target: fatal,
        then_args: Vec::new(),
        else_target: live,
        else_args: Vec::new(),
    });
    ctx.builder.position_at_end(fatal);
    ctx.builder.terminate(Terminator::Fatal { message });
    ctx.builder.position_at_end(live);
    lower_boxed_null(ctx, expr)
}
