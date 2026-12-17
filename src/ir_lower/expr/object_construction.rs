//! Purpose:
//! Object construction, clone, and ReflectionParameter constructor operands.
//!
//! Called from:
//! - `crate::ir_lower::expr`.
//!
//! Key details:
//! - Preserves source-order evaluation, EIR typing, effects, and ownership contracts.

use super::*;

/// Lowers fixed-class object construction.
pub(super) fn lower_new_object(
    ctx: &mut LoweringContext<'_, '_>,
    class_name: &Name,
    args: &[Expr],
    expr: &Expr,
) -> LoweredValue {
    let object_type = PhpType::Object(class_name.as_str().to_string());
    let constructor_throw_site = ctx.throw_access_site(expr.span).cloned();
    if let Some(info) = constructor_throw_site {
        if let crate::types::ThrowAccessKind::UnknownNamedParameter { message } = &info.kind {
            // The synthetic `new Error(...)` the throw builds sits at this very span, so it would
            // find this entry again: only the construction the checker recorded is rewritten, and
            // that one is never the plain `Error` (or the `ArgumentCountError` a variadic builtin
            // raises) the throw itself constructs.
            if matches!(class_name.as_str().trim_start_matches('\\'), "Error" | "ArgumentCountError")
                && args.len() == 1
                && matches!(args[0].kind, ExprKind::StringLiteral(_))
            {
                return lower_new_object_resolved(ctx, class_name, args, expr);
            }
            let message = message.clone();
            return lower_php_throw(ctx, "Error", &message, expr.span, object_type);
        }
        if let crate::types::ThrowAccessKind::PrivateConstructor {
            visibility,
            class_name: declaring_class,
        } = &info.kind
        {
            // The throw-site map is keyed by span. `lower_throw_access_error_expr_as`
            // builds a synthetic `new Error(...)` at that same span, which would find
            // this entry and recurse forever. Only the class whose constructor owner is
            // the recorded declaring class is the real construction; `Error` is not.
            let owner = crate::types::constructor_owner(
                ctx.classes,
                class_name.as_str().trim_start_matches('\\'),
            )
            .map(|(owner, _)| owner);
            if owner == Some(declaring_class.as_str()) {
                let scope = ctx
                    .current_class
                    .as_deref()
                    .map(|class| format!("from scope {class}"))
                    .unwrap_or_else(|| "from global scope".to_string());
                let message = format!(
                    "Call to {} {}::__construct() {scope}",
                    visibility, declaring_class
                );
                return crate::ir_lower::stmt::lower_throw_access_error_expr_as(
                    ctx,
                    &message,
                    expr.span,
                    object_type,
                );
            }
        }
    }
    if let Some(error) = crate::ir_lower::property_default_errors::for_class_as(
        ctx,
        class_name.as_str(),
        expr.span,
        object_type,
    ) {
        return error;
    }
    let class_key = php_symbol_key(class_name.as_str().trim_start_matches('\\'));
    if class_key == "reflectionclass" {
        if let Some(operands) = lower_reflection_class_constructor_operands(ctx, args) {
            let php_type = PhpType::Object(class_name.as_str().to_string());
            return emit_fixed_object_new(ctx, class_name.as_str(), operands, php_type, expr.span);
        }
    }
    if php_symbol_key(class_name.as_str().trim_start_matches('\\')) == "reflectionparameter" {
        if let Some(operands) = lower_reflection_parameter_constructor_operands(ctx, args) {
            let php_type = PhpType::Object(class_name.as_str().to_string());
            return emit_fixed_object_new(ctx, class_name.as_str(), operands, php_type, expr.span);
        }
    }
    if php_symbol_key(class_name.as_str().trim_start_matches('\\')) == "reflectionmethod" {
        if let Some(operands) = lower_reflection_method_constructor_operands(ctx, args) {
            let php_type = PhpType::Object(class_name.as_str().to_string());
            return emit_fixed_object_new(ctx, class_name.as_str(), operands, php_type, expr.span);
        }
    }
    if class_key == "iteratoriterator"
        && (ctx.has_eval_barrier() || ctx.can_resolve_runtime_dynamic_functions())
    {
        // An aggregate may hand back another aggregate (`Form::getIterator()` returns its
        // `OrderedHashMap`), and php keeps asking until it holds an Iterator. Each round parks
        // its answer in a hidden local so the next one can test it without evaluating twice.
        let mut current = args.to_vec();
        let mut staged = false;
        for _ in 0..3 {
            let Some(next) = unwrap_eval_aggregate_iterator_source(ctx, &current) else {
                break;
            };
            let value = lower_expr(ctx, &next[0]);
            let temp_type = ctx.builder.value_php_type(value.value).clone();
            let temp = ctx.declare_synthetic_php_local(temp_type.clone());
            ctx.store_local(&temp, value, temp_type, Some(expr.span));
            current[0] = Expr::new(ExprKind::Variable(temp), args[0].span);
            staged = true;
        }
        if staged {
            return lower_new_object_resolved(ctx, class_name, &current, expr);
        }
    }
    lower_new_object_resolved(ctx, class_name, args, expr)
}

/// Throws the `ArgumentCountError` php raises when a call hands the builtin `Exception`/`Error`
/// constructor a fourth positional argument, or returns `None` for any other call.
///
/// The compact constructions the code generator emits for these classes never see surplus
/// arguments (they sit in the hidden collector), so the refusal php raises is made here, where the
/// written arguments are known. Every argument is still evaluated, in order, before the throw, and
/// the message is php's `expects at most 3 arguments, N given`. The result is an unreachable
/// placeholder of `php_type`.
pub(super) fn lower_surplus_throwable_constructor_call(
    ctx: &mut LoweringContext<'_, '_>,
    class_name: &str,
    args: &[Expr],
    span: Span,
    php_type: PhpType,
) -> Option<LoweredValue> {
    if args.len() <= 3 || args.iter().any(|arg| is_spread_arg(arg) || matches!(arg.kind, ExprKind::NamedArg { .. })) {
        return None;
    }
    let (owner, info) = crate::types::constructor_owner(ctx.classes, class_name.trim_start_matches('\\'))?;
    let implementation = info.method_impl_classes.get("__construct").map(String::as_str).unwrap_or(owner).to_string();
    if !matches!(implementation.as_str(), "Exception" | "Error") {
        return None;
    }
    for arg in args {
        let value = lower_expr(ctx, arg);
        if ctx.value_is_owning_temporary(value) {
            crate::ir_lower::ownership::release_if_owned(ctx, value, Some(span));
        }
    }
    let message = format!("{implementation}::__construct() expects at most 3 arguments, {} given", args.len());
    Some(lower_php_throw(ctx, "ArgumentCountError", &message, span, php_type))
}

