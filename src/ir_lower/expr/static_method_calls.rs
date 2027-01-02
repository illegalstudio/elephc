//! Purpose:
//! Static method calls, enum coercion, and callable descriptors.
//!
//! Called from:
//! - `crate::ir_lower::expr`.
//!
//! Key details:
//! - Preserves source-order evaluation, EIR typing, effects, and ownership contracts.

use super::*;

/// Lowers a static method call.
pub(super) fn lower_static_method_call(
    ctx: &mut LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
    method: &str,
    args: &[Expr],
    expr: &Expr,
) -> LoweredValue {
    lower_static_method_call_bound(ctx, receiver, method, args, expr, None, StaticCallBinding::Lexical)
}

/// Lowers `$object->staticMethod()` through the statically named `receiver`.
///
/// The receiver value travels as operand zero so codegen can read the object's runtime
/// class id and bind `static` to it; the call itself still has no `$this`.
pub(super) fn lower_object_static_method_call(
    ctx: &mut LoweringContext<'_, '_>,
    object: crate::ir::ValueId,
    receiver: &StaticReceiver,
    method: &str,
    args: &[Expr],
    expr: &Expr,
) -> LoweredValue {
    lower_static_method_call_bound(
        ctx, receiver, method, args, expr, Some(object), StaticCallBinding::Lexical,
    )
}

/// How a static call binds its receiver class.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StaticCallBinding<'a> {
    /// The receiver as written; a late-bound call to a private method may still dispatch.
    Lexical,
    /// The receiver's own method, already chosen by a called-class dispatch.
    Resolved,
    /// The named receiver's method, with `static` forwarded from the caller's called class.
    Forwarded,
    /// The named receiver's instance method, called on `$this` without virtual dispatch.
    ForwardedThis,
    /// `static::m()` to the scope's private method, where codegen picks among same-signature
    /// redeclarations by called class (`Class=id,id;Class=id`, see `private_late_static_calls`).
    Dispatched(&'a str),
}

/// Returns whether a static receiver names `ReflectionMethod` or a user subclass of it.
fn reflection_method_receiver(ctx: &LoweringContext<'_, '_>, name: &str) -> bool {
    if crate::reflection_prelude::active() {
        return false;
    }
    let mut current = name.trim_start_matches('\\');
    for _ in 0..=ctx.classes.len() {
        if current == "ReflectionMethod" {
            return true;
        }
        let Some(info) = ctx.classes.get(current) else {
            return false;
        };
        let Some(parent) = info.parent.as_deref() else {
            return false;
        };
        current = parent.trim_start_matches('\\');
    }
    false
}

/// Lowers `ReflectionMethod::createFromMethodName()` as the corresponding constructor.
///
/// PHP models the factory as `new ReflectionMethod($name)`; keeping that shape lets the
/// reflection owner codegen reuse the literal and runtime name dispatch paths.
fn lower_reflection_method_create_from_method_name(
    ctx: &mut LoweringContext<'_, '_>,
    receiver_name: &str,
    args: &[Expr],
    expr: &Expr,
) -> LoweredValue {
    if ctx.classes.get(receiver_name).is_some_and(|info| info.is_abstract) {
        return lower_reflection_factory_throw_with(
            ctx,
            "Error",
            format!("Cannot instantiate abstract class {receiver_name}"),
            expr,
        );
    }
    let mut constructor_args = vec![args[0].clone()];
    if let ExprKind::StringLiteral(name) = &args[0].kind {
        if let Some((class_name, method_name)) = name.split_once("::") {
            let class_name = class_name.trim_start_matches('\\');
            if !class_like_exists(ctx, class_name) {
                return lower_reflection_factory_throw(
                    ctx,
                    format!("Class \"{class_name}\" does not exist"),
                    expr,
                );
            }
            if !class_like_has_method(ctx, class_name, method_name) {
                return lower_reflection_factory_throw(
                    ctx,
                    format!("Method {class_name}::{method_name}() does not exist"),
                    expr,
                );
            }
            constructor_args = vec![
                Expr::new(ExprKind::StringLiteral(class_name.to_string()), expr.span),
                Expr::new(ExprKind::StringLiteral(method_name.to_string()), expr.span),
            ];
        }
    }
    let new_expr = Expr::new(
        ExprKind::NewObject {
            class_name: Name::from(receiver_name.to_string()),
            args: constructor_args,
        },
        expr.span,
    );
    super::lower_expr(ctx, &new_expr)
}

/// Returns whether the compile-time class tables know a class, interface, trait or enum.
fn class_like_exists(ctx: &LoweringContext<'_, '_>, name: &str) -> bool {
    ctx.classes.contains_key(name)
        || ctx.interfaces.contains_key(name)
        || ctx.enums.contains_key(name)
        || ctx.declared_trait_names.iter().any(|trait_name| trait_name == name)
}

/// Returns whether a known class-like declares or inherits a method with this spelling.
fn class_like_has_method(ctx: &LoweringContext<'_, '_>, class_name: &str, method: &str) -> bool {
    let key = php_symbol_key(method);
    if let Some(info) = ctx.classes.get(class_name) {
        return info.methods.contains_key(&key) || info.static_methods.contains_key(&key);
    }
    if let Some(info) = ctx.interfaces.get(class_name) {
        return info.methods.contains_key(&key) || info.static_methods.contains_key(&key);
    }
    ctx.declared_trait_methods
        .get(class_name)
        .is_some_and(|methods| methods.contains_key(&key))
}

