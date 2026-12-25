//! Purpose:
//! Lowers `forward_static_call()` and `forward_static_call_array()`: `call_user_func*()` whose
//! static method callback keeps the caller's late static binding.
//!
//! Called from:
//! - `crate::ir_lower::expr::function_calls::lower_function_call_unviewed()`, before every
//!   `call_user_func*()` lowering.
//! - `positional_call_user_func()`, from the same function, for a `call_user_func*()` call with
//!   named `callback:` or `args:` arguments.
//!
//! Key details:
//! - php-src resolves the callback like `call_user_func()` does, then runs a static method with
//!   the caller's called class when that class is the callback's class or one of its
//!   descendants (`ZEND_FUNCTION(forward_static_call)`). A callback resolved at compile time to
//!   a static method gets a `@forward@Class::method` descriptor whose operand is that called
//!   class; codegen binds `Class`'s own implementation, as `call_user_func()` would.
//! - The callback's class `X` and the lexical class `L` decide the called class: when `L` is
//!   `X` or extends it, every called class of this frame extends `X` too; when `X` extends `L`,
//!   only some do, and a compare chain over `X`'s family picks between the frame's called class
//!   and `X`; unrelated classes never forward.
//! - A `[$object, 'm']` callback naming a static method resolves on the object's runtime class,
//!   which an `instanceof` chain over the declared class's family finds (deepest class first);
//!   that class then plays the callback class's part. Only a method no descendant redeclares
//!   takes this path, so one descriptor serves every class of the family.
//! - The callback array keeps its object alive through the call in php-src, so the object of a
//!   `[$object, 'm']` callback stays rooted until the call returns, or until it unwinds.
//! - Named `callback:` and `args:` arguments, matched by the shared call planner, become
//!   positional first, so the forwarding decision and the `call_user_func*()` lowering see a
//!   positional call. When `args:` is written first
//!   and the callback could observe its evaluation (or change what it computes), the arguments
//!   are evaluated first into a published temporary that the positional call reads.
//! - `forward_static_call()` outside a class scope throws `Error` once its arguments are
//!   evaluated; `forward_static_call_array()` has no such check and calls like
//!   `call_user_func_array()`.
//! - Any other callback (a function, a closure, an instance method, or one known only at run
//!   time) is handed back to the `call_user_func*()` lowering, which calls it unchanged.
//! - php-src binds the callback from its internal frame, which is never strict. In a file that
//!   declared `strict_types=1` the whole call is lowered coercively, and the callback and the
//!   arguments are evaluated in the file's own mode through
//!   `LoweringContext::caller_argument_strict_types`.

use super::*;