/// Lowers `throw new <class_name>(<message>)` in expression position, as php's own `throw`
/// expression: unlike the access-violation helpers it unwinds to an enclosing `try`, which is what a
/// refused constructor call needs. The result is an unreachable placeholder of `php_type`.
fn lower_php_throw(
    ctx: &mut LoweringContext<'_, '_>,
    class_name: &str,
    message: &str,
    span: Span,
    php_type: PhpType,
) -> LoweredValue {
    let error = Expr::new(
        ExprKind::NewObject {
            class_name: crate::synthetic_class::fq_name(class_name),
            args: vec![Expr::new(ExprKind::StringLiteral(message.to_string()), span)],
        },
        span,
    );
    let thrown = Expr::new(ExprKind::Throw(Box::new(error)), span);
    let _ = lower_expr(ctx, &thrown);
    let ir_type = crate::ir_lower::context::value_ir_type(&php_type);
    let ownership = if matches!(Ownership::for_php_type(&php_type), Ownership::NonHeap) {
        Ownership::NonHeap
    } else {
        Ownership::Borrowed
    };
    LoweredValue {
        value: ctx
            .builder
            .emit_with_effects(
                Op::ConstNull,
                Vec::new(),
                None,
                ir_type,
                php_type,
                ownership,
                Op::ConstNull.default_effects(),
                Some(span),
            )
            .expect("const_null produces a value"),
        ir_type,
    }
}

/// Lowers fixed-class object construction once the argument rewrites above have been applied.
fn lower_new_object_resolved(
    ctx: &mut LoweringContext<'_, '_>,
    class_name: &Name,
    args: &[Expr],
    expr: &Expr,
) -> LoweredValue {
    if ctx.has_eval_barrier()
        && !ctx.classes.contains_key(class_name.as_str())
        && plain_positional_call_args(args)
    {
        ctx.declare_eval_context_local();
        let operands = lower_args_with_signature(ctx, None, args);
        let data = ctx.intern_class_name(class_name.as_str());
        return ctx.emit_value(
            Op::EvalObjectNew,
            operands,
            Some(Immediate::Data(data)),
            PhpType::Mixed,
            Op::EvalObjectNew.default_effects(),
            Some(expr.span),
        );
    }
    if let Some(refusal) = lower_surplus_throwable_constructor_call(
        ctx,
        class_name.as_str(),
        args,
        expr.span,
        PhpType::Object(class_name.as_str().to_string()),
    ) {
        return refusal;
    }
    let sig = constructor_signature(ctx, class_name).cloned();
    // The compact Throwable construction reads only the message, code and previous operands, and a
    // call with at most three plain positional arguments (more were refused above) has nothing
    // for the hidden argument collector to carry: building that array for every `new Exception(...)`
    // costs an allocation, its owner publication and release for an operand nobody reads.
    let sig = sig.map(|signature| {
        let plain = args.len() <= 3
            && args.iter().all(|arg| !is_spread_arg(arg) && !matches!(arg.kind, ExprKind::NamedArg { .. }));
        if plain
            && crate::func_args::sig_collects_surplus_args(&signature)
            && crate::codegen_support::throwable_layout::is_compactly_constructed(
                class_name.as_str().trim_start_matches('\\'),
                ctx.classes,
            )
        {
            crate::func_args::php_visible_signature(&signature)
        } else {
            signature
        }
    });
    // A class the program names but never compiled a constructor for -- one the runtime
    // autoloader supplies -- has no signature to place NAMED arguments with, and lowering them
    // positionally handed `new LogRecord(datetime: ..., channel: ..., message: ..., level: ...)`
    // its message as the level. The runtime construction path binds the names.
    if sig.is_none()
        && ctx.program_loads_code_at_run_time()
        && (crate::types::call_args::has_named_args(args) || args.iter().any(is_spread_arg))
    {
        let name_expr = Expr::new(
            ExprKind::StringLiteral(class_name.as_str().trim_start_matches('\\').to_string()),
            expr.span,
        );
        let name_value = lower_expr(ctx, &name_expr);
        return lower_new_dynamic_generic(ctx, name_value, args, expr);
    }
    // php-src allocates the object before evaluating the arguments, so `new A(new B())` numbers
    // A `#1`: reserve A's handle now when an argument may allocate one first.
    let reserved_handle = args.iter().any(arg_may_allocate_object).then(|| {
        ctx.emit_value(
            Op::ObjectHandleReserve,
            Vec::new(),
            None,
            PhpType::Int,
            Op::ObjectHandleReserve.default_effects(),
            Some(expr.span),
        )
    });
    let php_type = PhpType::Object(class_name.as_str().to_string());
    let result_staging = prepublish_user_call_result(
        ctx,
        sig.as_ref(),
        &ReturnArgAlias::None,
        &php_type,
        expr.span,
    );
    let reference_property_guard_mark = ctx.reference_property_guards.len();
    begin_call_argument_evaluation(ctx);
    ctx.call_argument_evaluation_scopes
        .last_mut()
        .expect("call argument scope")
        .live_property_reference_arguments = !args.iter().any(is_spread_arg);
    let previous_description = ctx.call_description.replace(
        super::scalar_param_guards::method_guard_description(ctx, class_name.as_str(), "__construct", false),
    );
    let previous_call_site = ctx.call_site_span.replace(expr.span);
    // `new C(...)` runs the constructor `C` resolves to, whatever its subclasses declare.
    let previous_exact_binding = ctx.exact_binding_call_site.replace(expr.span);
    let ref_place_rewrite = sig.as_ref().and_then(|signature| {
        super::ref_place_args::rewrite_typed_property_ref_args(ctx, signature, args)
    });
    let call_args = ref_place_rewrite
        .as_ref()
        .map_or(args, |rewrite| rewrite.args.as_slice());
    let mut operands = lower_user_args_with_signature(ctx, sig.as_ref(), call_args);
    ctx.call_description = previous_description;
    ctx.call_site_span = previous_call_site;
    ctx.exact_binding_call_site = previous_exact_binding;
    let evaluation_intermediates = finish_call_argument_evaluation(ctx, &mut operands);
    // Publish AFTER argument evaluation: a nested construction executed by an argument
    // (possibly from an included weak file) must not leave its own strictness behind for
    // this constructor to read.
    if is_mt19937_class(ctx, class_name.as_str()) {
        publish_call_strictness(ctx, expr.span);
    }
    let roots = root_user_call_operands(
        ctx,
        &mut operands,
        sig.as_ref(),
        &ReturnArgAlias::None,
        &php_type,
        expr.span,
    );
    ctx.invalidate_callable_ref_argument_locals(sig.as_ref(), &operands);
    if let Some(handle) = &reserved_handle {
        ctx.emit_void(
            Op::ObjectHandlePend,
            vec![handle.value],
            None,
            Op::ObjectHandlePend.default_effects(),
            Some(expr.span),
        );
    }
    // A class with no constructor anywhere in its chain takes no constructor operands: php
    // evaluates the arguments for their effects and discards them (`new A(f())`), which the
    // lowering above already did, and the release below retires them.
    let constructor_operands = if sig.is_none()
        && ctx.classes.contains_key(class_name.as_str().trim_start_matches('\\'))
        && crate::types::constructor_owner(&ctx.classes, class_name.as_str().trim_start_matches('\\'))
            .is_none()
    {
        Vec::new()
    } else {
        operands.clone()
    };
    // The rooted operands are released below, once, by `release_owned_call_arg_temporaries_with_roots`.
    let object =
        emit_object_new_value(ctx, class_name.as_str(), constructor_operands, php_type, expr.span);
    if reserved_handle.is_some() {
        ctx.emit_void(
            Op::ObjectHandleUnpend,
            Vec::new(),
            None,
            Op::ObjectHandleUnpend.default_effects(),
            Some(expr.span),
        );
    }
    stage_call_result(ctx, result_staging.as_ref(), object, expr.span);
    super::enum_argument_guards::drain_reference_property_guards(
        ctx,
        reference_property_guard_mark,
        expr.span,
    );
    release_owned_call_arg_temporaries_with_roots(
        ctx,
        &operands,
        None,
        &ReturnArgAlias::None,
        sig.as_ref(),
        &roots,
        expr.span,
    );
    retire_call_argument_intermediates(ctx, &evaluation_intermediates);
    if let Some(rewrite) = ref_place_rewrite {
        super::ref_place_args::finish_ref_place_rewrite(ctx, rewrite, expr.span);
    }
    take_prepublished_call_result(ctx, result_staging, object, expr.span)
}