/// Lowers `throw new ReflectionException($message)` for a failed reflection factory lookup.
fn lower_reflection_factory_throw(
    ctx: &mut LoweringContext<'_, '_>,
    message: String,
    expr: &Expr,
) -> LoweredValue {
    lower_reflection_factory_throw_with(ctx, "ReflectionException", message, expr)
}

/// Lowers `throw new <class>($message)` for a failed reflection factory lookup.
fn lower_reflection_factory_throw_with(
    ctx: &mut LoweringContext<'_, '_>,
    class_name: &str,
    message: String,
    expr: &Expr,
) -> LoweredValue {
    let exception = Expr::new(
        ExprKind::NewObject {
            class_name: Name::from(class_name.to_string()),
            args: vec![Expr::new(ExprKind::StringLiteral(message), expr.span)],
        },
        expr.span,
    );
    let throw = Expr::new(ExprKind::Throw(Box::new(exception)), expr.span);
    lower_expr(ctx, &throw)
}

/// Shared static-call lowering with an optional object receiver for late static binding.
pub(super) fn lower_static_method_call_bound(
    ctx: &mut LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
    method: &str,
    args: &[Expr],
    expr: &Expr,
    object_receiver: Option<crate::ir::ValueId>,
    binding: StaticCallBinding<'_>,
) -> LoweredValue {
    if let Some(value) = super::object_construction::lower_refused_engine_call(ctx, None, None, args, expr, PhpType::Mixed) {
        return value;
    }
    if let Some(access) = crate::types::parent_hooks::plain_parent_access(
        ctx.classes, ctx.current_class.as_deref(), receiver, method, args, expr.span,
    ) {
        return lower_expr(ctx, &access);
    }
    // `Closure::bind($closure, $newThis [, $scope])` is the static form of bindTo.
    if let StaticReceiver::Named(name) = receiver {
        if reflection_method_receiver(ctx, name.as_str())
            && php_symbol_key(method) == "createfrommethodname"
            && args.len() == 1
        {
            return lower_reflection_method_create_from_method_name(
                ctx,
                name.as_str(),
                args,
                expr,
            );
        }
        if name.trim_start_matches('\\') == "Closure"
            && (method == crate::parser::ast::DYNAMIC_CALLABLE_FACTORY || php_symbol_key(method) == "fromcallable")
        {
            return super::dynamic_callable_factory::lower(ctx, args, method, expr);
        }
        if name.trim_start_matches('\\') == "Closure"
            && php_symbol_key(method) == "bind"
            && !args.is_empty()
        {
            return lower_static_closure_bind(ctx, args, expr);
        }
    }

    if binding == StaticCallBinding::Lexical {
        if let Some(call) = super::private_late_static_calls::try_lower_private_late_static_call(
            ctx, receiver, method, args, expr, object_receiver,
        ) {
            return call;
        }
    }
    // PHP 8.5 deprecates the static `FFI::new()`, `FFI::cast()`, and `FFI::type()` spellings.
    // The deprecation is emitted after the argument expressions run, like php-src's method
    // invocation, and only for the profiles that declare it.
    let static_ffi_deprecation = match receiver {
        StaticReceiver::Named(name)
            if name.trim_start_matches('\\').eq_ignore_ascii_case("FFI")
                && crate::codegen_support::compile_php_version()
                    >= crate::php_version::PhpVersion::Php85 =>
        {
            match php_symbol_key(method).as_str() {
                "new" => Some("Calling FFI::new() statically is deprecated"),
                "cast" => Some("Calling FFI::cast() statically is deprecated"),
                "type" => Some("Calling FFI::type() statically is deprecated"),
                _ => None,
            }
        }
        _ => None,
    };

    // ext/ffi's memory and introspection entry points take `@prefer-ref` parameters. In PHP
    // that makes a direct scalar field/element read produce a place view at that argument's
    // evaluation point, so `FFI::memset($s->a, $s->b, 1)` writes `a`, not the last field read.
    // Reproduce the same shape by materializing the view where the argument appears.
    let rewritten_args = rewrite_ffi_place_arguments(ctx, receiver, method, args);
    let args = rewritten_args.as_deref().unwrap_or(args);

    // `FFI::addr()` takes its argument through php-src's `@prefer-ref` path: a variable,
    // property, or element arrives as a reference and is addressable, while a call result or
    // other rvalue stays a temporary. A provably fresh allocation transfers ownership; any
    // other rvalue is retained without stealing, so a call returning CData that is still
    // stored elsewhere cannot free its owner. Both temporary routes reject a temporary
    // *pointer* (nested `FFI::addr()`, a C function returning a pointer). The lvalue route
    // bypasses the public method's temporary-pointer guard, which stays in place for
    // `call_user_func()`/dynamic calls where the compiler cannot see the argument form.
    let (method, args) = if let StaticReceiver::Named(name) = receiver {
        if name.trim_start_matches('\\').eq_ignore_ascii_case("FFI")
            && php_symbol_key(method) == "addr"
            && args.len() == 1
        {
            let argument = match &args[0].kind {
                ExprKind::NamedArg { value, .. } => value.as_ref(),
                _ => &args[0],
            };
            if is_fresh_cdata_expression(ctx, argument) {
                ("__elephc_addr_temp", args)
            } else if is_ffi_addr_temporary(argument) {
                ("__elephc_addr_rvalue", args)
            } else {
                ("__elephc_addr_lvalue", args)
            }
        } else {
            (method, args)
        }
    } else {
        (method, args)
    };

    let magic_args;
    let (dispatch_method, call_args) = if let Some(args) = (binding
        != StaticCallBinding::ForwardedThis)
        .then(|| magic_static_call_dispatch_args(ctx, receiver, method, args, expr.span))
        .flatten()
    {
        magic_args = args;
        ("__callStatic", magic_args.as_slice())
    } else {
        (method, args)
    };
    if ctx.has_eval_barrier()
        && matches!(receiver, StaticReceiver::Named(_))
        && plain_positional_call_args(args)
    {
        if let Some(class_name) = static_receiver_class_name(ctx, receiver) {
            if !ctx.classes.contains_key(class_name.as_str()) {
                let operands = lower_args_with_signature(ctx, None, args);
                let name = format!("{}::{}", class_name, dispatch_method);
                let data = ctx.intern_string(&name);
                return ctx.emit_value(
                    Op::EvalStaticMethodCall,
                    operands,
                    Some(Immediate::Data(data)),
                    PhpType::Mixed,
                    Op::EvalStaticMethodCall.default_effects(),
                    Some(expr.span),
                );
            }
        }
    }
    let sig = if binding == StaticCallBinding::ForwardedThis {
        // A subclass inherits the scope's private static method into its static tables, so
        // the instance method `$this` runs is looked up among the instance methods only.
        static_receiver_class_name(ctx, receiver).and_then(|class_name| {
            class_method_signature(ctx, &class_name, &php_symbol_key(dispatch_method))
        })
    } else {
        static_method_implementation_signature(ctx, receiver, dispatch_method)
            .or_else(|| lexical_instance_static_call_signature(ctx, receiver, dispatch_method))
    }
    .cloned();
    // The result type and the alias summary are decided by the receiver and the method alone, so
    // they are resolved up front: the reference lease and the ordinary owned result both need
    // their staging published BEFORE any argument expression runs, and the result staging has to
    // be declared with the exact type the call is emitted with.
    let result_type = sig
        .as_ref()
        .map(|signature| normalize_value_php_type(crate::types::eir_value_php_type(&signature.return_type)))
        .unwrap_or_else(|| {
            if ctx.has_eval_barrier() && matches!(receiver, StaticReceiver::Named(_)) {
                PhpType::Mixed
            } else {
                fallback_expr_type(expr)
            }
        });
    let late_static_receiver_type = static_late_binding_receiver_type_for_ir(ctx, receiver);
    let late_static_return = if binding == StaticCallBinding::ForwardedThis {
        static_receiver_class_name(ctx, receiver).and_then(|class_name| {
            ctx.classes.get(&class_name)?.late_static_method_returns
                .get(&php_symbol_key(dispatch_method)).cloned()
        })
    } else {
        static_method_late_static_return_for_ir(ctx, receiver, dispatch_method)
    };
    let result_type = match (
        late_static_return,
        late_static_receiver_type.as_deref(),
    ) {
        (Some(return_type), Some(receiver_type)) => {
            late_static_return_type_for_ir(ctx, &return_type, receiver_type)
        }
        _ => result_type,
    };
    let return_alias = if binding == StaticCallBinding::ForwardedThis {
        ReturnArgAlias::Unknown
    } else {
        static_method_return_arg_alias(ctx, receiver, dispatch_method)
    };
    // A by-reference-returning static method transfers a lease that must outlive this caller's
    // argument cleanup, so its staging is published before the arguments are evaluated.
    let reference_staging = begin_reference_return_call(ctx, sig.as_ref(), expr.span);
    let result_staging = prepublish_user_call_result(
        ctx, sig.as_ref(), &return_alias, &result_type, expr.span,
    );
    let reference_property_guard_mark = ctx.reference_property_guards.len();
    begin_call_argument_evaluation(ctx);
    ctx.call_argument_evaluation_scopes
        .last_mut()
        .expect("call argument scope")
        .live_property_reference_arguments = !call_args.iter().any(is_spread_arg);
    let ref_place_rewrite = sig.as_ref().and_then(|signature| {
        ref_place_args::rewrite_typed_property_ref_args(ctx, signature, call_args)
    });
    let call_args = ref_place_rewrite
        .as_ref()
        .map_or(call_args, |rewrite| rewrite.args.as_slice());
    let callee_description = static_receiver_class_name(ctx, receiver)
        .unwrap_or_else(|| receiver_name(receiver).to_string());
    // Static-call syntax can name an instance method (`parent::m()`); its message names the
    // class declaring that instance method.
    let names_static_method = ctx.classes.get(callee_description.trim_start_matches('\\')).is_none_or(|info| {
        info.static_methods.contains_key(&php_symbol_key(dispatch_method))
            || !info.methods.contains_key(&php_symbol_key(dispatch_method))
    });
    let previous_description = ctx.call_description.replace(
        super::scalar_param_guards::method_guard_description(ctx, &callee_description, dispatch_method, names_static_method),
    );
    // `static::` and an object receiver select the method at run time; a named class,
    // `self::` and `parent::` bind it statically, and so does the arm of a private
    // late-static dispatch that runs the scope's own method.
    let guard_dispatch = match (object_receiver, receiver) {
        (Some(object), _) => super::GuardDispatch::Receiver {
            receiver: object,
            class: callee_description.clone(),
            is_static: names_static_method,
        },
        (None, StaticReceiver::Static) if binding != StaticCallBinding::Resolved => super::GuardDispatch::LateStatic {
            class: callee_description.clone(),
            is_static: names_static_method,
        },
        _ => super::GuardDispatch::Exact,
    };
    let previous_dispatch = ctx.call_guard_dispatch.replace(guard_dispatch);
    let previous_call_site = ctx.call_site_span.replace(expr.span);
    let operands = dynamic_spreads::lower_user_call_args(ctx, sig.as_ref(), call_args, "");
    ctx.call_description = previous_description;
    ctx.call_guard_dispatch = previous_dispatch;
    ctx.call_site_span = previous_call_site;
    let mut operands =
        coerce_int_backed_enum_string_argument(ctx, receiver, dispatch_method, operands, expr);
    // `from()`/`tryFrom()` initialize a backed enum: the constants php-src has not evaluated
    // yet are evaluated, after the argument.
    // `self::`/`static::` name the enum whose method is being lowered.
    if matches!(php_symbol_key(dispatch_method).as_str(), "from" | "tryfrom") {
        if let Some(enum_name) = static_receiver_class_name(ctx, receiver) {
            emit_backed_enum_initialization(ctx, &enum_name, expr.span);
        }
    }
    emit_deprecated_enum_case_notice(ctx, receiver, dispatch_method);
    let name = match (object_receiver, binding) {
        (Some(_), _) => format!("@object@{}::{}", receiver_name(receiver), dispatch_method),
        (None, StaticCallBinding::Forwarded) => {
            format!("@forward@{}::{}", receiver_name(receiver), dispatch_method)
        }
        (None, StaticCallBinding::ForwardedThis) => {
            format!("@this@{}::{}", receiver_name(receiver), dispatch_method)
        }
        (None, StaticCallBinding::Dispatched(arms)) => {
            format!("@late@{arms}@{}::{}", receiver_name(receiver), dispatch_method)
        }
        (None, _) => format!("{}::{}", receiver_name(receiver), dispatch_method),
    };
    let data = ctx.intern_string(&name);
    let evaluation_intermediates = finish_call_argument_evaluation(ctx, &mut operands);
    let roots = root_user_call_operands(
        ctx,
        &mut operands,
        sig.as_ref(),
        &return_alias,
        &result_type,
        expr.span,
    );
    if let Some(message) = static_ffi_deprecation {
        let deprecation = Expr::new(
            ExprKind::FunctionCall {
                name: Name::unqualified("trigger_error"),
                args: vec![
                    Expr::new(ExprKind::StringLiteral(message.into()), expr.span),
                    Expr::new(ExprKind::IntLiteral(16_384), expr.span),
                ],
            },
            expr.span,
        );
        let _ = lower_expr(ctx, &deprecation);
    }
    super::object_construction::publish_static_constructor_call_strictness(
        ctx,
        receiver,
        dispatch_method,
        expr.span,
    );
    let mut call_operands = operands.clone();
    if let Some(object) = object_receiver {
        call_operands.insert(0, object);
    }
    let call = ctx.emit_value(
        Op::StaticMethodCall,
        call_operands,
        Some(Immediate::Data(data)),
        result_type,
        Op::StaticMethodCall.default_effects(),
        Some(expr.span),
    );
    ctx.invalidate_callable_ref_argument_locals(sig.as_ref(), &operands);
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
        ctx,
        &operands,
        Some(call.value),
        &return_alias,
        sig.as_ref(),
        &roots,
        expr.span,
    );
    retire_call_argument_intermediates(ctx, &evaluation_intermediates);
    if let Some(rewrite) = ref_place_rewrite {
        ref_place_args::finish_ref_place_rewrite(ctx, rewrite, expr.span);
    }
    let call = take_prepublished_call_result(ctx, result_staging, call, expr.span);
    finish_reference_return_value(ctx, call, reference_staging, expr.span)
}