/// The outcome of the `forward_static_call*()` interception.
pub(super) enum ForwardStaticCall {
    /// The call is not `forward_static_call*()`.
    NotForwarding,
    /// The call is lowered completely.
    Lowered(LoweredValue),
    /// The callback never forwards the called class: lower it as this `call_user_func*()` with
    /// these (positional where possible) arguments.
    AsCallUserFunc(&'static str, Vec<Expr>),
}

/// Intercepts `forward_static_call()` and `forward_static_call_array()` calls.
pub(super) fn lower_forward_static_call(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    args: &[Expr],
    expr: &Expr,
) -> ForwardStaticCall {
    let (array_form, equivalent) = match php_symbol_key(name.trim_start_matches('\\')).as_str() {
        "forward_static_call" => (false, "call_user_func"),
        "forward_static_call_array" => (true, "call_user_func_array"),
        _ => return ForwardStaticCall::NotForwarding,
    };
    if !crate::source::current_strict_types() {
        return lower_forwarding_call(ctx, array_form, equivalent, args, expr);
    }
    // php-src calls the callback from the internal function's frame, which is never strict, so
    // a strict file's call is lowered coercively; `lower_expr` evaluates the callback and the
    // arguments themselves in the file's own mode.
    let outer = ctx.caller_argument_strict_types.replace(true);
    let profile = crate::source::SourceProfile {
        mode: crate::source::current_parse_mode(),
        strict_types: false,
    };
    let value = crate::source::with_parse_mode(profile, || {
        match lower_forwarding_call(ctx, array_form, equivalent, args, expr) {
            ForwardStaticCall::Lowered(value) => value,
            ForwardStaticCall::AsCallUserFunc(equivalent, positional) => {
                super::function_calls::lower_function_call_unviewed(
                    ctx,
                    &Name::from(equivalent),
                    &positional,
                    expr,
                )
            }
            ForwardStaticCall::NotForwarding => {
                unreachable!("forward_static_call*() always lowers or falls back to call_user_func*()")
            }
        }
    });
    ctx.caller_argument_strict_types = outer;
    ForwardStaticCall::Lowered(value)
}

/// Lowers a `forward_static_call*()` call in the current `strict_types` mode, or hands it back as
/// the `equivalent` `call_user_func*()` call.
fn lower_forwarding_call(
    ctx: &mut LoweringContext<'_, '_>,
    array_form: bool,
    equivalent: &'static str,
    args: &[Expr],
    expr: &Expr,
) -> ForwardStaticCall {
    if !array_form && ctx.current_class.is_none() {
        return ForwardStaticCall::Lowered(lower_without_class_scope(ctx, args, expr));
    }
    let wrapper = if array_form { "forward_static_call_array" } else { "forward_static_call" };
    let positional = positional_wrapper_args(wrapper, array_form, false, args, expr.span);
    if let Some(PositionalWrapperArgs { args, arguments_first: true, .. }) = &positional {
        return ForwardStaticCall::Lowered(lower_arguments_first(ctx, args, expr, true));
    }
    let args = positional.as_ref().map_or(args, |positional| positional.args.as_slice());
    match lower_forwarded_static_method(ctx, array_form, args, expr) {
        Some(value) => ForwardStaticCall::Lowered(value),
        None => ForwardStaticCall::AsCallUserFunc(equivalent, args.to_vec()),
    }
}

/// Makes the named `callback:` and `args:` of a `call_user_func*()` call positional, as
/// `forward_static_call*()` does, so every later lowering sees a positional callback; the
/// arguments go first when they are written ahead of a callback that could observe them.
/// Returns `NotForwarding` for any other call, or when nothing needs rewriting.
pub(super) fn positional_call_user_func(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    args: &[Expr],
    expr: &Expr,
) -> ForwardStaticCall {
    let Some((equivalent, positional)) = call_user_func_positional_args(name, args, expr.span) else {
        return ForwardStaticCall::NotForwarding;
    };
    if positional.arguments_first {
        let value = if equivalent == "call_user_func_array" {
            lower_arguments_first(ctx, &positional.args, expr, false)
        } else {
            lower_named_tail_first(ctx, &positional, expr)
        };
        return ForwardStaticCall::Lowered(value);
    }
    ForwardStaticCall::AsCallUserFunc(equivalent, positional.args)
}

/// Returns the positional spelling of a `call_user_func*()` call with named arguments, when no
/// argument has to be evaluated before the callback; `None` keeps the arguments as written.
///
/// `lower_function_call()` applies it before the int-keyed hash adapters, which read the
/// argument array from its positional slot.
pub(super) fn positional_call_user_func_args_in_order(
    name: &str,
    args: &[Expr],
    call_span: crate::span::Span,
) -> Option<(&'static str, Vec<Expr>)> {
    let (equivalent, positional) = call_user_func_positional_args(name, args, call_span)?;
    (!positional.arguments_first).then_some((equivalent, positional.args))
}

/// Plans the positional spelling of a `call_user_func*()` call with named arguments.
fn call_user_func_positional_args(
    name: &str,
    args: &[Expr],
    call_span: crate::span::Span,
) -> Option<(&'static str, PositionalWrapperArgs)> {
    let equivalent = match php_symbol_key(name.trim_start_matches('\\')).as_str() {
        "call_user_func" => "call_user_func",
        "call_user_func_array" => "call_user_func_array",
        _ => return None,
    };
    let array_form = equivalent == "call_user_func_array";
    // `call_user_func()` forwards any other named argument to its callback, in source order.
    let positional = positional_wrapper_args(equivalent, array_form, !array_form, args, call_span)?;
    Some((equivalent, positional))
}

/// Lowers `call_user_func(a: ..., callback: ...)` whose callback could observe the named
/// arguments written before it: those are evaluated first, as written, into published
/// temporaries the positional call reads, and released once the call returns.
fn lower_named_tail_first(
    ctx: &mut LoweringContext<'_, '_>,
    positional: &PositionalWrapperArgs,
    expr: &Expr,
) -> LoweredValue {
    let span = expr.span;
    let mut call_args = vec![positional.args[0].clone()];
    let mut slots = Vec::new();
    for (index, arg) in positional.args[1..].iter().enumerate() {
        let ExprKind::NamedArg { name, value } = &arg.kind else {
            call_args.push(arg.clone());
            continue;
        };
        if index >= positional.leading_args {
            call_args.push(arg.clone());
            continue;
        }
        let lowered = lower_expr(ctx, value);
        let php_type = ctx.builder.value_php_type(lowered.value);
        let temp = ctx.declare_synthetic_php_local(php_type.clone());
        // Only a refcounted temporary needs an owner record while the callback is evaluated and
        // a release after the call, the cases `root_owned_call_operand` roots too: a scalar or a
        // buffer is stored as is.
        let rooted = Ownership::php_type_needs_lifetime_tracking(&php_type)
            && !matches!(php_type.codegen_repr(), PhpType::Buffer(_));
        store_value_into_temp(ctx, &temp, php_type, lowered, span);
        if rooted {
            let slot = ctx.local_slots[&temp];
            register_owned_call_operand(ctx, slot, span);
            slots.push(slot);
        }
        let value = Expr::new(ExprKind::Variable(temp), value.span);
        call_args.push(Expr::new(ExprKind::NamedArg { name: name.clone(), value: Box::new(value) }, arg.span));
    }
    let mut result = super::function_calls::lower_function_call(
        ctx,
        &Name::from("call_user_func"),
        &call_args,
        expr,
    );
    for slot in slots.into_iter().rev() {
        result = retire_owner_after_call(ctx, slot, result, span);
    }
    result
}

/// The wrapper's arguments with its named `callback:` and `args:` made positional.
struct PositionalWrapperArgs {
    /// The callback first, then the arguments.
    args: Vec<Expr>,
    /// Arguments are written before a callback whose evaluation they could change or observe,
    /// so they must be evaluated before the callback.
    arguments_first: bool,
    /// How many of the arguments after the callback were written before it.
    leading_args: usize,
}

/// Rewrites the wrapper's named `callback:` and `args:` arguments as positional ones; `None`
/// keeps the arguments as written (no named argument, a spread, or arguments the shared call
/// planner refuses, which the checker reports).
///
/// The slots come from `plan_call_args()` against the builtin's signature. The checker refuses
/// any other named argument to `forward_static_call()`, as php-src does, so it can only name a
/// `callback:` written first. `call_user_func()` (`named_tail`) forwards every other named
/// argument to its callback: the callback moves first and the rest keep their source order.
fn positional_wrapper_args(
    name: &str,
    array_form: bool,
    named_tail: bool,
    args: &[Expr],
    call_span: crate::span::Span,
) -> Option<PositionalWrapperArgs> {
    use crate::types::call_args::PlannedRegularArg;
    if !crate::types::call_args::has_named_args(args)
        || args.iter().any(|arg| matches!(arg.kind, ExprKind::Spread(_)))
    {
        return None;
    }
    let sig = crate::types::builtin_call_sig(name)?;
    let plan = crate::types::call_args::plan_call_args(&sig, args, call_span, false, named_tail).ok()?;
    let Some(PlannedRegularArg::Source { source_index: callback_index, expr: callback }) =
        plan.regular_args.first()
    else {
        return None;
    };
    let callback_index = *callback_index;
    if !array_form {
        if callback_index != 0 && !named_tail {
            return None;
        }
        let mut positional = vec![callback.clone()];
        positional.extend(
            args.iter().enumerate().filter(|(index, _)| *index != callback_index).map(|(_, arg)| arg.clone()),
        );
        let leading = &args[..callback_index];
        let arguments_first = !leading.is_empty()
            && !(callback_reads_nothing(callback)
                || (has_no_side_effects(callback) && leading.iter().all(named_value_has_no_side_effects)));
        return Some(PositionalWrapperArgs { args: positional, arguments_first, leading_args: callback_index });
    }
    if !plan.variadic_args.is_empty() || plan.regular_args.len() != 2 {
        return None;
    }
    let PlannedRegularArg::Source { expr: arguments, .. } = &plan.regular_args[1] else {
        return None;
    };
    let arguments_first = callback_index != 0 && !reordering_is_unobservable(callback, arguments);
    Some(PositionalWrapperArgs {
        args: vec![callback.clone(), arguments.clone()],
        arguments_first,
        leading_args: usize::from(callback_index != 0),
    })
}

/// Returns whether a (possibly named) argument only reads when evaluated.
fn named_value_has_no_side_effects(arg: &Expr) -> bool {
    match &arg.kind {
        ExprKind::NamedArg { value, .. } => has_no_side_effects(value),
        _ => has_no_side_effects(arg),
    }
}

/// Returns whether evaluating a callback before the arguments written ahead of it is
/// unobservable: the callback reads no variable, or neither expression has side effects.
fn reordering_is_unobservable(callback: &Expr, arguments: &Expr) -> bool {
    callback_reads_nothing(callback) || (has_no_side_effects(callback) && has_no_side_effects(arguments))
}

/// Returns whether a callback expression is a constant: a string, a class name, or an array of
/// those.
fn callback_reads_nothing(callback: &Expr) -> bool {
    match &callback.kind {
        ExprKind::StringLiteral(_) | ExprKind::ClassConstant { .. } => true,
        ExprKind::ArrayLiteral(items) => items.iter().all(callback_reads_nothing),
        _ => false,
    }
}

/// Returns whether evaluating an expression only reads: literals, variables, class names,
/// first-class callables, and arrays of those.
fn has_no_side_effects(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::StringLiteral(_)
        | ExprKind::IntLiteral(_)
        | ExprKind::FloatLiteral(_)
        | ExprKind::BoolLiteral(_)
        | ExprKind::Null
        | ExprKind::Variable(_)
        | ExprKind::ClassConstant { .. }
        | ExprKind::FirstClassCallable(_) => true,
        ExprKind::ArrayLiteral(items) => items.iter().all(has_no_side_effects),
        ExprKind::ArrayLiteralAssoc(pairs) => {
            pairs.iter().all(|(key, value)| has_no_side_effects(key) && has_no_side_effects(value))
        }
        _ => false,
    }
}