/// Whether evaluating a constructor argument may allocate an object: anything but a literal,
/// a variable or a constant read (a call, a `new`, a closure, an operator over those...).
fn arg_may_allocate_object(arg: &Expr) -> bool {
    match &arg.kind {
        ExprKind::IntLiteral(_)
        | ExprKind::FloatLiteral(_)
        | ExprKind::StringLiteral(_)
        | ExprKind::BoolLiteral(_)
        | ExprKind::Null
        | ExprKind::Variable(_)
        | ExprKind::ConstRef(_)
        | ExprKind::ClassConstant { .. }
        | ExprKind::This => false,
        ExprKind::NamedArg { value, .. } => arg_may_allocate_object(value),
        ExprKind::Negate(inner) => arg_may_allocate_object(inner),
        ExprKind::ArrayLiteral(items) => items.iter().any(arg_may_allocate_object),
        ExprKind::ArrayLiteralAssoc(items) => items
            .iter()
            .any(|(key, value)| arg_may_allocate_object(key) || arg_may_allocate_object(value)),
        _ => true,
    }
}


/// Rewrites `new IteratorIterator($x)` so an interpreter-declared aggregate is unwrapped by the
/// interpreter.
///
/// The compiled constructor recognizes an `IteratorAggregate` by its compiled class id, which a
/// class that `eval()` or the runtime autoloader declared does not have: such a source reached
/// "foreach over iterable with unsupported kind". The source variable is asked the way every other
/// compiled `instanceof` and method call asks, through the bridge:
/// `new IteratorIterator($x instanceof \\IteratorAggregate ? $x->getIterator() : $x)`. A source
/// that is already an `Iterator` (or any non-aggregate) is passed through unchanged.
///
/// Only a plain variable source is rewritten, because the expression is evaluated more than once.
fn unwrap_eval_aggregate_iterator_source(
    ctx: &LoweringContext<'_, '_>,
    args: &[Expr],
) -> Option<Vec<Expr>> {
    let first = args.first()?;
    let ExprKind::Variable(name) = &first.kind else {
        return None;
    };
    if matches!(args.get(1).map(|arg| &arg.kind), Some(ExprKind::NamedArg { .. })) {
        return None;
    }
    // A source whose static class already is an Iterator needs no unwrapping.
    if let PhpType::Object(class) = ctx.local_type(name) {
        if class_implements_interface_for_ir(ctx, &class, "Iterator") {
            return None;
        }
    }
    let span = first.span;
    // `is_a()` and `call_user_func()` rather than `instanceof` and a method call: narrowing the
    // variable by `instanceof` re-types its loads in the arm, and the typed call that follows
    // released a reference the load never took -- an eval-owned argument was freed under its
    // caller. The function forms keep the variable boxed and go through the bridge-aware paths.
    let condition = Expr::new(
        ExprKind::FunctionCall {
            name: Name::unqualified("is_a"),
            args: vec![
                first.clone(),
                Expr::new(ExprKind::StringLiteral("IteratorAggregate".to_string()), span),
            ],
        },
        span,
    );
    let callable = Expr::new(
        ExprKind::ArrayLiteral(vec![
            first.clone(),
            Expr::new(ExprKind::StringLiteral("getIterator".to_string()), span),
        ]),
        span,
    );
    let unwrapped = Expr::new(
        ExprKind::FunctionCall {
            name: Name::unqualified("call_user_func"),
            args: vec![callable],
        },
        span,
    );
    let source = Expr::new(
        ExprKind::Ternary {
            condition: Box::new(condition),
            then_expr: Box::new(unwrapped),
            else_expr: Box::new(first.clone()),
        },
        span,
    );
    let mut rewritten = args.to_vec();
    rewritten[0] = source;
    Some(rewritten)
}

/// Returns whether a resolved class name is `Random\Engine\Mt19937` or inherits from it.
///
/// A subclass keeps the injected constructor, so constructing it must publish the call
/// site's strictness exactly like a direct `Mt19937` construction.
fn is_mt19937_class(ctx: &LoweringContext<'_, '_>, class_name: &str) -> bool {
    let mut current = Some(class_name.trim_start_matches('\\').to_string());
    while let Some(name) = current {
        if php_symbol_key(&name) == "random\\engine\\mt19937" {
            return true;
        }
        current = ctx.classes.get(&name).and_then(|info| info.parent.clone());
    }
    false
}