/// Returns preserved late-static return syntax for EIR static dispatch.
pub(super) fn static_method_late_static_return_for_ir(
    ctx: &LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
    method: &str,
) -> Option<TypeExpr> {
    let class_name = static_receiver_class_name(ctx, receiver)?;
    let method_key = php_symbol_key(method);
    let class_info = ctx.classes.get(&class_name)?;
    if static_method_implementation_signature(ctx, receiver, method).is_some() {
        return class_info
            .late_static_static_method_returns
            .get(&method_key)
            .cloned();
    }
    lexical_instance_static_call_signature(ctx, receiver, method)?;
    class_info.late_static_method_returns.get(&method_key).cloned()
}

/// Resolves the receiver type used to bind `static` for an EIR static-style call.
pub(super) fn static_late_binding_receiver_type_for_ir(
    ctx: &LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
) -> Option<String> {
    // A receiver written `Box<int>::of()` names `Box` until instantiation renames
    // it, and this pass can run on a generic function's template body — which is
    // walked and then stripped, never instantiated.
    let receiver = &receiver.written_class_receiver();
    match receiver {
        // A generic receiver is instantiated into an ordinary named one before type checking;
        // a template has no class to reach through.
        StaticReceiver::Generic(_) => unreachable!(
            "StaticReceiver::Generic must be instantiated by generics::classes"
        ),
        StaticReceiver::Named(name) => Some(name.as_str().trim_start_matches('\\').to_string()),
        StaticReceiver::Self_ | StaticReceiver::Static | StaticReceiver::Parent => {
            ctx.current_class.clone()
        }
        StaticReceiver::Dynamic(_) => None,
    }
}