/// Lowers `forward_static_call_array(args: ..., callback: ...)` (or the `call_user_func_array()`
/// spelling, when `forwarding` is false) whose callback could observe the arguments: they are
/// evaluated first, as written, into a published temporary that the positional call reads, and
/// that is released once the call returns.
fn lower_arguments_first(
    ctx: &mut LoweringContext<'_, '_>,
    args: &[Expr],
    expr: &Expr,
    forwarding: bool,
) -> LoweredValue {
    let span = expr.span;
    let [callback, arguments] = args else {
        unreachable!("forward_static_call_array() has a callback and an argument array");
    };
    let value = lower_descriptor_invoker_arg_array(ctx, arguments, None, &[]);
    let php_type = ctx.builder.value_php_type(value.value);
    let temp = ctx.declare_synthetic_php_local(php_type.clone());
    store_value_into_temp(ctx, &temp, php_type, value, span);
    let slot = ctx.local_slots[&temp];
    register_owned_call_operand(ctx, slot, span);
    let call_args = [callback.clone(), Expr::new(ExprKind::Variable(temp), arguments.span)];
    let forwarded = if forwarding { lower_forwarded_static_method(ctx, true, &call_args, expr) } else { None };
    let result = match forwarded {
        Some(result) => result,
        // `call_user_func_array()` reads the evaluated array through the int-keyed hash
        // adapters, as its positional spelling does.
        None if !forwarding => super::function_calls::lower_function_call(
            ctx,
            &Name::from("call_user_func_array"),
            &call_args,
            expr,
        ),
        None => super::function_calls::lower_function_call_unviewed(
            ctx,
            &Name::from("call_user_func_array"),
            &call_args,
            expr,
        ),
    };
    retire_owner_after_call(ctx, slot, result, span)
}

