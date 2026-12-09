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
    if let Some(value) = super::method_calls::lower_doc_inline_call(ctx, args, expr) {
        return value;
    }
    if parent_constructor_reaches_builtin_throwable(ctx, receiver, method) {
        let parent = ctx
            .current_class
            .as_ref()
            .and_then(|current| ctx.classes.get(current.trim_start_matches('\\')))
            .and_then(|info| info.parent.clone());
        if let Some(refusal) = parent.and_then(|parent| {
            super::object_construction::lower_surplus_throwable_constructor_call(
                ctx, &parent, args, expr.span, PhpType::Void,
            )
        }) {
            return refusal;
        }
    }
    let call = lower_static_method_call_bound(
        ctx, receiver, method, args, expr, None, StaticCallBinding::Lexical,
    );
    crate::ir_lower::gradual_coercions::narrow_doc_call_result(ctx, call, expr)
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
    // An argument the checker PROVED cannot bind. php decides this when the call runs, so the
    // build stands and the call site throws php's own `TypeError` -- see
    // `ThrowAccessKind::ArgumentType`.
    if let Some((class_name, message)) = ctx
        .throw_access_sites
        .get(&(ctx.loop_storage_scope.clone(), expr.span))
        .and_then(|info| match &info.kind {
            crate::types::ThrowAccessKind::ArgumentType { message } => {
                Some(("TypeError", message.clone()))
            }
            // A `self::`/`parent::` call to a method the class lacks: php's `Error` when it runs.
            crate::types::ThrowAccessKind::UndefinedMethod { message } => {
                Some(("Error", message.clone()))
            }
            _ => None,
        })
    {
        return crate::ir_lower::stmt::lower_throw_access_class_expr(
            ctx,
            class_name,
            &message,
            expr.span,
        );
    }
    if let Some(call) = crate::types::late_static_dispatch::static_receiver_instance_method_call(
        ctx.classes,
        ctx.current_class.as_deref(),
        !ctx.local_slots.contains_key("this"),
        receiver,
        method,
        args,
        expr.span,
    ) {
        return lower_expr(ctx, &call);
    }
    if let Some(value) = lower_scoped_parent_call(ctx, receiver, method, args, expr) {
        return value;
    }
    // `C::m(...$a)` / `self::m(...$a)` into by-reference parameters: the descriptor invoker binds
    // each one to its unpacked element (and the signature makes plain elements references), as
    // the direct function form does. `static::` keeps its late-bound path.
    if args.iter().any(super::is_spread_arg)
        && matches!(receiver, StaticReceiver::Named(_) | StaticReceiver::Self_)
    {
        let sig = static_method_implementation_signature(ctx, receiver, method).cloned();
        if let (Some(sig), Some(class_name)) = (sig, static_receiver_class_name(ctx, receiver)) {
            if crate::types::call_args::spread_reaches_by_ref_suffix(&sig, args) {
                let callback = Expr::new(
                    ExprKind::StringLiteral(format!("{class_name}::{method}")),
                    expr.span,
                );
                let outer = std::mem::replace(&mut ctx.direct_by_ref_unpack, true);
                let result = super::descriptor_invoke::lower_call_user_func_descriptor_invoke(
                    ctx, &callback, args, Some(&sig), expr,
                )
                .expect("by-reference spread static descriptor invocation");
                ctx.direct_by_ref_unpack = outer;
                return result;
            }
        }
    }
    if let Some(value) = lower_late_static_dispatch_ladder(ctx, receiver, method, args, expr) {
        return value;
    }
    if matches!(receiver, StaticReceiver::Named(name) if name.trim_start_matches('\\') == "ReflectionReference")
        && php_symbol_key(method) == "fromarrayelement"
    {
        let sig = static_method_implementation_signature(ctx, receiver, method).cloned();
        let operands = lower_args_with_signature(ctx, sig.as_ref(), args);
        release_owned_call_arg_temporaries(
            ctx,
            &operands,
            None,
            &ReturnArgAlias::None,
            expr.span,
        );
        return lower_null(ctx, expr);
    }
    // `Closure::fromCallable($value)` of a gradual (`mixed`) value in a build without the interpreter: the
    // callable normalization every callable-typed boundary already uses turns the value into a
    // callable descriptor (a Closure here), raising php's TypeError when it is not callable.
    if crate::no_interpreter::is_enabled() {
        if let StaticReceiver::Named(name) = receiver {
            if name.trim_start_matches('\\') == "Closure"
                && php_symbol_key(method) == "fromcallable"
                && args.len() == 1
                && !matches!(args[0].kind, ExprKind::NamedArg { .. } | ExprKind::Spread(_))
                // An array pair whose method name is only known at run time
                // (`Closure::fromCallable([$context, $name])` in Carbon's mixins and Laravel's
                // `Component::createVariableFromMethod()`) took the eval bridge otherwise.
                && matches!(
                    materialized_expr_type_for_merge(ctx, &args[0]).codegen_repr(),
                    PhpType::Mixed
                        | PhpType::Union(_)
                        | PhpType::Array(_)
                        | PhpType::AssocArray { .. }
                )
            {
                use crate::synthetic_class::{e_binop, e_call, e_new, e_not, e_str, e_var, s_if, s_throw};
                // A plain variable is read twice as it is; any other expression is evaluated once
                // into a scratch local first.
                let plain = matches!(args[0].kind, ExprKind::Variable(_));
                // The scratch is a generated local: invisible to `get_defined_vars()`, `compact()`
                // and eval scopes, and released below so it holds no object past the call.
                // It is declared with the argument's own type: an array stored into a slot declared
                // `mixed` was released as a box, leaking the array and its elements.
                let scratch_type = materialized_expr_type_for_merge(ctx, &args[0]).codegen_repr();
                let scratch = (!plain).then(|| {
                    ctx.declare_synthetic_php_local(scratch_type.clone())
                });
                let value_name = match &args[0].kind {
                    ExprKind::Variable(name) if plain => name.clone(),
                    _ => scratch.clone().expect("a non-variable argument has a scratch"),
                };
                let callable_value_name: &str = value_name.as_str();
                if !plain {
                    let source = Stmt::new(
                        StmtKind::Assign { name: value_name.clone(), value: args[0].clone() },
                        expr.span,
                    );
                    super::super::stmt::lower_stmt(ctx, &source);
                }
                // php raises a TypeError for anything it cannot make a Closure of. A two-element
                // array is left to the conversion below: it resolves the method with this call's
                // scope, as php does, while the run-time `is_callable()` sees public methods only
                // (`[$this, 'getEnv']` names a protected method Symfony's container converts).
                let refuse = |message: Expr| s_throw(e_new("TypeError", vec![message]));
                let array_pair = e_binop(
                    e_call("is_array", vec![e_var(callable_value_name)]),
                    crate::parser::ast::BinOp::And,
                    e_binop(
                        e_call("count", vec![e_var(callable_value_name)]),
                        crate::parser::ast::BinOp::StrictEq,
                        crate::synthetic_class::e_int(2),
                    ),
                );
                // A `"Class::method"` string names a method the calling scope may reach even where
                // the public `is_callable()` probe cannot (`'Cls::privateStatic'` inside `Cls`), so it
                // is left to the conversion below, like the array pair.
                // Only a value that can be a string needs the probe: the backend has no string
                // coercion of an array-typed operand, even in a branch `is_string()` guards.
                let may_be_string = ctx.local_types.get(callable_value_name).map_or(true, |ty| {
                    matches!(ty.codegen_repr(), PhpType::Str | PhpType::Mixed | PhpType::Union(_))
                });
                let pair = if may_be_string {
                    let scoped_name = e_binop(
                        e_call("is_string", vec![e_var(callable_value_name)]),
                        crate::parser::ast::BinOp::And,
                        e_call("str_contains", vec![e_var(callable_value_name), e_str("::")]),
                    );
                    e_binop(array_pair, crate::parser::ast::BinOp::Or, scoped_name)
                } else {
                    array_pair
                };
                let guard = s_if(
                        e_binop(
                            e_not(e_call("is_callable", vec![e_var(callable_value_name)])),
                            crate::parser::ast::BinOp::And,
                            e_not(pair),
                        ),
                    vec![s_if(
                            e_call("is_string", vec![e_var(callable_value_name)]),
                        vec![refuse(e_binop(
                            e_binop(
                                e_str("Failed to create closure from callable: function \""),
                                crate::parser::ast::BinOp::Concat,
                                        e_var(callable_value_name),
                            ),
                            crate::parser::ast::BinOp::Concat,
                            e_str("\" not found or invalid function name"),
                        ))],
                        vec![],
                        Some(vec![refuse(e_str("Failed to create closure from callable: no array or string given"))]),
                    )],
                    vec![],
                    None,
                );
                super::super::stmt::lower_stmt(ctx, &guard);
                // An object pair naming a method its class lacks (and no `__call` answers) is php's
                // TypeError too; the conversion below would only fatal on it.
                {
                    use crate::parser::ast::BinOp::{And, Concat};
                    let v = || e_var(callable_value_name);
                    let element = |key: i64| {
                        crate::synthetic_class::e_index(v(), crate::synthetic_class::e_int(key))
                    };
                    let has_key = |key: i64| {
                        e_call("array_key_exists", vec![crate::synthetic_class::e_int(key), v()])
                    };
                    let missing = [
                        e_call("is_array", vec![v()]),
                        has_key(0),
                        has_key(1),
                        e_call("is_object", vec![element(0)]),
                        e_call("is_string", vec![element(1)]),
                        e_not(e_call("method_exists", vec![element(0), element(1)])),
                        e_not(e_call("method_exists", vec![element(0), e_str("__call")])),
                    ]
                    .into_iter()
                    .reduce(|left, right| e_binop(left, And, right))
                    .expect("the condition has terms");
                    let message = [
                        e_str("Failed to create closure from callable: class "),
                        e_call("get_class", vec![element(0)]),
                        e_str(" does not have a method \""),
                        element(1),
                        e_str("\""),
                    ]
                    .into_iter()
                    .reduce(|left, right| e_binop(left, Concat, right))
                    .expect("the message has parts");
                    let missing_method = s_if(missing, vec![refuse(message)], vec![], None);
                    super::super::stmt::lower_stmt(ctx, &missing_method);
                }
                // The factory wraps what the value names in a Closure of its own: converting it with
                // the plain callable boundary kept the string or array it was spelled as, which
                // `get_class()` reported back instead of "Closure".
                let callable = super::dynamic_callable_factory::lower(
                    ctx,
                    &[e_var(callable_value_name)],
                    method,
                    expr,
                );
                super::lazy_isset::release_evaluated_once(ctx, scratch, expr.span);
                return callable;
            }
        }
    }
    // `Closure::bind($closure, $newThis [, $scope])` — static form of bindTo.
    if let StaticReceiver::Named(name) = receiver {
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
    if matches!(receiver, StaticReceiver::Named(_)) && plain_positional_call_args(args) {
        if let Some(class_name) = static_receiver_class_name(ctx, receiver) {
            if !ctx.classes.contains_key(class_name.as_str()) {
                // A build without the interpreter has no autoloader or interpreter that could supply the class:
                // a class that is neither compiled nor a builtin simply does not exist, which is
                // php's own `Class "X" not found` Error.
                if crate::no_interpreter::is_enabled()
                    && !ctx.enums.contains_key(class_name.as_str())
                    && !ctx.interfaces.contains_key(class_name.as_str())
                    && elephc_builtin_contract::lookup_class(class_name.as_str().trim_start_matches('\\')).is_none()
                {
                    return super::late_bound_call::lower_no_interpreter_class_not_found(
                        ctx,
                        class_name.as_str(),
                        expr,
                    );
                }
                ctx.declare_eval_context_local();
                let operands = lower_args_with_signature(ctx, None, args);
                let name = format!("{}::{}", class_name, dispatch_method);
                let data = ctx.intern_string(&name);
                let call = ctx.emit_value(
                    Op::EvalStaticMethodCall,
                    operands.clone(),
                    Some(Immediate::Data(data)),
                    PhpType::Mixed,
                    Op::EvalStaticMethodCall.default_effects(),
                    Some(expr.span),
                );
                // The bridge boxes each operand with a reference of its own and answers with a
                // cell it retained, so a temporary argument -- the `[$object, 'm']` of
                // `Closure::fromCallable()` -- is still this frame's to drop.
                release_owned_call_arg_temporaries(
                    ctx,
                    &operands,
                    Some(call.value),
                    &ReturnArgAlias::None,
                    expr.span,
                );
                return call;
            }
        }
    }
    // `Later::method(...$args)` on a class only an eval declares: the plain route above carries one
    // boxed operand per argument, which a spread cannot supply. The same call through the
    // callable-array bridge takes the whole argument array, spreads and all -- PHP's own meaning
    // for it. Laravel's `Stringable::trim()` is `Str::trim(...array_merge([$this->value],
    // func_get_args()))` and every call died on `Class "Illuminate\Support\Str" not found`.
    //
    // Named arguments take the same route: an array key that is a string IS php's named
    // argument for `call_user_func_array`. `Str::ascii()` calls
    // `ASCII::to_ascii($value, $language, replace_single_chars_only: false)` on a class the
    // autoloader supplies, and a named-argument call to a class unknown at compile time was
    // compiled into a `Class "..." not found` fatal that never reached the autoloader.
    if matches!(receiver, StaticReceiver::Named(_)) && !plain_positional_call_args(args) {
        if let Some(class_name) = static_receiver_class_name(ctx, receiver) {
            if !ctx.classes.contains_key(class_name.as_str()) {
                // The positional route's no-interpreter rule: Laravel's `ApplicationBuilder` calls
                // `Folio::route($pages, middleware: ...)` behind `class_exists(Folio::class)`, and
                // laravel/folio is not installed.
                if crate::no_interpreter::is_enabled()
                    && !ctx.enums.contains_key(class_name.as_str())
                    && !ctx.interfaces.contains_key(class_name.as_str())
                    && elephc_builtin_contract::lookup_class(class_name.as_str().trim_start_matches('\\')).is_none()
                {
                    return super::late_bound_call::lower_no_interpreter_class_not_found(
                        ctx,
                        class_name.as_str(),
                        expr,
                    );
                }
                ctx.declare_eval_context_local();
                let callable = Expr::new(
                    ExprKind::ArrayLiteral(vec![
                        Expr::new(ExprKind::StringLiteral(class_name), expr.span),
                        Expr::new(ExprKind::StringLiteral(dispatch_method.to_string()), expr.span),
                    ]),
                    expr.span,
                );
                let arguments = if crate::types::call_args::has_named_args(args) {
                    let entries = args
                        .iter()
                        .map(|arg| match &arg.kind {
                            ExprKind::Spread(inner) => {
                                crate::parser::ast::ArrayEntry::Spread(inner.as_ref().clone())
                            }
                            ExprKind::NamedArg { name, value } => {
                                crate::parser::ast::ArrayEntry::Keyed(
                                    Expr::new(ExprKind::StringLiteral(name.clone()), arg.span),
                                    value.as_ref().clone(),
                                )
                            }
                            _ => crate::parser::ast::ArrayEntry::Value(arg.clone()),
                        })
                        .collect();
                    Expr::new(ExprKind::ArrayLiteralMixed(entries), expr.span)
                } else {
                    Expr::new(ExprKind::ArrayLiteral(args.to_vec()), expr.span)
                };
                let rewritten = Expr::new(
                    ExprKind::FunctionCall {
                        name: crate::names::Name::unqualified("call_user_func_array"),
                        args: vec![callable, arguments],
                    },
                    expr.span,
                );
                return lower_expr(ctx, &rewritten);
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
    // The preparation checks a `mixed` variable bound to a scalar by-reference parameter, and
    // its `TypeError` names the callee.
    let prepare_class = static_receiver_class_name(ctx, receiver)
        .unwrap_or_else(|| receiver_name(receiver).to_string());
    let prepare_description = ctx.call_description.replace(
        super::scalar_param_guards::method_guard_description(ctx, &prepare_class, dispatch_method, true),
    );
    let prepared = sig.as_ref().and_then(|signature| {
        ref_place_args::prepare_ref_place_args(ctx, signature, call_args)
    });
    ctx.call_description = prepare_description;
    let call_args = prepared
        .as_ref()
        .map(|(call_args, _)| call_args.as_slice())
        .unwrap_or(call_args);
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
    let previous_description = ctx.call_description.replace(
        super::scalar_param_guards::method_guard_description(ctx, &callee_description, dispatch_method, true),
    );
    let previous_call_site = ctx.call_site_span.replace(expr.span);
    // `static::m()` is late bound; every other receiver names the method PHP runs.
    let exact_binding = !matches!(receiver, StaticReceiver::Static | StaticReceiver::Dynamic(_));
    let previous_exact_binding =
        std::mem::replace(&mut ctx.exact_binding_call_site, exact_binding.then_some(expr.span));
    let operands = match lower_boxed_int_enum_factory_argument(
        ctx, receiver, dispatch_method, sig.as_ref(), call_args,
    ) {
        Some(operands) => operands,
        None => lower_user_args_with_signature(ctx, sig.as_ref(), call_args),
    };
    ctx.call_description = previous_description;
    ctx.call_site_span = previous_call_site;
    ctx.exact_binding_call_site = previous_exact_binding;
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
    // A lexical `parent::__construct()` reaching the builtin Exception/Error constructor is lowered
    // inline: a trailing operand tells it whether the call was written with no argument at all (`0`),
    // in which case the receiver keeps its own message, as php-src does.
    if parent_constructor_reaches_builtin_throwable(ctx, receiver, dispatch_method) {
        let given = i64::from(!args.is_empty());
        call_operands.push(lower_expr(ctx, &Expr::new(ExprKind::IntLiteral(given), expr.span)).value);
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
    if let Some((_, plans)) = prepared {
        ref_place_args::write_back_ref_place_args(ctx, plans);
    }
    finish_reference_return_value(ctx, call, reference_staging, expr.span)
}

/// Lowers `parent::method()` written in a closure whose class has no parent.
///
/// php resolves `parent` against the scope the closure is BOUND to (`$f->bindTo($object, $scope)`),
/// so the target is the method of the scope's parent class, called without virtual dispatch and
/// with `$this` forwarded. The scope is only known when the closure runs: it is the hidden scope
/// capture, read through `self::class` (`Op::ClosureScopeClassName`). The call becomes a ladder
/// over the classes that can be somebody's parent and have the method, keyed on
/// `get_parent_class(self::class)`; each arm is an ordinary `Parent::method()` call, which the
/// closure body may make because it carries the scope capture and a bound `$this`
/// (`closure_forwards_this_to_any_class`). It ends in php's own error when no arm matches, so a
/// scope with no parent behaves as php does. The checker types the call `mixed`.
fn lower_scoped_parent_call(
    ctx: &mut LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
    method: &str,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    if !matches!(receiver, StaticReceiver::Parent)
        || !ctx.local_slots.contains_key(crate::names::CLOSURE_SCOPE_LOCAL)
    {
        return None;
    }
    let current = ctx.current_class.as_ref()?;
    if ctx.classes.get(current)?.parent.is_some() {
        return None;
    }
    let key = php_symbol_key(method);
    // An arm is only emitted for a method that can take THIS call's positional arguments. php
    // checks the count when the call runs, so a class whose `m` needs more (Symfony's
    // `AbstractAdapter::get(string $key, callable $callback, ...)` beside the parameter bag's
    // `get(string $name)`) merely throws if the scope ever resolves there -- but its arm made the
    // backend refuse the whole closure ("method call ... with 3 operands for 6 physical ... ABI
    // params"), which handed `Descriptor` and its subclasses to the interpreter. Spread or named
    // arguments are left to the ordinary call checks.
    let positional = (!args.iter().any(|arg| {
        matches!(arg.kind, ExprKind::Spread(_) | ExprKind::NamedArg { .. })
    }))
    .then_some(args.len());
    let accepts = |sig: &crate::types::FunctionSig| {
        let Some(count) = positional else {
            return true;
        };
        let regular = crate::types::call_args::regular_param_count(sig);
        let required = sig
            .defaults
            .iter()
            .take(regular)
            .take_while(|default| default.is_none())
            .count();
        count >= required && (sig.variadic.is_some() || count <= regular)
    };
    let mut parents: Vec<&String> = ctx
        .classes
        .values()
        .filter_map(|info| info.parent.as_ref())
        .collect();
    parents.sort();
    parents.dedup();
    let targets: Vec<String> = parents
        .into_iter()
        .filter(|parent| {
            ctx.classes.get(*parent).is_some_and(|info| {
                let callable = |visibility: Option<&Visibility>| visibility != Some(&Visibility::Private);
                (info.methods.get(&key).is_some_and(|sig| accepts(sig))
                    && !info.abstract_methods.contains(&key)
                    && callable(info.method_visibilities.get(&key)))
                    || (info.static_methods.get(&key).is_some_and(|sig| accepts(sig))
                        && !info.abstract_static_methods.contains(&key)
                        && callable(info.static_method_visibilities.get(&key)))
            })
        })
        .cloned()
        .collect();
    let span = expr.span;
    let message = Expr::new(
        ExprKind::StringLiteral("Cannot access \"parent\" when current class scope has no parent".to_string()),
        span,
    );
    let error = Expr::new(
        ExprKind::NewObject {
            class_name: crate::names::Name::unqualified("Error"),
            args: vec![message],
        },
        span,
    );
    let mut ladder = Expr::new(ExprKind::Throw(Box::new(error)), span);
    for target in targets.iter().rev() {
        let scope_parent = Expr::new(
            ExprKind::FunctionCall {
                name: crate::names::Name::unqualified("get_parent_class"),
                args: vec![Expr::new(
                    ExprKind::ClassConstant { receiver: StaticReceiver::Self_ },
                    span,
                )],
            },
            span,
        );
        let condition = Expr::new(
            ExprKind::BinaryOp {
                left: Box::new(scope_parent),
                op: crate::parser::ast::BinOp::StrictEq,
                right: Box::new(Expr::new(ExprKind::StringLiteral(target.clone()), span)),
            },
            span,
        );
        let call = Expr::new(
            ExprKind::StaticMethodCall {
                receiver: StaticReceiver::Named(crate::names::Name::from_parts(
                    crate::names::NameKind::FullyQualified,
                    target.split('\\').map(str::to_string).collect(),
                )),
                method: method.to_string(),
                args: args.to_vec(),
            },
            span,
        );
        ladder = Expr::new(
            ExprKind::Ternary {
                condition: Box::new(condition),
                then_expr: Box::new(call),
                else_expr: Box::new(ladder),
            },
            span,
        );
    }
    let value = lower_expr(ctx, &ladder);
    let value_ty = ctx.builder.value_php_type(value.value);
    if matches!(value_ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_)) {
        return Some(value);
    }
    Some(ctx.box_value_as_mixed(value, value_ty, Some(span)))
}

/// Returns whether this body is a rebindable closure with a bound `$this`, which may forward that
/// `$this` to an instance method of any class through `Class::method()` syntax.
pub(super) fn closure_forwards_this_to_any_class(ctx: &LoweringContext<'_, '_>) -> bool {
    ctx.local_slots.contains_key(crate::names::CLOSURE_SCOPE_LOCAL)
        && ctx.local_slots.contains_key("this")
}

/// Lowers `static::method()` for a method only DESCENDANTS of the current class declare.
///
/// PHP resolves the call against the late-static class when it runs, and a protected method of a
/// subclass is reachable from the parent's scope. The call becomes a ladder over the late-static
/// class name: one `Class::method()` call per descendant that has the method (each carries that
/// exact class as the called class, so `static::` inside the target still resolves right), ending
/// in the ordinary `__callStatic` fallback when the class has one and in PHP's own
/// "Call to undefined method" error otherwise. No stub is added to the parent, so visibility,
/// `method_exists()` and `__callStatic` keep their PHP meaning. The checker types the call
/// `mixed`, and the ladder's value is boxed to match.
fn lower_late_static_dispatch_ladder(
    ctx: &mut LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
    method: &str,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    if !matches!(receiver, StaticReceiver::Static) {
        return None;
    }
    if ctx.late_static_ladder_fallbacks.remove(&expr.span) {
        return None;
    }
    let current = ctx.current_class.clone()?;
    let targets = crate::types::late_static_dispatch::child_only_static_targets(
        ctx.classes,
        &current,
        &php_symbol_key(method),
    );
    if targets.is_empty() {
        return None;
    }
    let span = expr.span;
    let static_class = || Expr::new(ExprKind::ClassConstant { receiver: StaticReceiver::Static }, span);
    let has_call_static = ctx
        .classes
        .get(&current)
        .is_some_and(|info| info.static_methods.contains_key("__callstatic"));
    let mut ladder = if has_call_static {
        ctx.late_static_ladder_fallbacks.insert(span);
        expr.clone()
    } else {
        let message = Expr::new(
            ExprKind::BinaryOp {
                left: Box::new(Expr::new(
                    ExprKind::BinaryOp {
                        left: Box::new(Expr::new(
                            ExprKind::StringLiteral("Call to undefined method ".to_string()),
                            span,
                        )),
                        op: crate::parser::ast::BinOp::Concat,
                        right: Box::new(static_class()),
                    },
                    span,
                )),
                op: crate::parser::ast::BinOp::Concat,
                right: Box::new(Expr::new(
                    ExprKind::StringLiteral(format!("::{}()", method)),
                    span,
                )),
            },
            span,
        );
        let error = Expr::new(
            ExprKind::NewObject {
                class_name: crate::names::Name::unqualified("Error"),
                args: vec![message],
            },
            span,
        );
        Expr::new(ExprKind::Throw(Box::new(error)), span)
    };
    for target in targets.iter().rev() {
        let named = StaticReceiver::Named(crate::names::Name::from_parts(
            crate::names::NameKind::FullyQualified,
            target.split('\\').map(str::to_string).collect(),
        ));
        let condition = Expr::new(
            ExprKind::BinaryOp {
                left: Box::new(static_class()),
                op: crate::parser::ast::BinOp::StrictEq,
                right: Box::new(Expr::new(ExprKind::StringLiteral(target.clone()), span)),
            },
            span,
        );
        let call = Expr::new(
            ExprKind::StaticMethodCall {
                receiver: named,
                method: method.to_string(),
                args: args.to_vec(),
            },
            span,
        );
        ladder = Expr::new(
            ExprKind::Ternary {
                condition: Box::new(condition),
                then_expr: Box::new(call),
                else_expr: Box::new(ladder),
            },
            span,
        );
    }
    let value = lower_expr(ctx, &ladder);
    let value_ty = ctx.builder.value_php_type(value.value);
    if matches!(value_ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_)) {
        return Some(value);
    }
    Some(ctx.box_value_as_mixed(value, value_ty, Some(span)))
}

/// Resolves a statically knowable `Closure::bind()` visibility scope for closure lowering.
///
/// The runtime descriptor only needs the rebound receiver, but `self`, `parent`, private members,
/// and static properties inside the closure are lexical constructs that must be resolved while
/// its EIR body is built. Dynamic scope expressions remain gradual and keep the enclosing scope.
pub(super) fn closure_bind_scope_class(
    ctx: &LoweringContext<'_, '_>,
    args: &[Expr],
) -> Option<String> {
    let scope = args.get(2)?;
    match &scope.kind {
        ExprKind::StringLiteral(name) => Some(name.trim_start_matches('\\').to_string()),
        ExprKind::ClassConstant { receiver } => match receiver {
            // A generic receiver is instantiated into an ordinary named one before type checking;
            // a template has no class to reach through.
            StaticReceiver::Generic(_) => unreachable!(
                "StaticReceiver::Generic must be instantiated by generics::classes"
            ),
            StaticReceiver::Dynamic(_) => None,
            StaticReceiver::Named(name) => {
                Some(name.as_str().trim_start_matches('\\').to_string())
            }
            StaticReceiver::Self_ | StaticReceiver::Static => ctx.current_class.clone(),
            StaticReceiver::Parent => ctx
                .current_class
                .as_ref()
                .and_then(|class| ctx.classes.get(class))
                .and_then(|class| class.parent.clone()),
        },
        _ => instance_callable_object_class(ctx, scope),
    }
}

/// How a `Closure::bind` target types the closure's `$this` capture.
pub(super) enum BoundThis {
    /// The target's class is known, so the capture is that precise object type.
    Class(String),
    /// The target names no class this build has, so members dispatch at run time.
    Gradual,
}

/// Returns how `Closure::bind`'s new `$this` types the bound closure's capture, if at all.
///
/// Only a closure LITERAL qualifies — a bind of an already-built closure value cannot retype a
/// body that was compiled elsewhere. A literal `null` target unbinds `$this` rather than typing
/// it. Everything else is the TARGET's type, precise when `instance_callable_object_class`
/// resolves a class and gradual otherwise: a property of an absent extension class, a `clone` of
/// one, a `mixed` return.
///
/// Kept in step with `closure_bind_property_receiver_type` in the checker, which asks the same
/// question of the same two arguments. The two answering differently is the defect this pair
/// exists to prevent: the checker would type `$this->p` against one class and the backend emit it
/// against another — which is what happened while only one side knew, in both directions.
pub(super) fn bound_this_capture(ctx: &LoweringContext<'_, '_>, args: &[Expr]) -> Option<BoundThis> {
    if !matches!(args.first().map(|arg| &arg.kind), Some(ExprKind::Closure { .. })) {
        return None;
    }
    let new_this = args.get(1)?;
    if matches!(new_this.kind, ExprKind::Null) {
        return None;
    }
    Some(match instance_callable_object_class(ctx, new_this) {
        Some(class_name) => BoundThis::Class(class_name),
        None => BoundThis::Gradual,
    })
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

/// Lowers the sole argument of an int-backed enum's `from()`/`tryFrom()` that is a boxed
/// `mixed`, leaving it boxed.
///
/// The factory's parameter is stored as the backing `int`, so the ordinary argument binding cast
/// a boxed value to an integer before `EnumBackingMixedToInt` could see its tag: `Level::from('x')`
/// threw `ValueError: 0 is not a valid backing value` and `Level::from([9])` ran as `from(1)`,
/// where php raises `TypeError: Level::from(): Argument #1 ($value) must be of type int, string
/// given`. Any other argument keeps the ordinary binding.
fn lower_boxed_int_enum_factory_argument(
    ctx: &mut LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
    method: &str,
    sig: Option<&FunctionSig>,
    args: &[Expr],
) -> Option<Vec<crate::ir::ValueId>> {
    let key = php_symbol_key(method);
    if key != "from" && key != "tryfrom" {
        return None;
    }
    let [arg] = args else { return None };
    if matches!(arg.kind, ExprKind::NamedArg { .. } | ExprKind::Spread(_)) {
        return None;
    }
    let StaticReceiver::Named(name) = receiver else { return None };
    let is_int_backed = ctx
        .enums
        .get(name.trim_start_matches('\\'))
        .and_then(|info| info.backing_type.as_ref())
        .is_some_and(|backing| matches!(backing, PhpType::Int));
    let sig = sig?;
    if !is_int_backed || sig.params.len() != 1 {
        return None;
    }
    let value = lower_expr(ctx, arg);
    let boxed = matches!(
        ctx.builder.value_php_type(value.value).codegen_repr(),
        PhpType::Mixed | PhpType::Union(_)
    );
    let value = if boxed {
        value
    } else {
        super::call_arg_coercion::coerce_scalar_arg_to_param_storage(ctx, sig, 0, value, arg)
    };
    Some(vec![value.value])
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
    let family = ctx.return_alias_summaries.class_family(ctx.classes, &class_name);
    for candidate in family.iter() {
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
    if !matches!(receiver, StaticReceiver::Self_ | StaticReceiver::Parent)
        && !named_receiver_is_current_or_ancestor(ctx, receiver)
    {
        return None;
    }
    let class_name = static_receiver_class_name(ctx, receiver)?;
    let key = php_symbol_key(method);
    class_method_signature(ctx, &class_name, &key)
}

/// Returns whether a named static-syntax receiver denotes the current instance class or an ancestor.
fn named_receiver_is_current_or_ancestor(
    ctx: &LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
) -> bool {
    let StaticReceiver::Named(name) = receiver else {
        return false;
    };
    if closure_forwards_this_to_any_class(ctx) {
        return true;
    }
    let target = name.as_str().trim_start_matches('\\');
    let Some(mut current) = ctx.current_class.as_deref() else {
        return false;
    };
    loop {
        if php_symbol_key(current) == php_symbol_key(target) {
            return true;
        }
        let Some(parent) = ctx
            .classes
            .get(current)
            .and_then(|class_info| class_info.parent.as_deref())
        else {
            return false;
        };
        current = parent;
    }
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
        StaticReceiver::Dynamic(_) => None,
        StaticReceiver::Named(name) => Some(name.as_str().trim_start_matches('\\').to_string()),
        StaticReceiver::Self_ | StaticReceiver::Static => ctx.current_class.clone(),
        StaticReceiver::Parent => {
            let current = ctx.current_class.as_deref()?;
            ctx.classes.get(current).and_then(|class_info| class_info.parent.clone())
        }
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

/// Whether `parent::__construct(...)` written in the current class runs the builtin
/// `Exception::__construct` or `Error::__construct`.
///
/// Those calls are lowered inline by the code generator, which reads one extra trailing operand
/// (the "message given" flag) that this lowering supplies for exactly them.
fn parent_constructor_reaches_builtin_throwable(
    ctx: &LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
    method: &str,
) -> bool {
    if !method.eq_ignore_ascii_case("__construct") || !matches!(receiver, StaticReceiver::Parent) {
        return false;
    }
    let Some(parent) = ctx
        .current_class
        .as_ref()
        .and_then(|current| ctx.classes.get(current.trim_start_matches('\\')))
        .and_then(|info| info.parent.clone())
    else {
        return false;
    };
    let parent = parent.trim_start_matches('\\');
    let Some((owner, info)) = crate::types::constructor_owner(ctx.classes, parent) else {
        return false;
    };
    let implementation = info.method_impl_classes.get("__construct").map(String::as_str).unwrap_or(owner);
    matches!(implementation, "Exception" | "Error")
}
