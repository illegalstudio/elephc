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
///
/// Every argument stays alive until the last one ran, as php-src binds the whole list before the
/// call fails: an owned value is pinned for the unwinder while the later arguments run, so a
/// destructor cannot fire between two of them. The values are then released in source order
/// while every pin stays published, so a throwing destructor still leaves the later ones to the
/// unwinder.
fn evaluate_discarded_reflection_arguments(ctx: &mut LoweringContext<'_, '_>, args: &[Expr]) {
    let mut pins = Vec::new();
    let mut unpinned = Vec::new();
    for arg in args {
        if ctx.builder.insertion_block_is_terminated() {
            return;
        }
        let value = lower_expr(ctx, arg);
        let pinned = pin_in_flight_owners(ctx, &[value.value], arg.span);
        if pinned.is_empty() {
            unpinned.push((value, arg.span));
        }
        pins.extend(pinned.into_iter().map(|pin| (pin, arg.span)));
    }
    if ctx.builder.insertion_block_is_terminated() {
        return;
    }
    release_pinned_in_flight_owners_in_source_order(ctx, pins);
    for (value, span) in unpinned {
        release_discarded_branch_value(ctx, value, span);
    }
}

/// Lowers `ReflectionClass::newInstance()` by constructing the reflected class name.
///
/// `counts_named` says whether a named argument counts as a constructor argument when php-src
/// refuses a class without a constructor: `newInstanceArgs()` counts every element of its array,
/// while `newInstance()` counts positional arguments only (`ZEND_NUM_ARGS()`).
pub(super) fn lower_reflection_class_new_instance(
    ctx: &mut LoweringContext<'_, '_>,
    object_expr: Option<&Expr>,
    object: LoweredValue,
    args: &[Expr],
    counts_named: bool,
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
    let class_name = lower_property_get_from_value(ctx, object, "__name", Op::PropGet, expr);
    let may_reflect_directory = object_expr
        .and_then(|object_expr| reflection_class_reflected_class(ctx, object_expr))
        .is_none_or(|reflected| reflected.trim_start_matches('\\').eq_ignore_ascii_case("Directory"));
    if may_reflect_directory && may_name_internal_directory(ctx, class_name) {
        // php-src evaluates the arguments, then Directory's `get_constructor` throws its Error;
        // with a counted argument `newInstance*()` throws its ReflectionException over that
        // Error. A spread only known at run time leaves that count open until it ran.
        // Reading `__name` already consumed the receiver; only the name is still held here, and
        // it stays pinned while the arguments run, as on the constructing path below.
        let runtime_spread = args.iter().any(is_spread_arg);
        let counted = if counts_named {
            !args.is_empty()
        } else {
            args.iter().any(|arg| !matches!(arg.kind, ExprKind::NamedArg { .. }))
        };
        refuse_runtime_directory_name(ctx, class_name, counted, expr.span, |ctx| {
            let pins = pin_in_flight_owners(ctx, &[class_name.value], expr.span);
            let counted_at_run_time = if runtime_spread {
                lower_discarded_args_count(ctx, &args, counts_named, expr.span)
            } else {
                evaluate_discarded_reflection_arguments(ctx, &args);
                None
            };
            if ctx.builder.insertion_block_is_terminated() {
                return None;
            }
            unpin_in_flight_owners(ctx, pins, expr.span);
            if ctx.value_is_owning_temporary(class_name) {
                crate::ir_lower::ownership::release_if_owned(ctx, class_name, Some(expr.span));
            }
            counted_at_run_time
        });
    }
    if args.iter().any(is_spread_arg)
        || (crate::types::call_args::has_named_args(&args) && constructor_sig.is_none())
    {
        return lower_reflection_class_new_instance_unsupported(ctx, expr);
    }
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
            // The internal Directory keeps it too: php-src evaluates the arguments before its
            // `get_constructor` refuses it, and with arguments throws a ReflectionException.
            if ctx.classes.get(class_name.trim_start_matches('\\')).is_some_and(|info| {
                info.is_abstract
            }) || non_public_constructor || is_internal_directory(ctx, &class_name) {
                return lower_reflection_class_new_instance(
                    ctx, Some(object_expr), object, &forwarded_args, true, expr,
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
    lower_reflection_class_new_instance(ctx, object_expr, object, &forwarded_args, true, expr)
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
    allocate_without_constructor(ctx, class_name, expr)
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
    if crate::reflection_prelude::active() {
        return None;
    }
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

/// Lowers `ReflectionClass::getConstant()` for statically-known class/name pairs.
pub(super) fn lower_reflection_class_get_constant_call(
    ctx: &mut LoweringContext<'_, '_>,
    object_expr: Option<&Expr>,
    method: &str,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    if crate::reflection_prelude::active() {
        return None;
    }
    if php_symbol_key(method) != "getconstant" {
        return None;
    }
    let class_name = reflection_class_reflected_class(ctx, object_expr?)?;
    let args = reflection_class_new_instance_args(args);
    let [arg] = args.as_slice() else {
        return None;
    };
    let ExprKind::StringLiteral(constant_name) = &arg.kind else {
        return None;
    };
    if let Some(value) = reflection_class_constant_value_for_name(ctx, &class_name, constant_name) {
        return Some(lower_expr(ctx, &value));
    }
    if reflection_class_has_constant_name(ctx, &class_name, constant_name) {
        // Enum cases and interface constants are materialized by the generic metadata path.
        return None;
    }
    emit_reflection_get_constant_deprecation(ctx, expr);
    Some(lower_bool_literal(ctx, false, expr))
}

/// Returns whether a class-like exposes a constant or enum case with this name.
fn reflection_class_has_constant_name(
    ctx: &LoweringContext<'_, '_>,
    class_name: &str,
    constant_name: &str,
) -> bool {
    let mut current = class_name.trim_start_matches('\\');
    for _ in 0..=ctx.classes.len() {
        let Some(info) = ctx.classes.get(current) else {
            break;
        };
        if info.constants.contains_key(constant_name)
            || info.constant_order.iter().any(|name| name == constant_name)
        {
            return true;
        }
        for interface_name in &info.interfaces {
            if ctx
                .interfaces
                .get(interface_name.trim_start_matches('\\'))
                .is_some_and(|interface| {
                    interface.constants.contains_key(constant_name)
                        || interface.constant_order.iter().any(|name| name == constant_name)
                })
            {
                return true;
            }
        }
        let Some(parent) = info.parent.as_deref() else {
            break;
        };
        current = parent.trim_start_matches('\\');
    }
    ctx.enums.get(class_name.trim_start_matches('\\')).is_some_and(|info| {
        info.cases.iter().any(|case| case.name == constant_name)
    })
}

/// Emits php's deprecation for a missing `ReflectionClass::getConstant()` name.
fn emit_reflection_get_constant_deprecation(ctx: &mut LoweringContext<'_, '_>, expr: &Expr) {
    let message = "ReflectionClass::getConstant() for a non-existent constant is deprecated, use ReflectionClass::hasConstant() to check if the constant exists";
    let operation = crate::ir::CoreBuiltinOp::BuiltinDeprecated;
    let message = lower_string_literal(ctx, message, expr);
    let level = lower_int_literal(ctx, 16_384, expr);
    let source_path = ctx.source_path().unwrap_or("unknown").to_string();
    let file = lower_string_literal(ctx, &source_path, expr);
    let line = lower_int_literal(ctx, i64::from(expr.span.line), expr);
    ctx.emit_value(
        Op::CoreBuiltin,
        vec![message.value, level.value, file.value, line.value],
        Some(Immediate::I64(operation.as_i64())),
        PhpType::Bool,
        operation.effects(),
        Some(expr.span),
    );
}

/// Lowers statically-known filtered ReflectionClass member-list calls.
pub(super) fn lower_reflection_class_member_list_call(
    ctx: &mut LoweringContext<'_, '_>,
    object_expr: Option<&Expr>,
    method: &str,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    if crate::reflection_prelude::active() {
        return None;
    }
    let class_name = reflection_class_reflected_class(ctx, object_expr?)?;
    let method_key = php_symbol_key(method);
    if method_key == "getconstants" {
        let Some(filter) = reflection_class_get_constants_filter_arg(ctx, args)? else {
            // The unfiltered path uses the richer generic metadata (interface and inherited
            // ordering, typed values); the special path only owns modifier filtering.
            return None;
        };
        let entries = reflection_class_constant_names_for_filter(ctx, &class_name, Some(filter))?
            .into_iter()
            .filter_map(|name| {
                let value = reflection_class_constant_value_for_name(ctx, &class_name, &name)?;
                Some((
                    Expr::new(ExprKind::StringLiteral(name), expr.span),
                    value,
                ))
            })
            .collect::<Vec<_>>();
        let array = Expr::new(ExprKind::ArrayLiteralAssoc(entries), expr.span);
        return Some(lower_expr(ctx, &array));
    }
    let (member_class, items): (&str, Vec<Expr>) = match method_key.as_str() {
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
        "getreflectionconstants" => {
            let Some(filter) = reflection_class_get_constants_filter_arg(ctx, args)? else {
                return None;
            };
            (
                "ReflectionClassConstant",
                reflection_class_constant_names_for_filter(ctx, &class_name, Some(filter))?
                    .into_iter()
                    .map(|constant| {
                        reflection_member_constructor_expr(
                            "ReflectionClassConstant",
                            &class_name,
                            &constant,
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

/// Lowers reflected function invocation for statically-known `ReflectionFunction` objects.
pub(super) fn lower_reflection_function_invoke_call(
    ctx: &mut LoweringContext<'_, '_>,
    object_expr: Option<&Expr>,
    method: &str,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    if crate::reflection_prelude::active() {
        return None;
    }
    let method_key = php_symbol_key(method);
    let object_expr = object_expr?;
    let function_name = reflection_function_reflected_target(ctx, object_expr)?;
    if method_key == "getextension" {
        let extension = elephc_builtin_contract::lookup(function_name.trim_start_matches('\\'))
            .map(|contract| contract.module.php_name());
        if matches!(extension, Some("standard" | "reflection" | "ctype")) {
            let new_extension = Expr::new(
                ExprKind::NewObject {
                    class_name: Name::unqualified("ReflectionExtension"),
                    args: vec![Expr::new(
                        ExprKind::StringLiteral(extension.unwrap_or_default().to_string()),
                        expr.span,
                    )],
                },
                expr.span,
            );
            return Some(lower_expr(ctx, &new_extension));
        }
        return Some(lower_null(ctx, expr));
    }
    if method_key == "getextensionname" {
        if let Some(contract) = elephc_builtin_contract::lookup(function_name.trim_start_matches('\\')) {
            let extension = match contract.module.php_name() {
                "core" => "Core",
                "reflection" => "Reflection",
                "spl" => "SPL",
                other => other,
            };
            return Some(lower_string_literal(ctx, extension, expr));
        }
        return Some(lower_bool_literal(ctx, false, expr));
    }
    let Some(forwarded_args) = (match method_key.as_str() {
        "invoke" => Some(reflection_function_invoke_args(args)),
        "invokeargs" => reflection_function_invoke_args_array(ctx, args),
        _ => return None,
    }) else {
        return Some(lower_reflection_function_invoke_unsupported(
            ctx,
            &method_key,
            expr,
        ));
    };
    if let Some(signature) = first_class_builtin_signature(&function_name) {
        return Some(lower_reflection_builtin_function_call(
            ctx,
            &function_name,
            &signature,
            &forwarded_args,
            expr,
        ));
    }
    let name = Name::from(function_name);
    Some(lower_function_call(ctx, &name, &forwarded_args, expr))
}

/// Lowers reflected invocation of a supported callable builtin.
pub(super) fn lower_reflection_builtin_function_call(
    ctx: &mut LoweringContext<'_, '_>,
    function_name: &str,
    signature: &FunctionSig,
    args: &[Expr],
    expr: &Expr,
) -> LoweredValue {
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
pub(super) fn reflection_function_invoke_args(args: &[Expr]) -> Vec<Expr> {
    reflection_class_new_instance_args(args)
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

/// Emits a runtime fatal for ReflectionFunction invocation forms not yet lowered.
pub(super) fn lower_reflection_function_invoke_unsupported(
    ctx: &mut LoweringContext<'_, '_>,
    method_key: &str,
    expr: &Expr,
) -> LoweredValue {
    let result = lower_boxed_null(ctx, expr);
    let method_name = if method_key == "invokeargs" {
        "invokeArgs"
    } else {
        "invoke"
    };
    let message = ctx.intern_string(&format!(
        "Fatal error: unsupported ReflectionFunction::{}() target or argument forwarding\n",
        method_name
    ));
    ctx.builder.terminate(Terminator::Fatal { message });
    result
}