/// Releases an operand rooted around a whole call once that call returned, keeping its result:
/// the result is staged in its own record while the release runs a destructor that may throw.
fn retire_owner_after_call(
    ctx: &mut LoweringContext<'_, '_>,
    slot: crate::ir::LocalSlotId,
    result: LoweredValue,
    span: Span,
) -> LoweredValue {
    unregister_owned_call_operand(ctx, slot, span);
    let staging = if ctx.value_needs_release_after_use(result) {
        let result_type = ctx.builder.value_php_type(result.value);
        prepublish_call_result(ctx, &result_type, span)
    } else {
        None
    };
    stage_call_result(ctx, staging.as_ref(), result, span);
    ctx.emit_void(
        Op::ReleaseLocalSlot,
        Vec::new(),
        Some(Immediate::LocalSlot(slot)),
        Op::ReleaseLocalSlot.default_effects(),
        Some(span),
    );
    take_prepublished_call_result(ctx, staging, result, span)
}

/// Evaluates the arguments of a `forward_static_call()` made outside a class scope, then throws
/// the `Error` php-src raises before calling anything.
///
/// php-src frees the arguments only once the call has thrown, first to last, so each one stays
/// owned through the later ones and the throw. Each owner record is stacked below the earlier
/// ones, so the exception cleanup releases them in argument order, also when a later argument
/// throws: a destructor runs after the last argument and before the `catch`, and one that
/// throws chains the `Error` as its previous exception, as php-src's destructor call during
/// unwinding does.
fn lower_without_class_scope(
    ctx: &mut LoweringContext<'_, '_>,
    args: &[Expr],
    expr: &Expr,
) -> LoweredValue {
    let mut owners = Vec::new();
    for arg in args {
        let value_expr = match &arg.kind {
            ExprKind::NamedArg { value, .. } => value.as_ref(),
            ExprKind::Spread(inner) => inner.as_ref(),
            _ => arg,
        };
        let value = lower_expr(ctx, value_expr);
        let (value, owner) = root_owned_call_operand(ctx, value, arg.span);
        match owner {
            Some(slot) => stack_owner_in_release_order(ctx, &mut owners, slot, arg.span),
            None => release_discarded_branch_value(ctx, value, arg.span),
        }
    }
    crate::ir_lower::stmt::lower_throw_access_exception_expr_as(
        ctx,
        "Error",
        "Cannot call forward_static_call() when no class scope is active",
        expr.span,
        fallback_expr_type(expr),
    )
}