/// Raises the case-table deprecation when `cases()`, `from()` or `tryFrom()` first
/// materializes an enum whose backing value read `MT_RAND_PHP`.
///
/// php-src evaluates the whole case table for these calls, so the notice fires there just
/// like a direct case fetch and shares the same once-per-declaration guard.
pub(super) fn emit_deprecated_enum_case_notice(
    ctx: &mut LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
    method: &str,
) {
    if !matches!(php_symbol_key(method).as_str(), "cases" | "from" | "tryfrom") {
        return;
    }
    let enum_name = match receiver {
        StaticReceiver::Named(name) => name.trim_start_matches('\\').to_string(),
        StaticReceiver::Self_ | StaticReceiver::Static => match ctx.current_class.clone() {
            Some(class_name) => class_name,
            None => return,
        },
        StaticReceiver::Parent => {
            let parent = ctx
                .current_class
                .as_ref()
                .and_then(|class_name| ctx.classes.get(class_name))
                .and_then(|info| info.parent.clone());
            let Some(parent) = parent else { return };
            parent
        }
        StaticReceiver::Generic(_) | StaticReceiver::Dynamic(_) => return,
    };
    let declaration_span = ctx.enums.get(enum_name.trim_start_matches('\\')).and_then(|info| {
        info.cases
            .iter()
            .find(|case| case.deprecated_mt_rand_php)
            .and_then(|case| case.span)
    });
    if let Some(span) = declaration_span {
        super::constants::emit_mt_rand_php_deprecation(ctx, span, span);
    }
}