/// Publishes the constructing file's `strict_types` state for the next constructor call.
///
/// A prelude constructor cannot read the call site's source profile from PHP, so every site
/// that may construct `Random\Engine\Mt19937` stores it in the runtime slot the injected
/// `__elephc_call_strict_types()` builtin reads. Fixed construction publishes for that class
/// and its subclasses; dynamic construction publishes unconditionally because the class is
/// only known at run time.
pub(super) fn publish_call_strictness(ctx: &mut LoweringContext<'_, '_>, span: Span) {
    publish_call_strictness_value(ctx, span, crate::source::current_strict_types());
}

/// Publishes the caller's strictness before an explicit `__construct` method call.
///
/// `new` sites publish through the construction lowerers; an explicit
/// `$engine->__construct(...)` or `parent::__construct(...)` is an ordinary method call
/// and must publish the same per-file state before the injected constructor reads it.
pub(super) fn publish_constructor_call_strictness(
    ctx: &mut LoweringContext<'_, '_>,
    method: &str,
    span: Span,
) {
    // Compiler-generated constructor dispatch thunks (dynamic `new` planning) carry no
    // source profile; publishing there would overwrite the user's call site with weak mode.
    if span.is_from_source() && php_symbol_key(method) == "__construct" {
        // A reflected invocation coerces its arguments regardless of the calling file's
        // `strict_types` mode, so it must publish weak typing instead of suppressing the
        // publication (the slot would otherwise keep the previous construction site's value).
        // Only the dispatched call itself matches; constructors nested in its forwarded
        // arguments keep the calling file's mode.
        let reflected = ctx.reflected_invoke_call_span == Some(span);
        let strict = !reflected && crate::source::current_strict_types();
        publish_call_strictness_value(ctx, span, strict);
    }
}

/// Publishes the caller's strictness before an explicit `Mt19937::__construct` static call.
///
/// A synthesized reflection-subclass constructor must keep its forwarding
/// `parent::__construct(...)` as the first action, so only a static receiver that actually
/// names `Random\Engine\Mt19937` (or inherits it) publishes here; an unrelated parent call
/// must not insert an instruction ahead of the forwarding invariant.
pub(super) fn publish_static_constructor_call_strictness(
    ctx: &mut LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
    method: &str,
    span: Span,
) {
    if !span.is_from_source() || php_symbol_key(method) != "__construct" {
        return;
    }
    let Some(class_name) = super::static_method_calls::static_receiver_class_name(ctx, receiver)
    else {
        return;
    };
    if is_mt19937_class(ctx, &class_name) {
        let reflected = ctx.reflected_invoke_call_span == Some(span);
        let strict = !reflected && crate::source::current_strict_types();
        publish_call_strictness_value(ctx, span, strict);
    }
}

/// Publishes an explicit `strict_types` value for the next constructor call.
pub(super) fn publish_call_strictness_value(
    ctx: &mut LoweringContext<'_, '_>,
    span: Span,
    strict_types: bool,
) {
    let strict = ctx.builder.emit_const_bool(strict_types);
    ctx.emit_void(
        Op::CoreBuiltin,
        vec![strict],
        Some(Immediate::I64(
            crate::ir::CoreBuiltinOp::PublishCallStrictness.as_i64(),
        )),
        crate::ir::CoreBuiltinOp::PublishCallStrictness.effects(),
        Some(span),
    );
}

/// Emits fixed-class object construction and releases owned constructor argument temporaries.
///
/// A newly allocated object cannot alias a constructor argument. The constructor has already
/// retained or copied every argument it keeps by the time `ObjectNew` returns, so the caller's
/// owning temporary references can be dropped without the general call-result alias guard.
pub(super) fn emit_fixed_object_new(
    ctx: &mut LoweringContext<'_, '_>,
    class_name: &str,
    operands: Vec<ValueId>,
    php_type: PhpType,
    span: Span,
) -> LoweredValue {
    let object = emit_object_new_value(ctx, class_name, operands.clone(), php_type, span);
    release_owned_call_arg_temporaries(
        ctx,
        &operands,
        None,
        &ReturnArgAlias::None,
        span,
    );
    object
}

/// Emits the `ObjectNew` itself, leaving the operands' ownership to the caller.
fn emit_object_new_value(
    ctx: &mut LoweringContext<'_, '_>,
    class_name: &str,
    operands: Vec<ValueId>,
    php_type: PhpType,
    span: Span,
) -> LoweredValue {
    // A fixed class name can still require runtime construction when this function is
    // reachable from an eval barrier: codegen may need the eval-native fallback for
    // declarations materialized by a runtime include. Reserve the context before
    // emitting `ObjectNew`, so that fallback never reaches codegen without its slot.
    if ctx.has_eval_barrier() {
        ctx.declare_eval_context_local();
    }
    // A build without the interpreter has no interpreter to fall back to for a name the compiler did not see.
    if !crate::no_interpreter::is_enabled()
        && (is_reflection_owner_class_name(class_name)
            || reflection_object_new_requires_eval_context(ctx, class_name, &operands))
    {
        ctx.declare_eval_context_local();
    }
    let data = ctx.intern_class_name(class_name);
    ctx.emit_value(
        Op::ObjectNew,
        operands,
        Some(Immediate::Data(data)),
        php_type,
        Op::ObjectNew.default_effects(),
        Some(span),
    )
}

/// Returns whether a construction targets a Reflection owner whose metadata may
/// be supplied by a runtime include even when its constructor operands are literals.
fn is_reflection_owner_class_name(class_name: &str) -> bool {
    matches!(
        php_symbol_key(class_name.trim_start_matches('\\')).as_str(),
        "reflectionclass"
            | "reflectionobject"
            | "reflectionfunction"
            | "reflectionmethod"
            | "reflectionproperty"
            | "reflectionparameter"
            | "reflectionclassconstant"
            | "reflectionenum"
            | "reflectionenumunitcase"
            | "reflectionenumbackedcase"
    )
}