/// Lowers the call through a forwarding descriptor when its callback is a static method that
/// this frame's called class may extend; `None` leaves it to `call_user_func*()`.
fn lower_forwarded_static_method(
    ctx: &mut LoweringContext<'_, '_>,
    array_form: bool,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    let (callback_expr, rest) = args.split_first()?;
    if args.iter().any(|arg| matches!(arg.kind, ExprKind::NamedArg { .. } | ExprKind::Spread(_)) && array_form)
        || matches!(callback_expr.kind, ExprKind::NamedArg { .. } | ExprKind::Spread(_))
        || (array_form && rest.len() != 1)
    {
        return None;
    }
    let scope = ctx.current_class.clone()?;
    if !ctx.local_slots.contains_key(crate::names::CALLED_CLASS_ID_LOCAL) && !ctx.local_slots.contains_key("this") {
        return None;
    }
    if let Some(callback) = object_static_method_callback(ctx, callback_expr) {
        let object = lower_expr(ctx, callback.object);
        // php-src's callback array keeps the object alive through the arguments and the call.
        let (object, object_owner) = root_method_receiver(ctx, object, expr.span);
        // php-src validates the callback once the arguments are evaluated, then frees the
        // callback and the arguments first to last when the call returns or throws, an argument
        // included. The arguments are evaluated into owned temporaries the call reads, and each
        // owner record is stacked below the earlier ones, so that the cleanup and the
        // retirement below release them in that order.
        let mut owners = object_owner.into_iter().collect::<Vec<_>>();
        let array_signature = array_form.then_some(&callback.signature);
        let rest = evaluate_arguments_into_temps(ctx, rest, array_signature, &mut owners);
        let function = if array_form { "forward_static_call_array" } else { "forward_static_call" };
        let invalid_callback = callback.nullable.then_some(function);
        let called_class =
            forwarded_called_class_of_object(ctx, &scope, &callback, object, invalid_callback, expr.span);
        let mut result = call_through_forwarding_descriptor(
            ctx,
            array_form,
            &callback.class_name,
            &callback.method,
            called_class,
            &rest,
            &callback.signature,
            expr,
        );
        for slot in owners {
            result = retire_owner_after_call(ctx, slot, result, expr.span);
        }
        return Some(result);
    }
    // Every form `static_call_user_func_callback` resolves (a string or array literal, a
    // first-class callable, or a local holding one) evaluates without side effects, so the
    // descriptor built below replaces the callback's own evaluation.
    let binding = static_call_user_func_callback(ctx, callback_expr)?;
    let (receiver, method) = match &binding {
        StaticCallableBinding::StaticMethod { receiver, method }
        | StaticCallableBinding::StaticMethodDescriptor { receiver, method } => (receiver.clone(), method.clone()),
        _ => return None,
    };
    // `static::m` already runs with the frame's called class.
    if matches!(receiver, StaticReceiver::Static) {
        return None;
    }
    let class_name = static_receiver_class_name(ctx, &receiver)?;
    let signature = signature_for_static_callable_binding(ctx, binding)?;
    let called_class = if is_same_or_descendant_class(ctx, &scope, &class_name) {
        load_called_class_id(ctx, expr.span)
    } else if is_same_or_descendant_class(ctx, &class_name, &scope) {
        forwarded_called_class_of_descendant(ctx, &class_name, expr.span)?
    } else {
        return None;
    };
    Some(call_through_forwarding_descriptor(
        ctx,
        array_form,
        &class_name,
        &method,
        called_class,
        rest,
        &signature,
        expr,
    ))
}