/// PHP coerces a numeric string to the integer backing value for an int-backed enum's
/// `from()`/`tryFrom()`. When the sole argument lowered to a string, insert an explicit
/// `EnumBackingStringToInt` coercion (issue #349) so the enum call receives a plain integer
/// operand: the backing scan then runs on an int rather than a heap string, and a
/// non-numeric string throws `TypeError` inside the coercion at runtime. Non-matching
/// receivers/methods/argument types pass the operands through unchanged.
pub(super) fn coerce_int_backed_enum_string_argument(
    ctx: &mut LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
    method: &str,
    mut operands: Vec<crate::ir::ValueId>,
    expr: &Expr,
) -> Vec<crate::ir::ValueId> {
    let key = php_symbol_key(method);
    if (key != "from" && key != "tryfrom") || operands.len() != 1 {
        return operands;
    }
    let StaticReceiver::Named(name) = receiver else {
        return operands;
    };
    let enum_name = name.trim_start_matches('\\');
    let is_int_backed = ctx
        .enums
        .get(enum_name)
        .and_then(|info| info.backing_type.as_ref())
        .is_some_and(|backing| matches!(backing, PhpType::Int));
    if !is_int_backed {
        return operands;
    }
    let method_display = if key == "tryfrom" { "tryFrom" } else { "from" };
    // A `string` argument coerces via a strict numeric probe; a `Mixed` argument dispatches
    // on its runtime tag (int/bool/float/null coerce, string coerces, others `TypeError`).
    // The string op carries the full message; the Mixed op carries the message prefix and
    // appends the runtime type word in codegen.
    let (op, message) = match ctx.builder.value_php_type(operands[0]).codegen_repr() {
        PhpType::Str => (
            Op::EnumBackingStringToInt,
            format!(
                "{}::{}(): Argument #1 ($value) must be of type int, string given",
                enum_name, method_display
            ),
        ),
        PhpType::Mixed | PhpType::Union(_) => (
            Op::EnumBackingMixedToInt,
            format!(
                "{}::{}(): Argument #1 ($value) must be of type int, ",
                enum_name, method_display
            ),
        ),
        _ => return operands,
    };
    let message_data = ctx.intern_string(&message);
    let coerced = ctx.emit_value(
        op,
        vec![operands[0]],
        Some(Immediate::Data(message_data)),
        PhpType::Int,
        op.default_effects(),
        Some(expr.span),
    );
    operands[0] = coerced.value;
    operands
}

/// Builds synthetic `__callStatic` arguments when a class lacks the requested static method.
pub(super) fn magic_static_call_dispatch_args(
    ctx: &LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
    method: &str,
    args: &[Expr],
    span: Span,
) -> Option<Vec<Expr>> {
    if static_method_implementation_signature(ctx, receiver, method).is_some()
        || lexical_instance_static_call_signature(ctx, receiver, method).is_some()
    {
        return None;
    }
    let class_name = static_receiver_class_name(ctx, receiver)?;
    let class_info = ctx.classes.get(class_name.as_str())?;
    if class_info.methods.contains_key(&php_symbol_key(method)) {
        return None;
    }
    static_method_implementation_signature(ctx, receiver, "__callStatic")?;
    Some(vec![
        Expr::new(ExprKind::StringLiteral(method.to_string()), span),
        Expr::new(ExprKind::ArrayLiteral(args.to_vec()), span),
    ])
}