/// Returns whether a fixed Reflection construction needs runtime metadata and its persistent
/// eval context rather than compile-time literal metadata.
fn reflection_object_new_requires_eval_context(
    ctx: &LoweringContext<'_, '_>,
    class_name: &str,
    operands: &[ValueId],
) -> bool {
    if !matches!(
        php_symbol_key(class_name.trim_start_matches('\\')).as_str(),
        "reflectionclass"
            | "reflectionobject"
            | "reflectionfunction"
            | "reflectionmethod"
            | "reflectionproperty"
            | "reflectionparameter"
            | "reflectionclassconstant"
            | "reflectionenum"
            | "reflectionenumunitcase"
            | "reflectionenumbackedcase"
    ) {
        return false;
    }
    operands.iter().any(|operand| {
        let ty = ctx.builder.value_php_type(*operand).codegen_repr();
        matches!(
            ty,
            PhpType::Callable | PhpType::Object(_) | PhpType::Mixed | PhpType::Union(_)
        ) || (ty == PhpType::Str
            && !matches!(
                ctx.builder.value_defining_op(*operand),
                Some(Op::ConstStr | Op::ConstClassName)
            ))
    })
}

/// Lowers `ReflectionClass(object)` while preserving object operands for runtime class metadata.
pub(super) fn lower_reflection_class_constructor_operands(
    ctx: &mut LoweringContext<'_, '_>,
    args: &[Expr],
) -> Option<Vec<ValueId>> {
    let reflected_arg = reflection_class_constructor_class_arg(ctx, args)?;
    let class_name = instance_callable_object_class(ctx, &reflected_arg)?;
    let lowered = lower_expr(ctx, &reflected_arg);
    match ctx.builder.value_php_type(lowered.value).codegen_repr() {
        PhpType::Object(_) => return Some(vec![lowered.value]),
        // A gradual value only CLAIMS the class: a by-reference `?\ReflectionClass &$class`
        // keeps its declared type while holding the string the body stored into it, and folding
        // that claim into a constant reflected `ReflectionClass` itself. Symfony's
        // `LazyServiceDumper::getProxyClass()` is that shape, and every lazy ghost was dumped as
        // `new \ReflectionClass('ReflectionClass')`. The runtime constructor reads the value.
        PhpType::Mixed | PhpType::Union(_) => return Some(vec![lowered.value]),
        _ => {}
    }
    if ctx.value_is_owning_temporary(lowered) {
        crate::ir_lower::ownership::release_if_owned(ctx, lowered, Some(reflected_arg.span));
    }
    let data = ctx.intern_class_name(&class_name);
    let value = ctx.emit_value(
        Op::ConstClassName,
        Vec::new(),
        Some(Immediate::Data(data)),
        PhpType::Str,
        Op::ConstClassName.default_effects(),
        Some(reflected_arg.span),
    );
    Some(vec![value.value])
}

/// Lowers direct `ReflectionMethod` constructor operands to literal class and method names.
pub(super) fn lower_reflection_method_constructor_operands(
    ctx: &mut LoweringContext<'_, '_>,
    args: &[Expr],
) -> Option<Vec<ValueId>> {
    let (class_arg, method_arg) = reflection_method_constructor_regular_args(ctx, args)?;
    // The one-argument `'Class::method'` form is split into its two literals here, bypassing the
    // constructor that raises php 8.4's deprecation, so the call site raises it.
    if args.len() == 1
        && crate::codegen_support::compile_php_version() >= crate::web_prelude::PhpVersion::Php84
    {
        let span = args[0].span;
        let message = "Calling ReflectionMethod::__construct() with 1 argument is deprecated, \
                       use ReflectionMethod::createFromMethodName() instead";
        let call = Expr::new(
            ExprKind::FunctionCall {
                name: crate::names::Name::from_parts(
                    crate::names::NameKind::FullyQualified,
                    vec!["__elephc_builtin_deprecated".to_string()],
                ),
                args: vec![Expr::new(ExprKind::StringLiteral(message.to_string()), span)],
            },
            span,
        );
        lower_expr(ctx, &call);
    }
    Some(vec![
        lower_expr(ctx, &class_arg).value,
        lower_expr(ctx, &method_arg).value,
    ])
}

/// Lowers PHP `clone $object` to a shallow object-copy opcode and optional `__clone()` hook.
pub(super) fn lower_clone(ctx: &mut LoweringContext<'_, '_>, inner: &Expr, expr: &Expr) -> LoweredValue {
    let object = lower_expr(ctx, inner);
    // An operand that always throws (`clone $null->method()`) ended the block: nothing is left
    // to copy, and its value has no object type to take a clone of.
    if ctx.builder.insertion_block_is_terminated() {
        return object;
    }
    let object_ty = ctx.builder.value_php_type(object.value);
    if matches!(object_ty, PhpType::Callable) {
        return lower_closure_clone(ctx, inner, object, expr);
    }
    let result_ty = match object_ty.codegen_repr() {
        PhpType::Object(class_name) => PhpType::Object(class_name),
        PhpType::Mixed | PhpType::Union(_) => PhpType::Mixed,
        other => unreachable!("clone expression reached EIR lowering with {other:?}"),
    };
    // The result record is outside the source root. A temporary source object's destructor can
    // throw while its post-clone owner is retired, and the already-created clone must remain
    // reachable from that same-frame catch.
    let result_staging = prepublish_call_result(ctx, &result_ty, expr.span);
    let (object, object_owner) = root_owned_call_operand(ctx, object, expr.span);
    let cloned = ctx.emit_owned_value(
        Op::RuntimeCall,
        vec![object.value],
        Some(Immediate::RuntimeCall(crate::ir::RuntimeCallTarget::Function(
            crate::ir::RuntimeFnId::CloneWith,
        ))),
        result_ty,
        crate::ir::RuntimeFnId::CloneWith.effects(),
        Some(expr.span),
    );
    stage_call_result(ctx, result_staging.as_ref(), cloned, expr.span);
    if let Some(owner) = object_owner {
        retire_owned_call_operand(ctx, owner, expr.span);
    }
    take_prepublished_call_result(ctx, result_staging, cloned, expr.span)
}