/// Calls `class_name::method` through a `@forward@` descriptor whose operand is `called_class`.
#[allow(clippy::too_many_arguments)]
fn call_through_forwarding_descriptor(
    ctx: &mut LoweringContext<'_, '_>,
    array_form: bool,
    class_name: &str,
    method: &str,
    called_class: LoweredValue,
    rest: &[Expr],
    signature: &FunctionSig,
    expr: &Expr,
) -> LoweredValue {
    let data = ctx.intern_string(&format!("@forward@{}::{}", class_name, method));
    let callback = ctx.emit_value(
        Op::CallableValueNew,
        vec![called_class.value],
        Some(Immediate::ProfiledData {
            data,
            strict_php: crate::strict_php::is_enabled(),
        }),
        PhpType::Callable,
        Op::CallableValueNew.default_effects(),
        Some(expr.span),
    );
    if array_form {
        lower_call_user_func_array_from_lowered_callback(ctx, callback, &rest[0], Some(signature), expr)
    } else {
        lower_call_user_func_from_lowered_callback(ctx, callback, rest, Some(signature), expr)
    }
}

/// A `[$object, 'm']` callback naming a static method no class of the object's family redeclares.
struct ObjectStaticMethodCallback<'e> {
    /// The object expression, evaluated once to find its runtime class.
    object: &'e Expr,
    /// Whether the object expression may produce `null`, which is not a valid callback.
    nullable: bool,
    /// The object's declared class, whose implementation of `method` the whole family shares.
    class_name: String,
    method: String,
    signature: FunctionSig,
    /// The declared class and its descendants, deepest first, with their class ids.
    family: Vec<(String, u64)>,
}

/// Recognizes `[$object, 'm']` where `m` is a static method of the object's declared class that
/// no descendant redeclares; any other shape is `None`.
fn object_static_method_callback<'e>(
    ctx: &LoweringContext<'_, '_>,
    callback: &'e Expr,
) -> Option<ObjectStaticMethodCallback<'e>> {
    let ExprKind::ArrayLiteral(items) = &callback.kind else {
        return None;
    };
    let [object, method_expr] = items.as_slice() else {
        return None;
    };
    let ExprKind::StringLiteral(method) = &method_expr.kind else {
        return None;
    };
    if method.contains("::") {
        return None;
    }
    let (class_name, nullable) = instance_callable_object_class_and_nullability(ctx, object)?;
    let receiver = StaticReceiver::Named(Name::from(class_name.as_str()));
    static_method_implementation_signature(ctx, &receiver, method)?;
    let key = php_symbol_key(method);
    let implementation = |name: &str| {
        ctx.classes.get(name).map(|info| {
            info.static_method_impl_classes
                .get(&key)
                .cloned()
                .unwrap_or_else(|| name.to_string())
        })
    };
    let own_implementation = implementation(&class_name)?;
    let mut family = Vec::new();
    for (name, info) in ctx.classes.iter() {
        if !is_same_or_descendant_class(ctx, name, &class_name) {
            continue;
        }
        if implementation(name).as_deref() != Some(own_implementation.as_str()) {
            return None;
        }
        family.push((class_depth(ctx, name), name.clone(), info.class_id));
    }
    family.sort_by(|left, right| right.0.cmp(&left.0).then_with(|| left.2.cmp(&right.2)));
    let signature = signature_for_static_callable_binding(
        ctx,
        StaticCallableBinding::StaticMethod {
            receiver,
            method: method.clone(),
        },
    )?;
    Some(ObjectStaticMethodCallback {
        object,
        nullable,
        class_name,
        method: method.clone(),
        signature,
        family: family.into_iter().map(|(_, name, class_id)| (name, class_id)).collect(),
    })
}

/// Returns how many ancestors a class has.
fn class_depth(ctx: &LoweringContext<'_, '_>, class_name: &str) -> usize {
    let mut depth = 0;
    let mut cursor = ctx.classes.get(class_name).and_then(|info| info.parent.as_deref());
    while let Some(parent) = cursor {
        depth += 1;
        cursor = ctx.classes.get(parent).and_then(|info| info.parent.as_deref());
    }
    depth
}