/// Lowers a static-method callable-array call through a descriptor invoker.
pub(super) fn lower_static_method_descriptor_call(
    ctx: &mut LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
    method: &str,
    args: &[Expr],
    expr: &Expr,
) -> LoweredValue {
    let sig = static_method_implementation_signature(ctx, receiver, method).cloned();
    let wrapper_sig = sig
        .as_ref()
        .map(crate::codegen::callable_dispatch::static_method_runtime_wrapper_sig);
    let result_type = sig
        .as_ref()
        .map(|signature| normalize_value_php_type(crate::types::eir_value_php_type(&signature.return_type)))
        .unwrap_or_else(|| fallback_expr_type(expr));
    let target = CallableTarget::StaticMethod {
        receiver: receiver.clone(),
        method: method.to_string(),
    };
    let result_staging = prepublish_call_result(ctx, &result_type, expr.span);
    let descriptor = lower_first_class_callable(ctx, &target, expr);
    let (descriptor, descriptor_owner) = root_owned_call_operand(ctx, descriptor, expr.span);
    let mut operands = vec![descriptor.value];
    let reference_property_guard_mark = ctx.reference_property_guards.len();
    operands.extend(lower_args_with_signature(ctx, wrapper_sig.as_ref(), args));
    let conversion_roots =
        root_unpublished_argument_conversions(ctx, &mut operands[1..], expr.span);
    let result = emit_descriptor_invoker_value(
        ctx,
        Op::ExprCall,
        operands,
        callable_profile_immediate(),
        result_type,
        expr.span,
    );
    stage_call_result(ctx, result_staging.as_ref(), result, expr.span);
    for slot in conversion_roots.into_iter().rev() {
        retire_owned_call_operand(ctx, slot, expr.span);
    }
    super::enum_argument_guards::drain_reference_property_guards(
        ctx,
        reference_property_guard_mark,
        expr.span,
    );
    if let Some(slot) = descriptor_owner {
        retire_owned_call_operand(ctx, slot, expr.span);
    }
    take_prepublished_call_result(ctx, result_staging, result, expr.span)
}

/// Lowers a static-method descriptor call when operands have already been evaluated.
pub(super) fn lower_static_method_descriptor_value_call(
    ctx: &mut LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
    method: &str,
    args: Vec<crate::ir::ValueId>,
    expr: &Expr,
) -> Option<LoweredValue> {
    let sig = static_method_implementation_signature(ctx, receiver, method).cloned();
    let result_type = sig
        .as_ref()
        .map(|signature| normalize_value_php_type(crate::types::eir_value_php_type(&signature.return_type)))
        .unwrap_or_else(|| fallback_expr_type(expr));
    let target = CallableTarget::StaticMethod {
        receiver: receiver.clone(),
        method: method.to_string(),
    };
    let result_staging = prepublish_call_result(ctx, &result_type, expr.span);
    let descriptor = lower_first_class_callable(ctx, &target, expr);
    let (descriptor, descriptor_owner) = root_owned_call_operand(ctx, descriptor, expr.span);
    let mut operands = Vec::with_capacity(args.len() + 1);
    operands.push(descriptor.value);
    operands.extend(args);
    let result = emit_descriptor_invoker_value(
        ctx,
        Op::ExprCall,
        operands,
        callable_profile_immediate(),
        result_type,
        expr.span,
    );
    stage_call_result(ctx, result_staging.as_ref(), result, expr.span);
    if let Some(slot) = descriptor_owner {
        retire_owned_call_operand(ctx, slot, expr.span);
    }
    Some(take_prepublished_call_result(
        ctx,
        result_staging,
        result,
        expr.span,
    ))
}

/// Returns the conservative return-to-argument alias summary for static dispatch.
pub(super) fn static_method_return_arg_alias(
    ctx: &LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
    method: &str,
) -> ReturnArgAlias {
    let Some(class_name) = static_receiver_class_name(ctx, receiver) else {
        return ReturnArgAlias::Unknown;
    };
    let method_key = php_symbol_key(method);
    let Some(class_info) = ctx.classes.get(&class_name) else {
        return ReturnArgAlias::Unknown;
    };
    if !matches!(receiver, StaticReceiver::Static)
        || class_info.is_final
        || class_info.final_static_methods.contains(&method_key)
    {
        return class_static_method_return_arg_alias(ctx, &class_name, &method_key)
            .unwrap_or(ReturnArgAlias::Unknown);
    }

    let mut summary: Option<ReturnArgAlias> = None;
    for candidate in ctx.classes.keys() {
        if !is_same_or_descendant_class(ctx, candidate, &class_name) {
            continue;
        }
        let Some(alias) = class_static_method_return_arg_alias(ctx, candidate, &method_key) else {
            continue;
        };
        summary = Some(match summary {
            Some(current) => current.merge(&alias),
            None => alias,
        });
    }
    summary.unwrap_or(ReturnArgAlias::Unknown)
}

/// Resolves one class's static implementation and its source alias summary.
pub(super) fn class_static_method_return_arg_alias(
    ctx: &LoweringContext<'_, '_>,
    class_name: &str,
    method_key: &str,
) -> Option<ReturnArgAlias> {
    let class_info = ctx.classes.get(class_name)?;
    class_info.static_methods.get(method_key)?;
    let impl_class = class_info
        .static_method_impl_classes
        .get(method_key)
        .map(String::as_str)
        .unwrap_or(class_name);
    Some(
        ctx.return_alias_summaries
            .method(impl_class, method_key)
            .cloned()
            .unwrap_or(ReturnArgAlias::Unknown),
    )
}

/// Returns the implementation signature used by the static method symbol that will run.
pub(super) fn static_method_implementation_signature<'a>(
    ctx: &'a LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
    method: &str,
) -> Option<&'a FunctionSig> {
    let class_name = static_receiver_class_name(ctx, receiver)?;
    let key = php_symbol_key(method);
    let receiver_info = ctx.classes.get(class_name.as_str())?;
    let impl_class = receiver_info
        .static_method_impl_classes
        .get(&key)
        .map(String::as_str)
        .unwrap_or(class_name.as_str());
    ctx.classes
        .get(impl_class)
        .and_then(|class_info| class_info.static_methods.get(&key))
}