/// Lowers `clone $closure` to a null-receiver rebind: a fresh descriptor copy that keeps
/// `$this`, scope and every capture, with its own references to them (as php's cloned Closure).
fn lower_closure_clone(
    ctx: &mut LoweringContext<'_, '_>,
    inner: &Expr,
    closure: LoweredValue,
    expr: &Expr,
) -> LoweredValue {
    let result_staging = prepublish_call_result(ctx, &PhpType::Callable, expr.span);
    let (closure, closure_owner) = root_owned_call_operand(ctx, closure, inner.span);
    // A raw zero, not a tagged null: `__rt_closure_bind` tests its receiver word against 0.
    let no_receiver = lower_int_literal(ctx, 0, expr);
    let cloned = emit_closure_bind_with_scope(
        ctx,
        closure.value,
        no_receiver.value,
        None,
        None,
        expr,
    );
    stage_call_result(ctx, result_staging.as_ref(), cloned, expr.span);
    if let Some(owner) = closure_owner {
        retire_owned_call_operand(ctx, owner, expr.span);
    }
    take_prepublished_call_result(ctx, result_staging, cloned, expr.span)
}

/// Metadata operand source for direct `ReflectionParameter` constructor lowering.
pub(super) enum ReflectionParameterConstructorOperand {
    Expr(Expr),
    ClassName { name: String, span: Span },
    ObjectExpr { expr: Expr, span: Span },
}

/// Lowers validated `ReflectionParameter` constructor arguments into metadata operands.
///
/// Method targets lower as `[class, method, parameter]`; function targets lower
/// as `[function, parameter]`.
pub(super) fn lower_reflection_parameter_constructor_operands(
    ctx: &mut LoweringContext<'_, '_>,
    args: &[Expr],
) -> Option<Vec<ValueId>> {
    let arg_exprs = reflection_parameter_constructor_arg_exprs(ctx, args)?;
    Some(
        arg_exprs
            .iter()
            .map(|arg| lower_reflection_parameter_constructor_operand(ctx, arg))
            .collect(),
    )
}

/// Lowers one direct `ReflectionParameter` metadata operand.
pub(super) fn lower_reflection_parameter_constructor_operand(
    ctx: &mut LoweringContext<'_, '_>,
    operand: &ReflectionParameterConstructorOperand,
) -> ValueId {
    match operand {
        ReflectionParameterConstructorOperand::Expr(expr) => lower_expr(ctx, expr).value,
        ReflectionParameterConstructorOperand::ObjectExpr { expr, span } => {
            let object = lower_expr(ctx, expr);
            let class_name = reflection_parameter_lowered_object_class_name(ctx, object.value)
                .expect("ReflectionParameter object target must be type-checked as a known object");
            if ctx.value_is_owning_temporary(object) {
                crate::ir_lower::ownership::release_if_owned(ctx, object, Some(*span));
            }
            emit_reflection_parameter_class_name_operand(ctx, &class_name, *span)
        }
        ReflectionParameterConstructorOperand::ClassName { name, span } => {
            emit_reflection_parameter_class_name_operand(ctx, name, *span)
        }
    }
}

/// Emits one class-name operand for direct `ReflectionParameter` metadata.
pub(super) fn emit_reflection_parameter_class_name_operand(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    span: Span,
) -> ValueId {
    let data = ctx.intern_class_name(name);
    ctx.emit_value(
        Op::ConstClassName,
        Vec::new(),
        Some(Immediate::Data(data)),
        PhpType::Str,
        Op::ConstClassName.default_effects(),
        Some(span),
    )
    .value
}