/// Adds `slot`, whose owner record was just pushed, to `owners`, a group of records stacked so
/// that the cleanup, which releases the innermost record first, releases them in the order of
/// `owners`, as php-src frees a call's arguments first to last. The group is pushed again with
/// `slot` at its bottom, so an operand that throws later still releases the earlier ones in
/// order, and retiring them in that order pops the innermost record each time.
fn stack_owner_in_release_order(
    ctx: &mut LoweringContext<'_, '_>,
    owners: &mut Vec<crate::ir::LocalSlotId>,
    slot: crate::ir::LocalSlotId,
    span: Span,
) {
    if !owners.is_empty() {
        unregister_owned_call_operand(ctx, slot, span);
        for owner in owners.iter() {
            unregister_owned_call_operand(ctx, *owner, span);
        }
        register_owned_call_operand(ctx, slot, span);
        for owner in owners.iter().rev() {
            register_owned_call_operand(ctx, *owner, span);
        }
    }
    owners.push(slot);
}

/// Evaluates the arguments into owned temporaries, in order, stacking each owner record in
/// `owners` for release in that order, and returns the arguments that read them. With
/// `array_signature`, the one argument is the array of `forward_static_call_array()`.
fn evaluate_arguments_into_temps(
    ctx: &mut LoweringContext<'_, '_>,
    args: &[Expr],
    array_signature: Option<&FunctionSig>,
    owners: &mut Vec<crate::ir::LocalSlotId>,
) -> Vec<Expr> {
    let mut call_args = Vec::with_capacity(args.len());
    for arg in args {
        let value_expr = match &arg.kind {
            ExprKind::NamedArg { value, .. } => value.as_ref(),
            ExprKind::Spread(inner) => inner.as_ref(),
            _ => arg,
        };
        let value = match array_signature {
            Some(signature) => lower_descriptor_invoker_arg_array(ctx, value_expr, Some(signature), owners),
            None => lower_expr(ctx, value_expr),
        };
        let php_type = ctx.builder.value_php_type(value.value);
        let temp = ctx.declare_synthetic_php_local(php_type.clone());
        store_value_into_temp(ctx, &temp, php_type, value, arg.span);
        let slot = ctx.local_slots[&temp];
        register_owned_call_operand(ctx, slot, arg.span);
        stack_owner_in_release_order(ctx, owners, slot, arg.span);
        let read = Expr::new(ExprKind::Variable(temp), value_expr.span);
        call_args.push(match &arg.kind {
            ExprKind::NamedArg { name, .. } => Expr::new(
                ExprKind::NamedArg { name: name.clone(), value: Box::new(read) },
                arg.span,
            ),
            ExprKind::Spread(_) => Expr::new(ExprKind::Spread(Box::new(read)), arg.span),
            _ => read,
        });
    }
    call_args
}

/// Picks the called class php-src gives the static method of an evaluated callback object: the
/// frame's called class when that class is the object's class or one of its descendants, the
/// object's class otherwise.
///
/// A value no family member matches is `null`. With `invalid_callback` naming the builtin, that
/// throws php-src's `TypeError` for an invalid callback array; without it the declared class
/// stands in, as only the family can reach the call.
fn forwarded_called_class_of_object(
    ctx: &mut LoweringContext<'_, '_>,
    scope: &str,
    callback: &ObjectStaticMethodCallback<'_>,
    object: LoweredValue,
    invalid_callback: Option<&str>,
    span: Span,
) -> LoweredValue {
    let merge = ctx
        .builder
        .create_named_block("forward_static.object_class", vec![(IrType::I64, PhpType::Int)]);
    for (member, class_id) in &callback.family {
        let data = ctx.intern_class_name(member);
        let is_instance = ctx.emit_value(
            Op::InstanceOf,
            vec![object.value],
            Some(Immediate::Data(data)),
            PhpType::Bool,
            Op::InstanceOf.default_effects(),
            Some(span),
        );
        let hit = ctx.builder.create_named_block("forward_static.object_hit", Vec::new());
        let next = ctx.builder.create_named_block("forward_static.object_next", Vec::new());
        ctx.builder.terminate(Terminator::CondBr {
            cond: is_instance.value,
            then_target: hit,
            then_args: Vec::new(),
            else_target: next,
            else_args: Vec::new(),
        });
        ctx.builder.position_at_end(hit);
        let called_class = called_class_for_callback_class(ctx, scope, member, *class_id, span);
        ctx.builder.terminate(Terminator::Br {
            target: merge,
            args: vec![called_class.value],
        });
        ctx.builder.position_at_end(next);
    }
    if let Some(function) = invalid_callback {
        crate::ir_lower::stmt::lower_throw_access_exception_expr_as(
            ctx,
            "TypeError",
            &format!(
                "{function}(): Argument #1 ($callback) must be a valid callback, first array member is not a valid class name or object"
            ),
            span,
            PhpType::Int,
        );
    }
    // Past a throw, or when only the family can reach here, the declared class stands in.
    let own_id = callback.family.iter().find(|(name, _)| *name == callback.class_name).map_or(0, |(_, id)| *id);
    let fallback = called_class_for_callback_class(ctx, scope, &callback.class_name, own_id, span);
    ctx.builder.terminate(Terminator::Br {
        target: merge,
        args: vec![fallback.value],
    });
    ctx.builder.position_at_end(merge);
    LoweredValue { value: ctx.builder.block_param(merge, 0), ir_type: IrType::I64 }
}