/// Returns the declared result type for a static method call before its arguments are lowered.
///
/// A `static::m()` that dispatches over redeclarations of a private method answers the joined
/// type its dispatch stores (`private_late_static_calls`).
pub(in crate::ir_lower) fn static_method_call_expr_type_for_ir(
    ctx: &LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
    method: &str,
) -> Option<PhpType> {
    super::private_late_static_calls::private_late_static_result_type(ctx, receiver, method)
        .or_else(|| lexical_static_method_call_expr_type_for_ir(ctx, receiver, method))
}

/// Returns the result type of the static method `receiver` names, without late-bound dispatch.
pub(super) fn lexical_static_method_call_expr_type_for_ir(
    ctx: &LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
    method: &str,
) -> Option<PhpType> {
    let nominal = static_method_implementation_signature(ctx, receiver, method)
        .or_else(|| lexical_instance_static_call_signature(ctx, receiver, method))
        .map(|signature| normalize_value_php_type(crate::types::eir_value_php_type(&signature.return_type)))?;
    match (
        static_method_late_static_return_for_ir(ctx, receiver, method),
        static_late_binding_receiver_type_for_ir(ctx, receiver),
    ) {
        (Some(return_type), Some(receiver_type)) => Some(late_static_return_type_for_ir(
            ctx,
            &return_type,
            &receiver_type,
        )),
        _ => Some(nominal),
    }
}

/// Returns the instance-method signature used by `self::method()` or `parent::method()`.
pub(super) fn lexical_instance_static_call_signature<'a>(
    ctx: &'a LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
    method: &str,
) -> Option<&'a FunctionSig> {
    if !matches!(receiver, StaticReceiver::Self_ | StaticReceiver::Parent) {
        return None;
    }
    let class_name = static_receiver_class_name(ctx, receiver)?;
    let key = php_symbol_key(method);
    class_method_signature(ctx, &class_name, &key)
}

/// Resolves a static receiver to a concrete class name when lexical metadata is available.
pub(crate) fn static_receiver_class_name(
    ctx: &LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
) -> Option<String> {
    // A receiver written `Box<int>::of()` names `Box` until instantiation renames
    // it, and this pass can run on a generic function's template body — which is
    // walked and then stripped, never instantiated.
    let receiver = &receiver.written_class_receiver();
    match receiver {
        // A generic receiver is instantiated into an ordinary named one before type checking;
        // a template has no class to reach through.
        StaticReceiver::Generic(_) => unreachable!(
            "StaticReceiver::Generic must be instantiated by generics::classes"
        ),
        StaticReceiver::Named(name) => Some(name.as_str().trim_start_matches('\\').to_string()),
        StaticReceiver::Self_ | StaticReceiver::Static => ctx.current_class.clone(),
        StaticReceiver::Parent => {
            let current = ctx.current_class.as_deref()?;
            ctx.classes.get(current).and_then(|class_info| class_info.parent.clone())
        }
        StaticReceiver::Dynamic(_) => None,
    }
}

/// Raises the deprecations of initializing backed enum `enum_name`, which php-src does on
/// `from()`/`tryFrom()` and on the first fetch of any of its constants or cases: every constant
/// of the enum it has not evaluated yet is evaluated.
pub(super) fn emit_backed_enum_initialization(ctx: &mut LoweringContext<'_, '_>, enum_name: &str, span: crate::span::Span) {
    let enum_name = enum_name.trim_start_matches('\\');
    let backed = ctx.enums.get(enum_name).is_some_and(|info| info.backing_type.is_some());
    if backed && crate::ir_lower::property_default_errors::class_initialization_reports(ctx, enum_name) {
        crate::ir_lower::property_default_errors::emit_initialization_deprecations(ctx, enum_name, span);
    }
}

/// Returns whether an `FFI::addr()` argument is passed as a temporary rvalue.
///
/// php-src declares the parameter `@prefer-ref`: a variable, property, or element reaches the
/// method as a reference and may be addressed even when it already holds an `FFI::addr()`
/// pointer, while any other expression is a temporary. The direct CData field/element reads
/// rewritten into `__elephc_field_view`/`__elephc_place`/`__elephc_offset_view` build
/// references too, so they stay addressable. A fresh `FFI::new`/`FFI::cast` result is handled
/// by `is_fresh_cdata_expression` first; every other temporary goes through
/// `__elephc_addr_rvalue`, which rejects a temporary pointer and retains the source.
fn is_ffi_addr_temporary(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Variable(_)
        | ExprKind::PropertyAccess { .. }
        | ExprKind::DynamicPropertyAccess { .. }
        | ExprKind::StaticPropertyAccess { .. }
        | ExprKind::ArrayAccess { .. }
        | ExprKind::Reference(_) => false,
        ExprKind::StaticMethodCall { receiver, method, .. } => {
            let place_view = matches!(
                receiver,
                StaticReceiver::Named(name)
                    if name.trim_start_matches('\\').eq_ignore_ascii_case("FFI")
            ) && matches!(
                php_symbol_key(method).as_str(),
                "__elephc_field_view" | "__elephc_place" | "__elephc_offset_view"
            );
            !place_view
        }
        ExprKind::NamedArg { value, .. } => is_ffi_addr_temporary(value),
        _ => true,
    }
}