/// Returns metadata operand expressions from a normalized static `ReflectionParameter` call.
pub(super) fn reflection_parameter_constructor_arg_exprs(
    ctx: &LoweringContext<'_, '_>,
    args: &[Expr],
) -> Option<Vec<ReflectionParameterConstructorOperand>> {
    let args = expand_static_call_spread_args(args);
    if args.iter().any(is_spread_arg) {
        return None;
    }
    let (target, parameter) = if crate::types::call_args::has_named_args(&args) {
        let sig = ctx
            .classes
            .get("ReflectionParameter")
            .and_then(|class_info| class_info.methods.get("__construct"))?;
        let call_span = args
            .first()
            .map(|arg| arg.span)
            .unwrap_or_else(crate::span::Span::dummy);
        let plan =
            crate::types::call_args::plan_call_args_with_regular_param_count_and_assoc_spreads(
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
        (
            planned_regular_arg_expr(plan.regular_args.first()?)?.clone(),
            planned_regular_arg_expr(plan.regular_args.get(1)?)?.clone(),
        )
    } else {
        (args.first()?.clone(), args.get(1)?.clone())
    };
    match &target.kind {
        ExprKind::ArrayLiteral(items) if items.len() == 2 => {
            let owner = reflection_parameter_method_owner_operand(ctx, &items[0])?;
            Some(vec![
                owner,
                ReflectionParameterConstructorOperand::Expr(items[1].clone()),
                ReflectionParameterConstructorOperand::Expr(parameter),
            ])
        }
        ExprKind::StringLiteral(_) => Some(vec![
            ReflectionParameterConstructorOperand::Expr(target),
            ReflectionParameterConstructorOperand::Expr(parameter),
        ]),
        _ => None,
    }
}

/// Returns the static class-name operand for a ReflectionParameter method target.
pub(super) fn reflection_parameter_method_owner_operand(
    ctx: &LoweringContext<'_, '_>,
    owner: &Expr,
) -> Option<ReflectionParameterConstructorOperand> {
    match &owner.kind {
        ExprKind::StringLiteral(name) => Some(ReflectionParameterConstructorOperand::ClassName {
            name: name.clone(),
            span: owner.span,
        }),
        ExprKind::ClassConstant { receiver } => {
            static_receiver_class_name(ctx, receiver).map(|name| {
                ReflectionParameterConstructorOperand::ClassName {
                    name,
                    span: owner.span,
                }
            })
        }
        ExprKind::Variable(name) => {
            let PhpType::Object(class_name) = ctx.local_type(name).codegen_repr() else {
                return None;
            };
            if class_name.is_empty() {
                return None;
            }
            Some(ReflectionParameterConstructorOperand::ClassName {
                name: class_name,
                span: owner.span,
            })
        }
        ExprKind::This => {
            ctx.current_class
                .clone()
                .map(|name| ReflectionParameterConstructorOperand::ClassName {
                    name,
                    span: owner.span,
                })
        }
        _ => Some(ReflectionParameterConstructorOperand::ObjectExpr {
            expr: owner.clone(),
            span: owner.span,
        }),
    }
}

/// Returns the concrete class name from a lowered object target.
pub(super) fn reflection_parameter_lowered_object_class_name(
    ctx: &LoweringContext<'_, '_>,
    value: ValueId,
) -> Option<String> {
    let PhpType::Object(class_name) = ctx.builder.value_php_type(value).codegen_repr() else {
        return None;
    };
    if class_name.is_empty() || !ctx.classes.contains_key(class_name.as_str()) {
        return None;
    }
    Some(class_name)
}

/// Lowers PHP `new $class(...)` into the generic dynamic-new EIR opcode.
///
/// Arguments go through the same shared normalization as every other call surface first:
/// statically-known spreads are flattened to positional/named arguments (`f(...[1, 2])`
/// behaves like `f(1, 2)` and `f(...["a" => 1])` like `f(a: 1)`). The generic dynamic-new
/// opcode passes operands straight through to a runtime class-name dispatch that matches
/// candidates by exact constructor arity, so any call shape that needs per-class planning
/// (named arguments, omitted optional parameters, runtime spreads) is lowered as an
/// explicit class-name dispatch chain instead, where each branch constructs a fixed class
/// through `lower_new_object` and therefore reuses `plan_call_args` in full.
pub(super) fn lower_new_dynamic(
    ctx: &mut LoweringContext<'_, '_>,
    name_expr: &Expr,
    args: &[Expr],
    expr: &Expr,
) -> LoweredValue {
    let args = expand_static_call_spread_args(args);
    let name_value = lower_expr(ctx, name_expr);
    // Constructor arguments can replace the original class-name binding. Retain its
    // evaluated value, including provisional string projections from Mixed locals.
    let name_type = ctx.builder.value_php_type(name_value.value);
    let (name_value, name_owner) = if Ownership::php_type_needs_lifetime_tracking(&name_type) {
        let name_temp = ctx.declare_hidden_temp(name_type.clone());
        store_value_into_temp(ctx, &name_temp, name_type, name_value, expr.span);
        let slot = ctx.local_slots[&name_temp];
        register_owned_call_operand(ctx, slot, expr.span);
        let borrowed = ctx.load_local(&name_temp, Some(expr.span));
        ctx.builder.set_value_ownership(borrowed.value, Ownership::Borrowed);
        (borrowed, Some(slot))
    } else { (name_value, None) };
    crate::ir_lower::property_default_errors::for_dynamic_class(ctx, name_value, expr.span);
    // The bodies of the builtin `ReflectionClass::newInstance()` family are `new $this->__name(...$args)`
    // over a runtime array: planning that per class repeats a class-specific argument binder for
    // every class in the module, in every one of those bodies (about 1M instructions each in a
    // framework build). The runtime-argument-container form binds the same arguments at run time
    // through the shared dynamic-new helper instead.
    let reflection_body_with_runtime_args = !std::env::var_os("ELEPHC_NO_OUTLINED_DYNAMIC_NEW")
        .is_some()
        && ctx
            .current_class
            .as_deref()
            .is_some_and(|class| crate::ir_lower::reflection::canonical_builtin_reflection_class_name(class).is_some())
        && args.len() == 1
        && is_spread_arg(&args[0]);
    let planned = if reflection_body_with_runtime_args {
        None
    } else {
        lower_new_dynamic_planned_dispatch(ctx, name_value, &args, expr)
    };
    let result = planned.unwrap_or_else(|| lower_new_dynamic_generic(ctx, name_value, &args, expr));
    if let Some(slot) = name_owner {
        let guard_result = ctx.value_is_owning_temporary(result)
            && !ctx.has_call_argument_guard(result.value);
        if guard_result { guard_descriptor_container(ctx, result, expr.span); }
        retire_owned_call_operand(ctx, slot, expr.span);
        if guard_result { ctx.unguard_call_argument(result.value, expr.span); }
    }
    result
}

/// Emits the generic runtime class-name dispatch for `new $class(...)`.
///
/// The class-name operand is already lowered so both the direct path and the
/// planned-dispatch fallback branch can share it.
///
/// Static spread flattening and planned dispatch run before this, so most call shapes
/// arrive as plain positional arguments. What survives both — a spread whose operand is
/// only known at runtime, or named arguments the planner could not resolve to a class —
/// is passed through the runtime argument container rather than dropped on the floor.
///
/// This is also the planned-dispatch fallback. It once had a positional-only twin in `expr/mod.rs`
/// that shadowed it there, so a runtime `...$args` reaching an eval-declared class through that
/// fallback was bound as ONE array argument -- `ReflectionAttribute::newInstance()` on an
/// attribute class only the autoloader supplied.
pub(super) fn lower_new_dynamic_generic(
    ctx: &mut LoweringContext<'_, '_>,
    name_value: LoweredValue,
    args: &[Expr],
    expr: &Expr,
) -> LoweredValue {
    if ctx.web && !crate::no_interpreter::is_enabled() {
        ctx.declare_eval_context_local();
    }
    let mut operands = vec![name_value.value];
    let spread_or_named =
        args.iter().any(is_spread_arg) || crate::types::call_args::has_named_args(args);
    // Plain positional arguments take the same container, so the site constructs through the
    // record table instead of a compare-and-construct arm per class: on the Symfony demo the
    // positional constructor helpers were ~2.4 M instructions, 39 MB of the binary. A variable is
    // passed as a reference marker, which a by-reference parameter binds; any OTHER place a
    // by-reference parameter could bind (`$this->items`, `$a[0]`, `self::$x`) keeps the positional
    // form, which binds it. The site's argument count travels as `I64` for the arity check.
    // OPT-IN (`ELEPHC_DYNAMIC_NEW_CONTAINER=1`): an explicit arm that builds a Throwable whose
    // constructor reads its arguments leaks a string on this path (bead elephc-4cs6), which the
    // positional form does not; on the Symfony demo the switch saves 25 MB and no build time.
    let positional_container = !spread_or_named
        && std::env::var_os("ELEPHC_DYNAMIC_NEW_CONTAINER").is_some()
        && !args.iter().any(|arg| {
            matches!(
                arg.kind,
                ExprKind::ArrayAccess { .. }
                    | ExprKind::PropertyAccess { .. }
                    | ExprKind::DynamicPropertyAccess { .. }
                    | ExprKind::NullsafePropertyAccess { .. }
                    | ExprKind::StaticPropertyAccess { .. }
                    | ExprKind::DynamicStaticPropertyAccess { .. }
            )
        });
    let uses_runtime_arg_container = spread_or_named || positional_container;
    let result_staging = if uses_runtime_arg_container { None } else {
        prepublish_call_result(ctx, &PhpType::Mixed, expr.span)
    };
    let mut positional = Vec::new();
    let mut intermediates = Vec::new();
    let mut roots = Vec::new();
    let arg_container = if uses_runtime_arg_container {
        let arg_container = lower_untyped_descriptor_invoker_arg_container(ctx, args, expr.span);
        // A variadic parameter that received a named argument is typed `iterable` (its storage
        // may be a list or a hash), and the invoker normalizes only arrays and boxed values. The
        // box carries the run-time kind; it is owned here and released with the container below.
        let arg_container =
            if ctx.builder.value_php_type(arg_container.value).codegen_repr() == PhpType::Iterable {
                ctx.box_value_as_mixed(arg_container, PhpType::Mixed, Some(expr.span))
            } else {
                arg_container
            };
        operands.push(arg_container.value);
        let owns_arguments = ctx.value_is_owning_temporary(arg_container);
        if owns_arguments && !ctx.has_call_argument_guard(arg_container.value) {
            guard_descriptor_container(ctx, arg_container, expr.span);
        }
        Some((arg_container, owns_arguments))
    } else {
        begin_call_argument_evaluation(ctx);
        positional = lower_args(ctx, args);
        intermediates = finish_call_argument_evaluation(ctx, &mut positional);
        roots = root_user_call_operands(ctx, &mut positional, None, &ReturnArgAlias::None,
            &PhpType::Mixed, expr.span);
        operands.extend(positional.iter().copied());
        None
    };
    // Arguments are fully evaluated above; a nested construction cannot overwrite the
    // published strictness before this constructor runs.
    publish_call_strictness(ctx, expr.span);
    let result = ctx.emit_value(
        Op::DynamicObjectNewMixed,
        operands,
        if positional_container {
            Some(Immediate::I64(args.len() as i64))
        } else {
            uses_runtime_arg_container.then_some(Immediate::Bool(true))
        },
        PhpType::Mixed,
        Op::DynamicObjectNewMixed.default_effects(),
        Some(expr.span),
    );
    stage_call_result(ctx, result_staging.as_ref(), result, expr.span);
    if let Some((arg_container, true)) = arg_container {
        let guard_result = ctx.value_is_owning_temporary(result);
        if guard_result {
            guard_descriptor_container(ctx, result, expr.span);
        }
        ctx.unguard_call_argument(arg_container.value, expr.span);
        crate::ir_lower::ownership::release_if_owned(ctx, arg_container, Some(expr.span));
        if guard_result {
            ctx.unguard_call_argument(result.value, expr.span);
        }
    } else if !uses_runtime_arg_container {
        release_owned_call_arg_temporaries_with_roots(ctx, &positional, None,
            &ReturnArgAlias::None, None, &roots, expr.span);
        retire_call_argument_intermediates(ctx, &intermediates);
    }
    take_prepublished_call_result(ctx, result_staging, result, expr.span)
}

/// Lowers dynamic object construction.
pub(super) fn lower_new_dynamic_object(
    ctx: &mut LoweringContext<'_, '_>,
    class_name: &Expr,
    fallback_class: &Name,
    required_parent: &Name,
    args: &[Expr],
    expr: &Expr,
) -> LoweredValue {
    let class_name = lower_expr(ctx, class_name);
    crate::ir_lower::property_default_errors::for_dynamic_class(ctx, class_name, expr.span);
    if let Some(value) = lower_planned_collector_new(
        ctx, class_name, fallback_class.as_str(), None, args, expr,
    ) {
        return value;
    }
    let mut operands = vec![class_name.value];
    operands.extend(lower_args(ctx, args));
    publish_call_strictness(ctx, expr.span);
    let name = format!("{}|{}", fallback_class.as_str(), required_parent.as_str());
    let data = ctx.intern_class_name(&name);
    ctx.emit_value(
        Op::DynamicObjectNew,
        operands,
        Some(Immediate::Data(data)),
        PhpType::Object(fallback_class.as_str().to_string()),
        Op::DynamicObjectNew.default_effects(),
        Some(expr.span),
    )
}

/// Reuses fixed-class argument binding for late-bound constructors with hidden collectors.
pub(super) fn lower_planned_collector_new(
    ctx: &mut LoweringContext<'_, '_>,
    class_name: LoweredValue,
    fallback: &str,
    only_descendants_of: Option<&str>,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    if !args.iter().any(is_spread_arg)
        || !constructor_signature(ctx, &Name::from(fallback.to_string()))
            .is_some_and(crate::func_args::sig_collects_surplus_args)
    {
        return None;
    }
    let mut candidates = dynamic_new_planned_candidate_classes(ctx, args, true);
    // `new static` only ever builds the lexical class or a descendant. Left unfiltered, every
    // class of the program got a branch: Symfony's `RememberMeDetails::fromRawCookie()` (its
    // constructor reads `func_num_args()`) grew to 8 M lines, 6% of the Demo's code.
    if let Some(parent) = only_descendants_of {
        candidates.retain(|class| is_same_or_descendant_class(ctx, class, parent));
    }
    if candidates.is_empty() { return None; }
    let mixed = lower_new_dynamic_planned_value(ctx, class_name, &candidates, args, expr);
    let ty = PhpType::Object(fallback.to_string());
    let object = ctx.emit_owned_value(Op::MixedUnbox, vec![mixed.value], None, ty.clone(),
        Op::mixed_unbox_effects(&ty), Some(expr.span));
    release_coerced_source_if_owned(ctx, mixed, Some(expr.span));
    Some(object)
}

/// Returns constructor signature metadata when available for a fixed class.
///
/// Resolved through [`crate::types::constructor_owner`] rather than off the instantiated
/// class's own `methods` map: a private constructor is not inherited, so a descendant of a
/// class with one carries no `__construct` entry even though PHP instantiates it through the
/// ancestor's constructor. Reading `methods` directly made that descendant look like it had
/// NO constructor, so omitted defaults were never padded and `fixed_new` then rejected the
/// arity — `new Child()` on `private function __construct(int $n = 1)` failed with
/// `constructor call to Child::__construct with 0 args for 1 params` (issue #868).
///
/// An inherited public or protected constructor is unaffected: the owner walk stops at the
/// instantiated class itself whenever its own map has the entry.
pub(super) fn constructor_signature<'a>(
    ctx: &'a LoweringContext<'_, '_>,
    class_name: &Name,
) -> Option<&'a FunctionSig> {
    let key = php_symbol_key("__construct");
    crate::types::constructor_owner(ctx.classes, class_name.as_str().trim_start_matches('\\'))
        .and_then(|(_, class_info)| class_info.methods.get(&key))
}