/// Picks the called class for a static method callback of class `class_name` (id `class_id`):
/// the frame's called class when it is that class or a descendant, `class_name` otherwise.
fn called_class_for_callback_class(
    ctx: &mut LoweringContext<'_, '_>,
    scope: &str,
    class_name: &str,
    class_id: u64,
    span: Span,
) -> LoweredValue {
    if is_same_or_descendant_class(ctx, scope, class_name) {
        return load_called_class_id(ctx, span);
    }
    if is_same_or_descendant_class(ctx, class_name, scope) {
        if let Some(called_class) = forwarded_called_class_of_descendant(ctx, class_name, span) {
            return called_class;
        }
    }
    const_class_id(ctx, class_id, span)
}

/// Loads the frame's called class id.
fn load_called_class_id(ctx: &mut LoweringContext<'_, '_>, span: Span) -> LoweredValue {
    ctx.emit_value(
        Op::LoadCalledClassId,
        Vec::new(),
        None,
        PhpType::Int,
        Op::LoadCalledClassId.default_effects(),
        Some(span),
    )
}

/// Picks the called class for a callback class that extends the lexical class: the frame's
/// called class when it is `class_name` or one of its descendants, `class_name` otherwise.
fn forwarded_called_class_of_descendant(
    ctx: &mut LoweringContext<'_, '_>,
    class_name: &str,
    span: Span,
) -> Option<LoweredValue> {
    let own_id = ctx.classes.get(class_name)?.class_id;
    let mut family = ctx
        .classes
        .iter()
        .filter(|(name, _)| is_same_or_descendant_class(ctx, name, class_name))
        .map(|(_, info)| info.class_id)
        .collect::<Vec<_>>();
    family.sort_unstable();
    let called_class = load_called_class_id(ctx, span);
    let merge = ctx
        .builder
        .create_named_block("forward_static.class", vec![(IrType::I64, PhpType::Int)]);
    for class_id in family {
        let class_id_value = const_class_id(ctx, class_id, span);
        let is_member = ctx.emit_value(
            Op::ICmp,
            vec![called_class.value, class_id_value.value],
            Some(Immediate::CmpPredicate(CmpPredicate::Eq)),
            PhpType::Bool,
            Op::ICmp.default_effects(),
            Some(span),
        );
        let next = ctx.builder.create_named_block("forward_static.next", Vec::new());
        ctx.builder.terminate(Terminator::CondBr {
            cond: is_member.value,
            then_target: merge,
            then_args: vec![called_class.value],
            else_target: next,
            else_args: Vec::new(),
        });
        ctx.builder.position_at_end(next);
    }
    let own_id_value = const_class_id(ctx, own_id, span);
    ctx.builder.terminate(Terminator::Br {
        target: merge,
        args: vec![own_id_value.value],
    });
    ctx.builder.position_at_end(merge);
    Some(LoweredValue { value: ctx.builder.block_param(merge, 0), ir_type: IrType::I64 })
}

/// Emits a class id constant.
fn const_class_id(ctx: &mut LoweringContext<'_, '_>, class_id: u64, span: Span) -> LoweredValue {
    ctx.emit_value(
        Op::ConstI64,
        Vec::new(),
        Some(Immediate::I64(class_id as i64)),
        PhpType::Int,
        Op::ConstI64.default_effects(),
        Some(span),
    )
}