/// Returns whether an expression is an unshared CData temporary this call just allocated.
///
/// `FFI::addr()` transfers ownership only for an unshared receiver. The compiler cannot see
/// PHP reference counts from the lowering pass, so it limits the transfer to constructors that
/// always return a fresh allocation (`FFI::new()`, `$ffi->new()`, `FFI::cast()`); every other
/// expression keeps the retaining path and never steals storage reachable from a field,
/// element, variable, or returned object.
fn is_fresh_cdata_expression(ctx: &LoweringContext<'_, '_>, expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::StaticMethodCall { receiver: StaticReceiver::Named(name), method, .. } => {
            name.trim_start_matches('\\').eq_ignore_ascii_case("FFI")
                && matches!(php_symbol_key(method).as_str(), "new" | "cast")
        }
        ExprKind::MethodCall { object, method, .. } => {
            php_symbol_key(method) == "new"
                && matches!(
                    super::array_cast_source::array_cast_source_type_for_ir(ctx, object).codegen_repr(),
                    PhpType::Object(class) if class.trim_start_matches('\\').eq_ignore_ascii_case("FFI")
                )
        }
        _ => false,
    }
}

/// Returns the `@prefer-ref` argument positions of one ext/ffi method.
fn ffi_place_argument_positions(method: &str) -> &'static [usize] {
    match method {
        "free" | "typeof" | "addr" | "sizeof" | "alignof" | "isnull" | "memset" | "string" => &[0],
        "cast" => &[1],
        "memcpy" | "memcmp" => &[0, 1],
        _ => &[],
    }
}

/// Returns the parameter names of one ext/ffi method that accept a CData place view.
///
/// Named arguments are matched by name, so a name outside this set (`memset`'s `value` or
/// `size`) must keep its ordinary scalar read.
fn ffi_place_parameter_names(method: &str) -> &'static [&'static str] {
    match method {
        "free" | "typeof" | "addr" | "sizeof" | "alignof" | "isNull" | "memset" | "string" | "cast" => &["ptr"],
        "memcpy" => &["to", "from"],
        "memcmp" => &["ptr1", "ptr2"],
        _ => &[],
    }
}

/// Rewrites direct CData place reads in `@prefer-ref` argument positions into place views.
///
/// Returns `None` when nothing changed so the caller keeps the original argument slice.
fn rewrite_ffi_place_arguments(
    ctx: &LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
    method: &str,
    args: &[Expr],
) -> Option<Vec<Expr>> {
    let StaticReceiver::Named(name) = receiver else { return None };
    if !name.trim_start_matches('\\').eq_ignore_ascii_case("FFI") {
        return None;
    }
    let positions = ffi_place_argument_positions(&php_symbol_key(method));
    if positions.is_empty() {
        return None;
    }
    let place_names = ffi_place_parameter_names(&php_symbol_key(method));
    let mut rewritten = args.to_vec();
    let mut changed = false;
    for (index, argument) in args.iter().enumerate() {
        // Named arguments are matched to parameters by name, not by source position. Only a
        // parameter that itself needs a place view may be rewritten; `memset(value: ...)` and
        // `memset(size: ...)` must keep their numeric reads.
        if let ExprKind::NamedArg { name, value } = &argument.kind {
            if !place_names.contains(&name.as_str()) {
                continue;
            }
            if let Some(place) = ffi_place_expression(ctx, value) {
                rewritten[index] = Expr::new(
                    ExprKind::NamedArg { name: name.clone(), value: Box::new(place) },
                    argument.span,
                );
                changed = true;
            }
            continue;
        }
        if !positions.contains(&index) {
            continue;
        }
        if let Some(place) = ffi_place_expression(ctx, argument) {
            rewritten[index] = place;
            changed = true;
        }
    }
    changed.then_some(rewritten)
}

/// Builds the place-view call for one direct property/element read, or `None`.
fn ffi_place_expression(ctx: &LoweringContext<'_, '_>, expr: &Expr) -> Option<Expr> {
    let receiver = match &expr.kind {
        ExprKind::PropertyAccess { object, .. }
        | ExprKind::DynamicPropertyAccess { object, .. } => object.as_ref(),
        ExprKind::ArrayAccess { array, .. } => array.as_ref(),
        _ => return None,
    };
    // Ordinary PHP arrays and properties keep their normal reads. Only a receiver that is
    // statically (or possibly) CData needs the place view; wrapping `$items[0]` or
    // `$strings[0]` would hand the helper a non-CData value or lose its declared type.
    if !(super::callable_probes::is_ffi_cdata_expr(ctx, receiver)
        || super::callable_probes::may_hold_ffi_cdata(ctx, receiver))
    {
        return None;
    }
    let helper = |method: &str, arguments: Vec<Expr>| {
        Expr::new(
            ExprKind::StaticMethodCall {
                receiver: StaticReceiver::Named(crate::names::Name::unqualified("FFI")),
                method: method.to_string(),
                args: arguments,
            },
            expr.span,
        )
    };
    match &expr.kind {
        ExprKind::PropertyAccess { object, property } => Some(helper(
            "__elephc_field_view",
            vec![
                (**object).clone(),
                Expr::new(ExprKind::StringLiteral(property.clone()), expr.span),
            ],
        )),
        ExprKind::DynamicPropertyAccess { object, property } => Some(helper(
            "__elephc_place",
            vec![(**object).clone(), (**property).clone()],
        )),
        ExprKind::ArrayAccess { array, index } => Some(helper(
            "__elephc_offset_view",
            vec![(**array).clone(), (**index).clone()],
        )),
        _ => None,
    }
}
