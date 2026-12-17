//! Purpose:
//! Core instance-method dispatch and Closure rebinding methods.
//!
//! Called from:
//! - `crate::ir_lower::expr`.
//!
//! Key details:
//! - Preserves source-order evaluation, EIR typing, effects, and ownership contracts.

use super::*;
use std::cell::RefCell;
use std::collections::HashMap;

thread_local! {
    /// Ancestor/method descendant searches already answered for this lowering run.
    ///
    /// The class set is fixed for a whole program, so a repeated statically-missing call site
    /// would otherwise walk every descendant chain again. Cleared by `lower_program`.
    static DESCENDANT_CACHE: RefCell<HashMap<(String, String), bool>> = RefCell::new(HashMap::new());
}

/// Clears the per-program descendant-dispatch cache.
pub(crate) fn clear_descendant_cache() {
    DESCENDANT_CACHE.with(|cache| cache.borrow_mut().clear());
}

/// Returns a cached descendant answer, computing and storing it on a miss.
fn cached_descendant_answer(
    ancestor: &str,
    method: &str,
    compute: impl FnOnce() -> bool,
) -> bool {
    let key = (
        ancestor.trim_start_matches('\\').to_ascii_lowercase(),
        method.to_ascii_lowercase(),
    );
    if let Some(answer) = DESCENDANT_CACHE.with(|cache| cache.borrow().get(&key).copied()) {
        return answer;
    }
    let answer = compute();
    DESCENDANT_CACHE.with(|cache| {
        cache.borrow_mut().insert(key, answer);
    });
    answer
}

/// Synthesizes `__call(string $name, array $arguments)` when only a descendant declares it.
fn synthesized_magic_call_args(
    ctx: &LoweringContext<'_, '_>,
    object: crate::ir::ValueId,
    method: &str,
    args: &[Expr],
    span: Span,
) -> Option<Vec<Expr>> {
    if method_signature(ctx, object, method).is_some() {
        return None;
    }
    let object_ty = ctx.builder.value_php_type(object);
    let (class_name, _) = singular_object_class(&object_ty)?;
    if !descendant_provides_call(ctx, class_name.trim_start_matches('\\')) {
        return None;
    }
    // A class that itself declares or inherits `__call` forwards through the shared magic-call
    // lowering (`magic_method_calls`), which builds the argument container as an unwind-visible
    // owner and retires it after the call. The synthesized literal below is for a class that only
    // a DESCENDANT gives `__call`; passed to a boxed receiver it was never boxed or released, so
    // every such call leaked the container.
    if class_method_signature(ctx, class_name.trim_start_matches('\\'), "__call").is_some() {
        return None;
    }
    // Preserve positional, named and spread argument semantics in the forwarded array.
    let entries = args
        .iter()
        .map(|arg| match &arg.kind {
            ExprKind::NamedArg { name, value } => crate::parser::ast::ArrayEntry::Keyed(
                Expr::new(ExprKind::StringLiteral(name.clone()), arg.span),
                (**value).clone(),
            ),
            ExprKind::Spread(inner) => crate::parser::ast::ArrayEntry::Spread((**inner).clone()),
            _ => crate::parser::ast::ArrayEntry::Value(arg.clone()),
        })
        .collect();
    Some(vec![
        Expr::new(ExprKind::StringLiteral(method.to_string()), span),
        Expr::new(ExprKind::ArrayLiteralMixed(entries), span),
    ])
}

/// Reports whether `type_name` is `ancestor` or reaches it through `extends`/`implements`.
///
/// PHP's class ancestry has two edges: a class's `parent` and the interfaces it implements
/// (directly or through a parent class). Interface `extends` is a third, resolved by
/// [`interface_extends`]. Missing the `implements` edge makes a call through an interface
/// receiver look like an undefined method even when a descendant supplies it.
fn descends_from(ctx: &LoweringContext<'_, '_>, type_name: &str, ancestor: &str) -> bool {
    let ancestor_key = crate::names::php_symbol_key(ancestor.trim_start_matches('\\'));
    let mut current = Some(type_name.trim_start_matches('\\'));
    let mut visited = std::collections::HashSet::new();
    while let Some(class_name) = current {
        if !visited.insert(class_name) {
            return false;
        }
        if crate::names::php_symbol_key(class_name) == ancestor_key {
            return true;
        }
        let Some(info) = ctx.classes.get(class_name) else {
            return false;
        };
        if info
            .interfaces
            .iter()
            .any(|implemented| interface_extends(ctx, implemented, &ancestor_key))
        {
            return true;
        }
        current = info
            .parent
            .as_deref()
            .map(|parent| parent.trim_start_matches('\\'));
    }
    false
}

/// Reports whether `interface_name` is `ancestor_key` or extends it transitively.
fn interface_extends(
    ctx: &LoweringContext<'_, '_>,
    interface_name: &str,
    ancestor_key: &str,
) -> bool {
    let interface_name = interface_name.trim_start_matches('\\');
    if crate::names::php_symbol_key(interface_name) == ancestor_key {
        return true;
    }
    let Some(info) = ctx.interfaces.get(interface_name) else {
        return false;
    };
    info.parents
        .iter()
        .any(|parent| interface_extends(ctx, parent, ancestor_key))
}

/// Reports whether a descendant of `ancestor` declares `__call`.
fn descendant_provides_call(ctx: &LoweringContext<'_, '_>, ancestor: &str) -> bool {
    cached_descendant_answer(ancestor, "__call", || {
        let ancestor = ancestor.trim_start_matches('\\');
        ctx.classes.iter().any(|(name, info)| {
            info.methods.contains_key("__call") && descends_from(ctx, name, ancestor)
        })
    })
}

/// Reports whether a descendant of `ancestor` supplies `method` with public visibility.
///
/// A public descendant method is a real dynamic-dispatch candidate; the backend's mixed
/// receiver path selects the runtime class' override (or raises PHP's abstract-method
/// error). Protected and private descendants are not callable from an outside scope, so they
/// must leave the call to `__call` or the undefined-method path.
fn descendant_provides_public_method(
    ctx: &LoweringContext<'_, '_>,
    ancestor: &str,
    method: &str,
) -> bool {
    cached_descendant_answer(ancestor, &format!("public:{method}"), || {
        let ancestor = ancestor.trim_start_matches('\\');
        let method_key = crate::names::php_symbol_key(method);
        ctx.classes.iter().any(|(name, info)| {
            info.methods.contains_key(&method_key)
                && info
                    .method_visibilities
                    .get(&method_key)
                    .is_none_or(|visibility| {
                        *visibility == crate::parser::ast::Visibility::Public
                    })
                && descends_from(ctx, name, ancestor)
        })
    })
}

/// Returns PHP's caller-scope suffix for an accessibility `Error`.
fn access_error_scope(ctx: &LoweringContext<'_, '_>) -> String {
    ctx.current_class
        .as_deref()
        .map(|class| format!("from scope {class}"))
        .unwrap_or_else(|| "from global scope".to_string())
}

/// Whether a method-call receiver is a reflector whose metadata the eval bridge may be the only
/// holder of: the same four classes codegen routes to the bridge
/// (`method_dispatch::reflection_class_runtime_metadata_method`), alone or as a union's arms.
fn receiver_is_runtime_metadata_reflector(ctx: &LoweringContext<'_, '_>, value: ValueId) -> bool {
    // A build without the interpreter has no bridge to hold a reflector's metadata: every reflector is built
    // from the module reflection table and answers its own methods.
    if crate::no_interpreter::is_enabled() {
        return false;
    }
    let is_reflector = |name: &str| {
        matches!(
            php_symbol_key(name.trim_start_matches('\\')).as_str(),
            "reflectionattribute" | "reflectionclass" | "reflectionobject" | "reflectionenum"
        )
    };
    match ctx.builder.value_php_type(value) {
        PhpType::Object(name) => is_reflector(&name),
        PhpType::Union(members) => {
            let mut any = false;
            for member in members {
                match member {
                    PhpType::Object(name) if is_reflector(&name) => any = true,
                    PhpType::Void | PhpType::False => {}
                    _ => return false,
                }
            }
            any
        }
        _ => false,
    }
}

/// The private helpers the table-reading reflector constructors call on `$this`
/// (`__fill_from_row`, `__decode`, `__fill_generic<slot>`): they run on the object being built, so
/// no bridge can hold its metadata and the call is a plain method call.
fn is_table_reflector_internal(method: &str) -> bool {
    method == "__fill_from_row" || method == "__decode" || method.starts_with("__fill_generic")
}

/// Lowers a method call on a receiver that is statically never an object as the `Error` php
/// raises for it, before evaluating an argument (`?->` short-circuits null only); the backend has
/// no dispatch for a scalar. Returns `None` for any other receiver.
pub(super) fn lower_method_call_on_scalar(
    ctx: &mut LoweringContext<'_, '_>,
    object: LoweredValue,
    method: &str,
    op: Op,
    expr: &Expr,
) -> Option<LoweredValue> {
    if !matches!(op, Op::MethodCall | Op::NullsafeMethodCall) {
        return None;
    }
    let given = match ctx.builder.value_php_type(object.value).codegen_repr() {
        PhpType::Str => "string",
        PhpType::Int => "int",
        PhpType::Float => "float",
        PhpType::Array(_) | PhpType::AssocArray { .. } => "array",
        _ => return None,
    };
    release_owning_receiver_temporary(ctx, object, expr.span);
    Some(crate::ir_lower::stmt::lower_throw_access_error_expr(
        ctx,
        &format!("Call to a member function {method}() on {given}"),
        expr.span,
    ))
}

/// Returns the catchable `Error` message recorded for a private/protected method call at
/// `expr` that PHP only rejects at runtime, or `None` when the call is accessible.
pub(super) fn recorded_method_access_message(
    ctx: &LoweringContext<'_, '_>,
    expr: &Expr,
    op: Op,
) -> Option<String> {
    if !matches!(op, Op::MethodCall | Op::NullsafeMethodCall) {
        return None;
    }
    ctx.throw_access_site(expr.span).and_then(|info| match &info.kind {
        ThrowAccessKind::PrivateMethod {
            visibility,
            class_name,
            method,
        } => Some(format!(
            "Call to {} method {}::{}() {}",
            visibility,
            class_name,
            method,
            access_error_scope(ctx)
        )),
        ThrowAccessKind::UndefinedHiddenMethod { class_name, method } => Some(format!(
            "Call to undefined method {}::{}()",
            class_name, method
        )),
        ThrowAccessKind::UndefinedMethod { message } => Some(message.clone()),
        _ => None,
    })
}

/// Returns the declaring descendant and PHP visibility word for a method that is not
/// callable from the current scope, when no public descendant provides it.
///
/// PHP reports `Call to private method Child::hook() from global scope` (or the protected
/// equivalent) instead of dispatching to an inaccessible descendant implementation.
fn descendant_hidden_method(
    ctx: &LoweringContext<'_, '_>,
    ancestor: &str,
    method: &str,
) -> Option<(String, &'static str)> {
    let ancestor = ancestor.trim_start_matches('\\');
    let method_key = crate::names::php_symbol_key(method);
    let mut candidates: Vec<_> = ctx.classes.iter()
        .filter(|(name, info)| {
            info.methods.contains_key(&method_key) && descends_from(ctx, name, ancestor)
        })
        .collect();
    // `ctx.classes` is a `HashMap`, whose iteration order is randomized per process. Sort so
    // two compiles of the same program name the same descendant when several declare the
    // hidden method.
    candidates.sort_by(|left, right| left.0.cmp(right.0));
    candidates.into_iter().find_map(|(name, info)| {
        match info.method_visibilities.get(&method_key) {
            Some(crate::parser::ast::Visibility::Private) => {
                Some((name.trim_start_matches('\\').to_string(), "private"))
            }
            Some(crate::parser::ast::Visibility::Protected)
                if !ctx.current_class.as_deref().is_some_and(|scope| {
                    descends_from(ctx, scope, ancestor) || descends_from(ctx, ancestor, scope)
                }) =>
            {
                Some((name.trim_start_matches('\\').to_string(), "protected"))
            }
            _ => None,
        }
    })
}

/// Maps `$ffi->new()`, `$ffi->type()`, and `$ffi->cast()` to their context-aware helpers.
///
/// The static `FFI::*` signatures cannot see the receiver's cdef context. Ordinary and
/// nullsafe calls share this mapping so `$ffi?->new()` resolves in the same context.
pub(super) fn ffi_instance_method_name<'a>(
    ctx: &LoweringContext<'_, '_>,
    receiver: crate::ir::ValueId,
    method: &'a str,
) -> &'a str {
    let receiver_ty = ctx.builder.value_php_type(receiver).codegen_repr();
    let ffi_receiver = match &receiver_ty {
        PhpType::Object(name) => name.trim_start_matches('\\').eq_ignore_ascii_case("FFI"),
        PhpType::Union(members) => members.iter().any(|member| {
            matches!(member, PhpType::Object(name)
                if name.trim_start_matches('\\').eq_ignore_ascii_case("FFI"))
        }),
        _ => false,
    };
    if !ffi_receiver {
        return method;
    }
    match php_symbol_key(method).as_str() {
        "new" => "__elephc_instance_new",
        "type" => "__elephc_instance_type",
        "cast" => "__elephc_instance_cast",
        _ => method,
    }
}

/// Lowers an object method call, narrowing its native result to the type the checker read off the
/// PHPDoc of the method it runs, if any (`Checker::doc_return_sites`).
pub(super) fn lower_method_call(
    ctx: &mut LoweringContext<'_, '_>,
    object: &Expr,
    method: &str,
    args: &[Expr],
    op: Op,
    expr: &Expr,
    allow_cdata_invoke: bool,
) -> LoweredValue {
    if op == Op::MethodCall {
        if let Some(value) = lower_doc_inline_call(ctx, args, expr) {
            return value;
        }
    }
    let call = lower_method_call_native(ctx, object, method, args, op, expr, allow_cdata_invoke);
    if op == Op::MethodCall {
        crate::ir_lower::gradual_coercions::narrow_doc_call_result(ctx, call, expr)
    } else {
        call
    }
}

/// Lowers a call the checker proved is its own argument (`Checker::doc_inline_sites`).
///
/// The node stays a call in the tree, so every context treats it as the value it is; only its
/// lowering changes: the argument is evaluated where the call was and its scalar value, a
/// snapshot by nature, is the result. No call, box or conversion remains.
pub(super) fn lower_doc_inline_call(
    ctx: &mut LoweringContext<'_, '_>,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    if ctx.doc_inline_sites.is_empty() || args.len() != 1 {
        return None;
    }
    let target = ctx
        .doc_inline_sites
        .get(&(ctx.loop_storage_scope.clone(), expr.span))
        .cloned()?;
    let value = lower_expr(ctx, &args[0]);
    let source = ctx.builder.value_php_type(value.value).codegen_repr();
    let value = if source == target.codegen_repr() {
        value
    } else {
        // A slot widened to a boxed `mixed` still holds exactly this scalar.
        crate::ir_lower::gradual_coercions::coerce_gradual_value_to_boundary(
            ctx,
            value,
            &target,
            Some(expr.span),
        )
    };
    // The value gets a slot of its own: a context that binds a reference or reads the variable
    // later (a by-reference parameter, `$x + $x++`) meets this temporary, never the variable,
    // exactly as it meets a call's result. A string literal is a fresh constant already.
    if !matches!(target, PhpType::Int | PhpType::Float) {
        return Some(value);
    }
    let temp = ctx.declare_hidden_temp(target.clone());
    ctx.store_local(&temp, value, target, Some(expr.span));
    Some(ctx.load_local(&temp, Some(expr.span)))
}

/// Lowers an object method call with the result its signature gives.
fn lower_method_call_native(
    ctx: &mut LoweringContext<'_, '_>,
    object: &Expr,
    method: &str,
    args: &[Expr],
    op: Op,
    expr: &Expr,
    allow_cdata_invoke: bool,
) -> LoweredValue {
    // A statically-decided private/protected method access from an inaccessible
    // scope raises a catchable `Error` in PHP rather than a compile-time error,
    // but the receiver expression must still be evaluated first.
    let throw_access_message = recorded_method_access_message(ctx, expr, op);
    // A call through a resolved callable value asks for unrecorded scalar checks; the
    // receiver's own calls (`[new P($x), "m"]`) must not consume that request.
    let unrecorded_scalar_guards = std::mem::take(&mut ctx.scalar_guards_unrecorded);
    let object_expr = object;
    let mut object = lower_member_receiver(ctx, object_expr, expr);
    // `$ffi->new(...)` selects the type in the receiver's own cdef context, which the
    // static `FFI::new` signature cannot express; the prelude exposes that form as an
    // instance helper with the same signature. Resolve it before magic-method dispatch so
    // `FFI::__call` does not swallow the call.
    let method = ffi_instance_method_name(ctx, object.value, method);
    // PHP dispatches an instance method on the RUNTIME class. A method missing from the static
    // receiver but supplied by a no-interpreter descendant (or a descendant `__call`) must route
    // through dynamic dispatch instead of the recorded undefined-method error: the checker can
    // only judge the declared receiver type, while lowering sees the whole class set.
    let statically_missing = matches!(op, Op::MethodCall | Op::NullsafeMethodCall)
        && method_signature(ctx, object.value, method).is_none();
    let descendant_public_method = statically_missing
        && singular_object_class(&ctx.builder.value_php_type(object.value))
            .is_some_and(|(class_name, _)| {
                descendant_provides_public_method(
                    ctx,
                    class_name.trim_start_matches('\\'),
                    method,
                )
            });
    // A descendant `__call` is the only callable candidate when no public descendant method
    // exists. Synthesizing its argument array here preserves named/spread order; the runtime
    // receiver is boxed so the hook is selected on the actual class.
    let descendant_magic_call = if statically_missing && !descendant_public_method {
        synthesized_magic_call_args(ctx, object.value, method, args, expr.span)
    } else {
        None
    };
    let descendant_hidden_method = if statically_missing
        && !descendant_public_method
        && descendant_magic_call.is_none()
    {
        singular_object_class(&ctx.builder.value_php_type(object.value)).and_then(
            |(class_name, _)| {
                descendant_hidden_method(
                    ctx,
                    class_name.trim_start_matches('\\'),
                    method,
                )
            },
        )
    } else {
        None
    };
    let descendant_dispatch = descendant_public_method || descendant_magic_call.is_some();
    // PHP checks method visibility before it decides whether the call is instance or
    // static, so a recorded private/protected access must throw before the static-only
    // reroute below can run the method.
    if let Some(message) = throw_access_message.as_ref() {
        if !descendant_dispatch {
            release_owning_receiver_temporary(ctx, object, expr.span);
            return crate::ir_lower::stmt::lower_throw_access_error_expr(ctx, message, expr.span);
        }
    }
    if !allow_cdata_invoke {
        let guard = super::nullable_method_calls::reject_ffi_cdata_method_call(ctx, object, op, expr);
        if let Some(value) = guard {
            return value;
        }
    }
    // A `mixed`/union receiver may hold CData at runtime; php-src raises its method-call
    // Error before arguments run, while an ordinary object keeps the normal dispatch. The
    // runtime class check runs on the already evaluated receiver.
    if !allow_cdata_invoke
        && crate::strict_php::current_source_mode() != crate::source::SourceMode::Internal
        && super::callable_probes::may_hold_ffi_cdata_lowered(ctx, object_expr, object.value)
        && ctx.classes.contains_key("FFI\\CData")
    {
        return super::nullable_method_calls::lower_guarded_cdata_method_call(
            ctx, object, method, args, op, expr,
        );
    }
    // PHP permits `$object->staticMethod()` and resolves the static method from the
    // object's class. The checker accepts that shape alongside the instance table; here
    // the receiver is evaluated for its side effects, then the call is emitted through the
    // static-method path so codegen never passes the object as `$this`.
    if op == Op::MethodCall {
        ctx.scalar_guards_unrecorded = unrecorded_scalar_guards;
        let rerouted = try_static_only_method_through_receiver(ctx, object, method, args, expr);
        ctx.scalar_guards_unrecorded = false;
        if let Some(result) = rerouted {
            return result;
        }
    }
    // These reflection methods initialize the reflected class (deferred default errors and
    // property-default deprecations), like php-src does.
    if op == Op::MethodCall && args.is_empty()
        && matches!(php_symbol_key(method).as_str(),
            "getdefaultproperties" | "getstaticproperties" | "newinstancewithoutconstructor")
        && crate::ir_lower::class_scans::any_initialization_effect(ctx)
    {
        if is_reflection_class_construction_receiver(ctx, object.value) {
            let owns_receiver = ctx.value_is_owning_temporary(object)
                && !ctx.value_is_owned_unboxed_local_load(object.value);
            if owns_receiver {
                ctx.begin_argument_guard_scope();
                ctx.guard_call_argument(object, 0, expr.span);
                ctx.end_argument_guard_scope();
            }
            // Inspect metadata without consuming an inline reflector needed by the real call.
            let borrowed = ctx.emit_value(Op::Borrow, vec![object.value], None,
                ctx.builder.value_php_type(object.value).clone(), Op::Borrow.default_effects(),
                Some(expr.span));
            let name = lower_property_get_from_value(ctx, borrowed, "__name", Op::PropGet, expr);
            crate::ir_lower::property_default_errors::for_dynamic_class(ctx, name, expr.span);
            if php_symbol_key(method) == "getdefaultproperties" {
                crate::ir_lower::property_default_errors::for_reflection_default_properties(
                    ctx, name, expr.span,
                );
            }
            if owns_receiver { ctx.unguard_call_argument(object.value, expr.span); }
        }
    }
    // A reflector's members can live only in the eval bridge: one built from a RUNTIME class name
    // is materialized there with no member arrays of its own. Codegen routes such calls to the
    // bridge only in a function that owns an eval context, so a reflector handed to another
    // function -- symfony/routing's `AttributeClassLoader` passes its `ReflectionClass` around --
    // listed no methods at all there. The function that CALLS the reflector needs the context as
    // much as the one that built it.
    if op == Op::MethodCall && !is_table_reflector_internal(method) && receiver_is_runtime_metadata_reflector(ctx, object.value) {
        ctx.declare_eval_context_local();
    }
    // Before the null test, which reads an int's zero payload as the null sentinel.
    if let Some(error) = lower_method_call_on_scalar(ctx, object, method, op, expr) {
        return error;
    }
    if op == Op::MethodCall && value_is_definitely_null(ctx, object.value) {
        let null_value = lower_null(ctx, expr);
        terminate_method_call_on_null(ctx, method, expr.span);
        return null_value;
    }
    // An unknown receiver whose class has `__call()` but not this method is not on the dispatch
    // ladder; see `magic_call_fallback`.
    if op == Op::MethodCall {
        if let Some(call) = super::magic_call_fallback::lower_magic_call_fallback(
            ctx, object_expr, object, method, args, expr,
        ) {
            return call;
        }
    }
    if op == Op::MethodCall {
        if let Some(value) =
            lower_reflection_function_invoke_call(ctx, Some(object_expr), method, args, expr)
        {
            release_owning_receiver_temporary(ctx, object, expr.span);
            return value;
        }
        if let Some(value) =
            lower_reflection_method_invoke_call(ctx, Some(object_expr), method, args, expr)
        {
            release_owning_receiver_temporary(ctx, object, expr.span);
            return value;
        }
    }
    if op == Op::MethodCall
        && (value_is_nullable(ctx, object.value)
            || value_may_be_false(ctx, object.value)
            || value_may_carry_container_miss(ctx, object.value))
    {
        return lower_nullable_regular_method_call(ctx, object, method, args, expr);
    }
    if op == Op::MethodCall
        && is_reflection_class_new_instance_call(ctx, object.value, method)
        && reflection_class_new_instance_forwards_statically(ctx, Some(object_expr), args)
    {
        return lower_reflection_class_new_instance(ctx, Some(object_expr), object, args, expr);
    }
    if op == Op::MethodCall
        && is_reflection_class_new_instance_args_call(ctx, object.value, method)
        && reflection_class_new_instance_args_forward_statically(ctx, Some(object_expr), args)
    {
        return lower_reflection_class_new_instance_args(
            ctx,
            Some(object_expr),
            object,
            args,
            expr,
        );
    }
    if op == Op::MethodCall
        && is_reflection_class_new_instance_without_constructor_call(ctx, object.value, method)
    {
        return lower_reflection_class_new_instance_without_constructor(ctx, Some(object_expr), object, args, expr);
    }
    // Both answers come from compile-time metadata, so the receiver is never read; a temporary
    // one (`(new ReflectionClass(X::class))->getMethods()`) is still released, or its whole
    // member graph outlives the call. A static-property access to an undeclared name ends the
    // block with php's throw, and nothing may follow a terminator.
    if op == Op::MethodCall {
        if let Some(value) = lower_reflection_class_static_property_value_call(
            ctx,
            Some(object_expr),
            method,
            args,
            expr,
        ) {
            if !ctx.builder.insertion_block_is_terminated() {
                release_owning_receiver_temporary(ctx, object, expr.span);
            }
            return value;
        }
    }
    if op == Op::MethodCall {
        if let Some(value) =
            lower_reflection_class_member_list_call(ctx, Some(object_expr), method, args, expr)
        {
            if !ctx.builder.insertion_block_is_terminated() {
                release_owning_receiver_temporary(ctx, object, expr.span);
            }
            return value;
        }
    }
    if op == Op::MethodCall && reflection_property_reflected_target(ctx, object_expr).is_some() {
        // Specialized property calls still evaluate a reflector receiver. Keep its
        // independent owner through argument/guard throws and retire it on success.
        if ctx.value_is_owned_unboxed_local_load(object.value) {
            let source = object;
            object = crate::ir_lower::ownership::acquire_lifetime_pin_if_refcounted(ctx, source, Some(expr.span));
            crate::ir_lower::ownership::release_if_owned(ctx, source, Some(expr.span));
        }
        let pins = pin_in_flight_owners(ctx, &[object.value], expr.span);
        let result = lower_reflection_property_value_call(ctx, Some(object_expr), object, method, args, expr);
        unpin_in_flight_owners(ctx, pins, expr.span);
        if let Some(value) = result {
            return stabilize_borrowed_result_and_release_receiver(ctx, object, value, expr.span);
        }
    }
    // A declared `callable` keeps its PHP value in a boxed cell. `__invoke` needs its
    // descriptor; the Closure methods apply only when the value is a Closure.
    if ctx.builder.value_php_type(object.value) == PhpType::DeclaredCallable {
        let method_key = php_symbol_key(method);
        if method_key == "__invoke" {
            object = super::declared_callables::normalize_declared_callable(ctx, object, expr.span);
        } else if matches!(method_key.as_str(), "bindto" | "call") {
            return super::declared_callables::lower_declared_callable_closure_method(
                ctx, object, method, args, expr,
            );
        }
    }
    if matches!(
        ctx.builder.value_php_type(object.value).codegen_repr(),
        PhpType::Callable
    ) {
        // `$f->__invoke($x)` is `$f($x)`. There is no instance dispatch for a callable receiver,
        // so it goes through the call path the short spelling uses.
        if php_symbol_key(method) == "__invoke" {
            return lower_expr_call_from_value(ctx, object, args, expr);
        }
        if let Some(result) =
            lower_closure_bind_method(ctx, object_expr, &object, method, args, expr)
        {
            return result;
        }
    }
    if let Some(call) = enum_interface_calls::lower_enum_interface_call(ctx, object, method, args, op, expr) {
        return call;
    }
    if let Some(synthesized) = descendant_magic_call {
        // Only a descendant declares `__call`: forward the original name and arguments as
        // PHP does, through the runtime class's magic method.
        let boxed = ctx.box_value_as_mixed(object, PhpType::Mixed, Some(expr.span));
        return super::nullable_method_calls::lower_method_call_with_receiver_direct(
            ctx,
            boxed,
            "__call",
            &synthesized,
            op,
            expr,
        );
    }
    if let Some((class_name, visibility)) = descendant_hidden_method {
        // PHP evaluates the receiver and every argument before reporting the inaccessible
        // method, so release the argument temporaries and the receiver before throwing.
        let result_type = method_call_result_type(ctx, object.value, method, op, expr);
        let arg_values = lower_args_with_signature(ctx, None, args);
        release_owned_call_arg_temporaries(
            ctx,
            &arg_values,
            None,
            &ReturnArgAlias::None,
            expr.span,
        );
        release_owning_receiver_temporary(ctx, object, expr.span);
        let message = format!(
            "Call to {visibility} method {class_name}::{method}() {}",
            access_error_scope(ctx)
        );
        return crate::ir_lower::stmt::lower_throw_access_error_expr_as(
            ctx,
            &message,
            expr.span,
            result_type,
        );
    }
    if let Some(call) = selected_native_methods::lower(ctx, object, method, args, op, expr) {
        return call;
    }
    if let Some(call) = magic_method_calls::lower(ctx, object, method, args, op, expr) {
        return call;
    }
    let dispatch_method = method;
    let result_type = method_call_result_type(ctx, object.value, dispatch_method, op, expr);
    let sig = super::method_metadata::boxed_receiver_source_signature(
        ctx,
        object.value,
        method_call_argument_signature(ctx, object_expr, object.value, dispatch_method),
    );
    // An override wider than the signature this site is typed against needs its defaults padded;
    // see `override_arity`.
    if op == Op::MethodCall && dispatch_method == method {
        if let Some(call) =
            lower_wider_override_dispatch(ctx, object, method, args, sig.as_ref(), expr, false)
        {
            return call;
        }
    }
    // A receiver typed only `object` may be an instance of ANY class with this method, including
    // one the interpreter declared, so the signature found for it is one candidate's and cannot
    // place named arguments: `function f(object $o) { $o->m(b: 1); }` bound `b` by whichever
    // compiled class happened to declare `m`. The boxed-receiver path hands the names to the
    // runtime as `call_user_func_array` keys, which is php's own rule.
    if op == Op::MethodCall
        && dispatch_method == method
        && crate::types::call_args::has_named_args(args)
    {
        if let Some(call) = lower_boxed_receiver_variadic_method_call(ctx, object, method, args, expr)
        {
            return call;
        }
    }
    if let Some(call) = lower_runtime_spread_method_call(
        ctx,
        object,
        dispatch_method,
        args,
        sig.as_ref(),
        result_type.clone(),
        expr,
    ) {
        return call;
    }
    // An omitted BY-REFERENCE parameter still needs a cell to be written through; see
    // `pad_omitted_by_ref_args`. Done before the ref-place rewrite so the padded place goes
    // through the same machinery a supplied one does.
    let padded_args;
    // A by-reference shape borrowed for a `mixed` receiver describes SOME candidate, not the
    // callee; inventing cells for the parameters it omits would hand them to the wrong class.
    let borrowed_shape =
        sig.is_some() && method_signature(ctx, object.value, dispatch_method).is_none();
    let args = match sig
        .as_ref()
        .filter(|_| !borrowed_shape)
        .and_then(|signature| pad_omitted_by_ref_args(ctx, dispatch_method, signature, args))
    {
        Some(padded) => {
            padded_args = padded;
            padded_args.as_slice()
        }
        None => args,
    };
    // php refuses a `__call` that takes its arguments by reference: nothing to promote or bind.
    if !dispatch_method.eq_ignore_ascii_case("__call") {
        promote_eval_bridge_method_argument_locals(ctx, object.value, sig.as_ref(), args);
    }
    promote_pdo_binding_ref_argument(ctx, object.value, dispatch_method, args);
    // A by-reference-returning method transfers a lease that must outlive this caller's
    // argument and receiver cleanup, so its staging is published before the arguments.
    let reference_staging = begin_reference_return_call(ctx, sig.as_ref(), expr.span);
    // An ordinary owned result needs the same protection: retiring the argument roots, the
    // evaluation intermediates and an owning receiver all run PHP destructors that can throw,
    // and the result is only an SSA temporary until this staging holds it. Both the result type
    // and the alias summary are resolved from the receiver and the method alone, so they are
    // available here, before any argument expression runs.
    let return_alias = method_return_arg_alias(ctx, object.value, dispatch_method);
    let result_staging = prepublish_user_call_result(
        ctx, sig.as_ref(), &return_alias, &result_type, expr.span,
    );
    // A nullable receiver (`?C`, as `C::parse()` returns) still names `C` in the scalar
    // parameter guard's `TypeError`, as PHP does.
    let receiver_class =
        crate::types::checker::single_object_class_name(&ctx.builder.value_php_type(object.value));
    // A concrete local load may later unbox physical Mixed storage after eval widens
    // its slot. Acquiring a root is safe for both borrowed and independently owned loads.
    let (object, receiver_owner) = root_method_receiver(ctx, object, expr.span);
    emit_native_factory_method_lookup(ctx, object, method, expr.span);
    let mut operands = vec![object.value];
    let call_description = receiver_class
        .map(|class_name| super::scalar_param_guards::method_guard_description(ctx, &class_name, dispatch_method, false))
        .unwrap_or_else(|| dispatch_method.to_string());
    // The preparation checks a `mixed` variable bound to a scalar by-reference parameter, and
    // its `TypeError` names the callee.
    let prepare_description = ctx.call_description.replace(call_description.clone());
    let prepared = sig
        .as_ref()
        .and_then(|signature| ref_place_args::prepare_ref_place_args(ctx, signature, args));
    ctx.call_description = prepare_description;
    let call_args = prepared
        .as_ref()
        .map(|(call_args, _)| call_args.as_slice())
        .unwrap_or(args);
    let reference_property_guard_mark = ctx.reference_property_guards.len();
    begin_call_argument_evaluation(ctx);
    ctx.call_argument_evaluation_scopes
        .last_mut()
        .expect("call argument scope")
        .live_property_reference_arguments = !args.iter().any(is_spread_arg);
    let previous_description = ctx.call_description.replace(call_description);
    // The typed-property by-reference rewrite runs on what the place-argument preparation left:
    // a place that preparation already staged through a temporary is no longer a property.
    let previous_call_site = ctx.call_site_span.replace(expr.span);
    let ref_place_rewrite = sig.as_ref().and_then(|signature| {
        super::ref_place_args::rewrite_typed_property_ref_args(ctx, signature, call_args)
    });
    let call_args = ref_place_rewrite
        .as_ref()
        .map_or(call_args, |rewrite| rewrite.args.as_slice());
    ctx.scalar_guards_unrecorded = unrecorded_scalar_guards;
    let arg_values = lower_user_args_with_signature(ctx, sig.as_ref(), call_args);
    ctx.scalar_guards_unrecorded = false;
    ctx.call_description = previous_description;
    ctx.call_site_span = previous_call_site;
    // php-src initializes the reflected class once the arguments are evaluated, whether the
    // static property exists or not.
    if op == Op::MethodCall
        && matches!(php_symbol_key(dispatch_method).as_str(), "getstaticpropertyvalue" | "setstaticpropertyvalue")
    {
        initialize_reflected_class_from_receiver(ctx, object, expr);
    }
    let mut arg_values = arg_values;
    if method_is_fiber_start(ctx, object.value, dispatch_method) {
        for argument in &mut arg_values {
            let omitted = ctx.builder.value_defining_instruction(*argument).is_some_and(|inst| {
                inst.op == Op::ConstNull && inst.span.is_some_and(|span| span.line == 0 && span.col == 0)
            });
            if omitted { continue; }
            // The native start buffer borrows Mixed cells. Publish boxing in EIR
            // so ordinary argument cleanup owns it on return, suspension and throw.
            let value = lowered_value_from_id(ctx, *argument);
            let boxed = coerce_value_for_temp(ctx, value, &PhpType::Mixed, expr.span);
            *argument = root_evaluated_call_argument(ctx, boxed, expr.span).value;
        }
    }
    let evaluation_intermediates = finish_call_argument_evaluation(ctx, &mut arg_values);
    let roots = root_user_call_operands(
        ctx,
        &mut arg_values,
        sig.as_ref(),
        &return_alias,
        &result_type,
        expr.span,
    );
    operands.extend(arg_values.iter().copied());
    super::object_construction::publish_constructor_call_strictness(
        ctx,
        dispatch_method,
        expr.span,
    );
    let data = ctx.intern_string(dispatch_method);
    let call = ctx.emit_value(
        op,
        operands,
        Some(Immediate::Data(data)),
        result_type,
        op.default_effects(),
        Some(expr.span),
    );
    ctx.invalidate_callable_ref_argument_locals(sig.as_ref(), &arg_values);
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
        &arg_values,
        Some(call.value),
        &return_alias,
        sig.as_ref(),
        &roots,
        expr.span,
    );
    retire_call_argument_intermediates(ctx, &evaluation_intermediates);
    if let Some(rewrite) = ref_place_rewrite {
        super::ref_place_args::finish_ref_place_rewrite(ctx, rewrite, expr.span);
    }
    if let Some((_, plans)) = prepared {
        ref_place_args::write_back_ref_place_args(ctx, plans);
    }
    if let Some(owner) = receiver_owner {
        retire_owned_call_operand(ctx, owner, expr.span);
    } else {
        release_owning_receiver_temporary(ctx, object, expr.span);
    }
    let call = take_prepublished_call_result(ctx, result_staging, call, expr.span);
    finish_reference_return_value(ctx, call, reference_staging, expr.span)
}

/// Promotes local arguments that an eval-backed mixed receiver may later mutate by reference.
pub(super) fn promote_eval_bridge_method_argument_locals(
    ctx: &mut LoweringContext<'_, '_>,
    object: ValueId,
    signature: Option<&FunctionSig>,
    args: &[Expr],
) {
    if !dynamic_method_receiver_needs_mixed_fallback(&ctx.builder.value_php_type(object)) {
        return;
    }
    // A no-argument call still needs the per-request eval context: its receiver can be an
    // eval-owned object or an AOT class outside the statically emitted candidate set. Without
    // it, codegen has no generic fallback and turns a live object into a misleading null-method
    // fatal. Web handlers retain one context for the request, so this remains generic and does
    // not depend on any framework or package layout.
    // Only a program that can load PHP at run time (an `eval()`, an unexpanded include, or class
    // files handed to the runtime autoloader) can meet such a receiver; in a closed program every
    // class is in the candidate ladder, so a call that matches none is php's own "undefined
    // method" error and no interpreter has to be linked for it.
    if ctx.web && ctx.program_loads_code_at_run_time() {
        ctx.declare_eval_context_local();
    }
    if !plain_positional_call_args(args) {
        return;
    }
    // The ordering comparator calls `format("u")` on a `mixed` pair it has just proved to be
    // `DateTimeInterface` objects: compiled built-ins whose methods take no by-reference
    // argument, so there is nothing for an eval context to bind. Declaring one linked the
    // interpreter into every program that merely contains an `eval()`.
    if ctx.owner_name() == crate::ir_lower::function::ORDER_COMPARE_FUNCTION {
        return;
    }
    let bridge_args = match signature {
        Some(signature) => signature
            .ref_params
            .iter()
            .copied()
            .enumerate()
            .filter_map(|(index, is_ref)| is_ref.then(|| args.get(index)).flatten())
            .collect::<Vec<_>>(),
        None => args.iter().collect(),
    };
    if bridge_args.is_empty() {
        return;
    }
    // The context belongs to the interpreter's by-reference binding; a build without the interpreter links
    // none, so the arguments are promoted (below) without one.
    //
    // Only a program that can load PHP at run time (an `eval()`, an unexpanded include, class
    // files handed to the runtime autoloader) has an interpreter-owned callee to bind: in any
    // other, every class is compiled and a call on a `mixed` receiver reaches by-reference
    // parameters only through the signatures lowering already read. Declaring the context for
    // every such call linked the interpreter into any program holding the WeakMap prelude
    // (`WeakMap::__elephc_retire` calls `__elephc_forget($__id)` on a `mixed` receiver).
    if !crate::no_interpreter::is_enabled() && ctx.program_loads_code_at_run_time() {
        ctx.declare_eval_context_local();
    }
    for argument in bridge_args {
        if let ExprKind::Variable(name) = &argument.kind {
            // A compiler temporary (`__eir_tmpN`, `__eir_place0#gen`) is no PHP variable the
            // interpreter can bind: its slot keeps the type its owner gave it. Retyping the
            // hidden name of `--$object->{$name}` to mixed handed `dynamic_prop_set` a mixed name.
            if name.starts_with("__eir_") || crate::names::is_generated_local_name(name) {
                continue;
            }
            // A reference-bound name's representation is its CELL's, which this body does not
            // own: a by-reference parameter's cell is the caller's slot. Retyping `int &$cursor`
            // to `mixed` read the caller's raw int as a box pointer from here on, and the next
            // `++$cursor` stored a heap address into it -- Symfony's YAML lexer failed on every
            // quoted string through `isset($this->currentLine[$cursor])`, whose `ArrayAccess`
            // arm is such a call.
            if ctx.is_ref_bound_local(name)
                && ctx.ref_cell_capture_storage_type(name).codegen_repr() != PhpType::Mixed
            {
                continue;
            }
            ctx.set_local_type(name, PhpType::Mixed);
        }
    }
}

/// Routes a method call with a spread that cannot use a fixed ABI through the
/// callable descriptor ABI.
///
/// A known signature with one trailing indexed spread can materialize its visible
/// parameters directly. Every other spread, including a concrete method that is
/// absent from an interface's static signature, must preserve its runtime keys so
/// the shared invoker can apply PHP positional/named argument rules before
/// selecting the method wrapper.
pub(super) fn lower_runtime_spread_method_call(
    ctx: &mut LoweringContext<'_, '_>,
    object: LoweredValue,
    method: &str,
    args: &[Expr],
    signature: Option<&FunctionSig>,
    result_type: PhpType,
    expr: &Expr,
) -> Option<LoweredValue> {
    if !args.iter().any(is_spread_arg) {
        return None;
    }
    // A by-reference parameter must bind to the unpacked element itself, which only the
    // descriptor invoker does (per parameter, from the reference marker the unpack keeps).
    let spreads_into_reference = signature
        .is_some_and(|sig| crate::types::call_args::spread_reaches_by_ref_suffix(sig, args));
    if signature.is_some() && !spreads_into_reference
        && has_statically_indexed_trailing_method_spread(ctx, args)
    {
        return None;
    }
    // A method no class overrides binds every receiver's arguments through the one signature the
    // call site knows, so the call binds in place like a function call's and a refused argument
    // names the call site (`, called in FILE on line N`), which the shared invoker cannot.
    if signature.is_some_and(|sig| !sig.params.is_empty()) && !spreads_into_reference {
        if let Some(class_name) =
            crate::types::checker::single_object_class_name(&ctx.builder.value_php_type(object.value))
        {
            let description =
                super::scalar_param_guards::method_guard_description(ctx, &class_name, method, false);
            if super::scalar_param_guards::method_binds_exactly(ctx, &description) {
                return None;
            }
        }
    }
    // `Fiber::start()` has no emitted method body to build a descriptor over: its callback-shaped
    // signature (see `ir_lower::fibers`) places named and spread arguments statically instead.
    if signature.is_some() && method_is_fiber_start(ctx, object.value, method) {
        return None;
    }
    let data = ctx.intern_string(&format!("object::{}", method));
    let descriptor = ctx.emit_value(
        Op::FirstClassCallableNew,
        vec![object.value],
        Some(Immediate::ProfiledData {
            data,
            strict_php: crate::strict_php::is_enabled(),
        }),
        PhpType::Callable,
        Op::FirstClassCallableNew.default_effects(),
        Some(expr.span),
    );
    // The descriptor is rooted before the arguments are evaluated, so a throwing argument
    // cannot strand it.
    let descriptor = super::descriptor_invoke::root_descriptor_callback(
        ctx,
        descriptor,
        result_type,
        expr.span,
    );
    let arg_container = if spreads_into_reference {
        // The signature decides which unpacked elements become references to their source slot.
        let outer = std::mem::replace(&mut ctx.direct_by_ref_unpack, true);
        let container =
            super::descriptor_args::lower_named_descriptor_invoker_arg_container(
                ctx, args, signature, true, expr.span,
            );
        ctx.direct_by_ref_unpack = outer;
        container
    } else {
        lower_untyped_descriptor_invoker_arg_container(ctx, args, expr.span)
    };
    Some(emit_callable_descriptor_invoke(ctx, descriptor, arg_container, false, expr.span))
}

/// Returns whether a fixed method signature can materialize one trailing
/// spread directly without discarding runtime named-argument keys.
fn has_statically_indexed_trailing_method_spread(
    ctx: &LoweringContext<'_, '_>,
    args: &[Expr],
) -> bool {
    let Some(spread_idx) = single_trailing_indexed_spread_arg(ctx, args) else {
        return false;
    };
    let ExprKind::Spread(inner) = &args[spread_idx].kind else {
        return false;
    };
    matches!(
        indexed_spread_source_type(ctx, inner),
        Some(PhpType::Array(_))
    )
}

/// Resolves a static-only method invoked through an object receiver.
///
/// PHP permits `$object->staticMethod()`. The object expression is still evaluated by the caller,
/// but dispatch ignores its value and uses the receiver's class exactly like `Class::method()`.
/// An ordinary instance method with the same name always wins.
pub(super) fn object_static_method_receiver(
    ctx: &LoweringContext<'_, '_>,
    object: crate::ir::ValueId,
    method: &str,
) -> Option<StaticReceiver> {
    let object_ty = ctx.builder.value_php_type(object);
    let (class_name, _) = singular_object_class(&object_ty)?;
    static_only_object_method_receiver(ctx, class_name, method)
}

/// Resolves static-syntax object calls whose receiver type names one concrete class.
///
/// The parser represents `$object::method()` as an internal callable-array invocation, so this
/// helper recovers the known static target before that dynamic path discards static methods.
pub(super) fn object_static_method_receiver_for_expr(
    ctx: &LoweringContext<'_, '_>,
    object: &Expr,
    method: &str,
) -> Option<StaticReceiver> {
    let class_name = instance_callable_object_class(ctx, object)?;
    static_only_object_method_receiver(ctx, &class_name, method)
}

/// Resolves a static-only method without shadowing a same-named instance method.
fn static_only_object_method_receiver(
    ctx: &LoweringContext<'_, '_>,
    class_name: &str,
    method: &str,
) -> Option<StaticReceiver> {
    let normalized = class_name.trim_start_matches('\\');
    let method_key = php_symbol_key(method);
    let class_info = ctx.classes.get(normalized)?;
    if class_info.methods.contains_key(&method_key) {
        return None;
    }
    let receiver = StaticReceiver::Named(Name::from(normalized.to_string()));
    static_method_implementation_signature(ctx, &receiver, method)?;
    Some(receiver)
}

/// Native factories can create abstract wrappers, whose method error precedes argument effects.
pub(super) fn emit_native_factory_method_lookup(
    ctx: &mut LoweringContext<'_, '_>, object: LoweredValue, method: &str, span: Span,
) {
    if !ctx.classes.contains_key("SimpleXMLElement") { return; }
    let key = php_symbol_key(method);
    let receiver_type = ctx.builder.value_php_type(object.value);
    if let Some((class, _)) = singular_object_class(&receiver_type) {
        if ctx.classes.get(class.trim_start_matches('\\'))
            .is_some_and(|info| info.method_impl_classes.contains_key(&key)) { return; }
    }
    let data = ctx.intern_string(method);
    ctx.emit_void(Op::MethodLookup, vec![object.value], Some(Immediate::Data(data)),
        Op::MethodLookup.default_effects(), Some(span));
}

/// Returns whether a receiver type carries PHP's `false` failure sentinel.
///
/// Inspect the semantic type, not `codegen_repr()`: a union lowers to `Mixed`, so reading the
/// representation here made every `Object|false` factory return look false-free and sent it
/// through the direct dispatcher's "on null" fatal.
fn value_may_be_false(ctx: &LoweringContext<'_, '_>, value: crate::ir::ValueId) -> bool {
    match ctx.builder.value_php_type(value) {
        PhpType::False => true,
        PhpType::Union(members) => members.contains(&PhpType::False),
        _ => false,
    }
}

/// Returns the single object class of a receiver, allowing `false`/`null` failure branches.
fn method_receiver_single_class(ty: &PhpType) -> Option<&str> {
    match ty {
        PhpType::Object(name) => Some(name.as_str()),
        PhpType::Union(members) => {
            let mut found: Option<&str> = None;
            for member in members {
                match member {
                    PhpType::Object(name) => {
                        if found.is_some_and(|existing| existing != name.as_str()) {
                            return None;
                        }
                        found = Some(name.as_str());
                    }
                    PhpType::Void | PhpType::False => {}
                    _ => return None,
                }
            }
            found
        }
        _ => None,
    }
}

/// Returns the receiver's class when `method` exists only in its static method table.
///
/// The checker accepts `$object->staticMethod()` because PHP resolves it statically; this
/// predicate is the lowering-side half of that rule. A class that declares an instance
/// method of the same name keeps ordinary instance dispatch.
pub(super) fn static_only_method_class(
    ctx: &LoweringContext<'_, '_>,
    object: crate::ir::ValueId,
    method: &str,
) -> Option<String> {
    let class_name = match ctx.builder.value_php_type(object).codegen_repr() {
        PhpType::Object(class_name) => class_name.trim_start_matches('\\').to_string(),
        _ => return None,
    };
    let key = php_symbol_key(method);
    let class_info = ctx.classes.get(class_name.as_str())?;
    if class_info.methods.contains_key(&key) {
        return None;
    }
    class_info.static_methods.contains_key(&key).then_some(class_name)
}

/// Builds the static receiver naming `class_name` for a static call via an instance.
pub(super) fn static_receiver_for_class_name(class_name: &str) -> crate::parser::ast::StaticReceiver {
    use crate::parser::ast::StaticReceiver;
    let parts = class_name
        .trim_start_matches('\\')
        .split('\\')
        .map(str::to_string)
        .collect();
    StaticReceiver::Named(crate::names::Name::qualified(parts))
}

/// Returns the signature to use for method-call argument normalization.
pub(super) fn method_call_argument_signature(
    ctx: &LoweringContext<'_, '_>,
    object_expr: &Expr,
    object: crate::ir::ValueId,
    method: &str,
) -> Option<FunctionSig> {
    if method_is_fiber_start(ctx, object, method) {
        return crate::ir_lower::fibers::start_sig_for_expr(ctx, object_expr);
    }
    method_signature(ctx, object, method)
        .or_else(|| narrowed_receiver_argument_signature(ctx, object, method))
        .or_else(|| {
        matches!(
            ctx.builder.value_php_type(object).codegen_repr(),
            PhpType::Mixed | PhpType::Union(_)
        )
        .then(|| mixed_receiver_by_ref_signature(ctx, method))
        .flatten()
        })
}

/// Returns the signature that normalizes the arguments of a method the receiver's static class
/// does not declare: the checker accepted the call because it narrowed the receiver
/// (`if ($response instanceof Page) { $response->with($blocks) }`), and codegen dispatches it
/// on the runtime class as for a `mixed` receiver. Its arguments take the signature every
/// declaring class shares, as a `mixed` receiver's do, so an owned argument (`new Conn()`, a
/// retained property read) is released after the call; without one it was handed over raw and
/// never released. `None` for a class that routes the call through `__call`, or when the
/// declaring classes disagree.
fn narrowed_receiver_argument_signature(
    ctx: &LoweringContext<'_, '_>,
    object: crate::ir::ValueId,
    method: &str,
) -> Option<FunctionSig> {
    let object_ty = ctx.builder.value_php_type(object);
    // A factory-style `Object|false` receiver still has one object class after the success
    // branch. Accept it here so the call gets the callee signature and fills trailing
    // defaults; the call remains a dynamic dispatch that throws on the `false` branch.
    let class_name = method_receiver_single_class(&object_ty)?;
    let normalized = class_name.trim_start_matches('\\');
    if normalized.is_empty()
        || ctx.has_eval_barrier()
        || class_method_signature(ctx, normalized, &php_symbol_key("__call")).is_some()
    {
        return None;
    }
    if php_symbol_key(method) == "__construct" {
        class_method_signature(ctx, normalized, &php_symbol_key(method)).cloned()
    } else {
        common_dynamic_method_signature(ctx, &php_symbol_key(method))
    }
}

/// The by-reference shape every class declaring `method` agrees on, for a `mixed` receiver.
///
/// The checker already binds such arguments by reference (`mixed_receiver_by_ref_signature`), but
/// the call itself passed them BY VALUE: Symfony's `NativeSessionStorage::loadSession()` runs
/// `$bag->initialize($session[$key])` over a mixed list of bags, each `initialize(array &$a)`
/// binding a property to the element, and the session data written later never reached
/// `$_SESSION`. Candidates must agree, as in the checker; otherwise the call keeps by-value args.
///
/// Only the by-reference SHAPE is borrowed. The receiver may well be a class whose same-named
/// method takes no reference at all, so the candidate's parameter types are not this call's:
/// Symfony's `Translator::trans()` calls `$catalogue->get($id, $domain)` on a mixed catalogue,
/// the cache contracts' `get(string $key, callable $callback, ..., ?array &$metadata)` was the
/// candidate, and `$domain` was normalized as a callable ("Call to undefined function").
pub(super) fn mixed_receiver_by_ref_signature(
    ctx: &LoweringContext<'_, '_>,
    method: &str,
) -> Option<FunctionSig> {
    let key = php_symbol_key(method);
    let mut found: Option<&FunctionSig> = None;
    // Only the classes naming the method, in class-table order (so the first candidate is the
    // scan's): every call through a mixed receiver walked the whole class table.
    for class_name in super::method_metadata::classes_with_method(ctx, &key) {
        let Some(sig) = ctx.classes.get(class_name).and_then(|class_info| class_info.methods.get(&key)) else {
            continue;
        };
        if !sig.ref_params.iter().any(|by_ref| *by_ref) {
            continue;
        }
        match found {
            Some(previous) if previous.ref_params != sig.ref_params => return None,
            Some(_) => {}
            None => found = Some(sig),
        }
    }
    let mut shape = found?.clone();
    // The candidate's DEFAULTS are not this call's: the receiver may be any class declaring
    // `method`, and the lowering pads omitted trailing parameters from `defaults`. Twig's
    // `Environment::parse()` calls `$this->parser->parse($stream)` through an untyped property,
    // the polyfill `NumberFormatter::parse(string, int $type = 3, &$offset = null)` was the one
    // candidate with a reference, and `Twig\Parser::parse($stream, $test = null)` received `3`.
    // Omitted parameters are left to whichever callee the receiver turns out to be.
    shape.defaults.iter_mut().for_each(|default| *default = None);
    for (_, ty) in &mut shape.params {
        *ty = PhpType::Mixed;
    }
    shape.param_type_exprs.iter_mut().for_each(|expr| *expr = None);
    shape.declared_params.iter_mut().for_each(|declared| *declared = false);
    shape.return_type = PhpType::Mixed;
    shape.declared_return = false;
    Some(shape)
}

/// Returns true when a method call targets PHP's built-in `Fiber::start()`.
pub(super) fn method_is_fiber_start(
    ctx: &LoweringContext<'_, '_>,
    object: crate::ir::ValueId,
    method: &str,
) -> bool {
    if php_symbol_key(method) != "start" {
        return false;
    }
    let object_ty = ctx.builder.value_php_type(object);
    let Some((class_name, _)) = singular_object_class(&object_ty) else {
        return false;
    };
    php_symbol_key(class_name.trim_start_matches('\\')) == "fiber"
}

/// Unboxes a boxed `?C` receiver to `C` once the null branch has been taken away.
///
/// The call then lowers exactly as on a `C` receiver. Left boxed, it took the backend's nullable
/// path, which knows ordinary method bodies but none of the built-in classes' intrinsics:
/// `function g(): ?LogicException` then `g()->getMessage()` jumped to an empty vtable slot,
/// `?SplStack->top()` printed the stack, and `?Generator->current()` dispatched over every
/// `Iterator` and pulled in pcre2. The unbox takes its own reference, which the call releases
/// as it does any owning receiver; the caller still releases the box it was given.
fn narrow_non_null_receiver(
    ctx: &mut LoweringContext<'_, '_>,
    object: LoweredValue,
    span: Span,
) -> Option<LoweredValue> {
    let object_ty = ctx.builder.value_php_type(object.value);
    if !matches!(object_ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_)) {
        return None;
    }
    let (class_name, true) = singular_object_class(&object_ty)? else {
        return None;
    };
    let target = PhpType::Object(class_name.to_string());
    Some(ctx.emit_value(
        Op::MixedUnbox,
        vec![object.value],
        None,
        target,
        Op::MixedUnbox.default_effects(),
        Some(span),
    ))
}

/// Lowers `?Object->method()` calls so null receivers fatal before argument evaluation.
pub(super) fn lower_nullable_regular_method_call(
    ctx: &mut LoweringContext<'_, '_>,
    object: LoweredValue,
    method: &str,
    args: &[Expr],
    expr: &Expr,
) -> LoweredValue {
    let result_type = method_call_result_type(ctx, object.value, method, Op::MethodCall, expr);
    let temp_name = ctx.declare_owned_hidden_temp(result_type.clone());
    let fatal_block = ctx
        .builder
        .create_named_block("method.null.fatal", Vec::new());
    let call_block = ctx
        .builder
        .create_named_block("method.non_null.call", Vec::new());
    let merge = ctx
        .builder
        .create_named_block("method.nullable.merge", Vec::new());
    // `?Object` and `Object|false` factory returns both need an object-tag check. Truthiness
    // is wrong here: an empty SimpleXMLElement converts to false even though it is an object.
    let is_object = ctx.emit_value(
        Op::TypePredicate,
        vec![object.value],
        Some(Immediate::TypePredicate(crate::ir::PhpTypePredicate::Object)),
        PhpType::Bool,
        Op::TypePredicate.default_effects(),
        Some(expr.span),
    );
    ctx.builder.terminate(Terminator::CondBr {
        cond: is_object.value,
        then_target: call_block,
        then_args: Vec::new(),
        else_target: fatal_block,
        else_args: Vec::new(),
    });

    ctx.builder.position_at_end(fatal_block);
    // `?Object` only reaches null here, while `Object|false` factory returns carry false.
    // PHP names the actual value in the fatal, so split the two messages.
    let null_block = ctx
        .builder
        .create_named_block("method.null.fatal", Vec::new());
    let false_block = ctx
        .builder
        .create_named_block("method.false.fatal", Vec::new());
    let is_null = ctx.emit_value(
        Op::IsNull,
        vec![object.value],
        None,
        PhpType::Bool,
        Op::IsNull.default_effects(),
        Some(expr.span),
    );
    // A plain `mixed` receiver may hold any scalar, not only false: the dispatch below names the
    // run-time type (`on string`, `on int`) where this block could only say `false`.
    let non_null_target = if ctx.builder.value_php_type(object.value).codegen_repr() == PhpType::Mixed
        && !value_may_be_false(ctx, object.value)
    {
        call_block
    } else {
        false_block
    };
    ctx.builder.terminate(Terminator::CondBr {
        cond: is_null.value,
        then_target: null_block,
        then_args: Vec::new(),
        else_target: non_null_target,
        else_args: Vec::new(),
    });

    // The fatal throws a catchable Error: an owning receiver temporary (a Mixed property read)
    // is released first, or every caught `Call to a member function on int` leaks its box.
    ctx.builder.position_at_end(null_block);
    release_owning_receiver_temporary(ctx, object, expr.span);
    terminate_method_call_on_null(ctx, method, expr.span);

    ctx.builder.position_at_end(false_block);
    release_owning_receiver_temporary(ctx, object, expr.span);
    terminate_method_call_on_false(ctx, method, expr.span);

    ctx.builder.position_at_end(call_block);
    // Re-entering a constructor on an existing `Object|false` view must dispatch against
    // the concrete class so omitted defaults are filled and `__construct` mutates `$this`.
    // Other nullable/interface methods keep their existing Mixed dispatcher.
    let call = if php_symbol_key(method) == "__construct" {
        let call_object = match method_receiver_single_class(&ctx.builder.value_php_type(object.value)) {
            Some(class_name) => {
                let target = PhpType::Object(class_name.to_string());
                ctx.emit_owned_value(
                    Op::MixedUnbox,
                    vec![object.value],
                    None,
                    target.clone(),
                    Op::mixed_unbox_effects(&target),
                    Some(expr.span),
                )
            }
            None => object,
        };
        lower_method_call_with_receiver(ctx, call_object, method, args, Op::MethodCall, expr)
    } else if let Some(object_ty) =
        super::override_arity::nullable_receiver_ladder_type(ctx, object, method, args)
    {
        lower_call_on_unboxed_receiver(ctx, object, object_ty, method, args, expr)
    } else {
        match narrow_non_null_receiver(ctx, object, expr.span) {
            Some(narrowed) => {
                // The boxed receiver stays pure SSA until its release below; keep it reachable
                // from the unwinder while the call (and its arguments) can throw.
                let receiver_pins = pin_in_flight_owners(ctx, &[object.value], expr.span);
                let call = lower_method_call_with_receiver(
                    ctx,
                    narrowed,
                    method,
                    args,
                    Op::MethodCall,
                    expr,
                );
                unpin_in_flight_owners(ctx, receiver_pins, expr.span);
                release_owning_receiver_temporary(ctx, object, expr.span);
                call
            }
            None => {
                lower_method_call_with_receiver(ctx, object, method, args, Op::MethodCall, expr)
            }
        }
    };
    store_value_into_temp(ctx, &temp_name, result_type.clone(), call, expr.span);
    branch_to(ctx, merge);

    ctx.builder.position_at_end(merge);
    take_owned_temp(ctx, &temp_name, expr.span)
}

/// Calls `method` on a non-null boxed receiver unboxed to `object_ty`.
///
/// The unboxed object is parked in a synthetic local and the call borrows it from there, so the
/// call lowers exactly as it would on a typed local (the override ladder refuses an owning
/// temporary receiver). The local's reference and the boxed receiver are released after it.
pub(super) fn lower_call_on_unboxed_receiver(
    ctx: &mut LoweringContext<'_, '_>,
    object: LoweredValue,
    object_ty: PhpType,
    method: &str,
    args: &[Expr],
    expr: &Expr,
) -> LoweredValue {
    // The boxed receiver is released after the call and is pure SSA until then, so pin it over
    // the call window: a throwing argument or callee must not strand it.
    let receiver_pins = pin_in_flight_owners(ctx, &[object.value], expr.span);
    let unboxed = ctx.emit_value(
        Op::MixedUnbox,
        vec![object.value],
        None,
        object_ty.clone(),
        Op::MixedUnbox.default_effects(),
        Some(expr.span),
    );
    let receiver_temp = ctx.declare_synthetic_php_local(object_ty.clone());
    // A PHP-local store retains and releases the owned unboxed reference itself.
    ctx.store_local(&receiver_temp, unboxed, object_ty.clone(), Some(expr.span));
    let receiver = ctx.load_local(&receiver_temp, Some(expr.span));
    let sig = method_signature(ctx, receiver.value, method);
    let call = lower_wider_override_dispatch(ctx, receiver, method, args, sig.as_ref(), expr, true)
        .unwrap_or_else(|| {
            lower_method_call_with_receiver(ctx, receiver, method, args, Op::MethodCall, expr)
        });
    let slot = ctx.declare_local(&receiver_temp, object_ty);
    ctx.release_stored_local_value(&receiver_temp, slot, Some(expr.span));
    ctx.emit_void(
        Op::UnsetLocal,
        Vec::new(),
        Some(Immediate::LocalSlot(slot)),
        Op::UnsetLocal.default_effects(),
        Some(expr.span),
    );
    unpin_in_flight_owners(ctx, receiver_pins, expr.span);
    release_owning_receiver_temporary(ctx, object, expr.span);
    call
}

/// Initializes the class a `ReflectionClass` receiver reflects (deferred default errors and
/// property-default deprecations), reading its runtime name without consuming the receiver.
fn initialize_reflected_class_from_receiver(
    ctx: &mut LoweringContext<'_, '_>,
    object: LoweredValue,
    expr: &Expr,
) {
    if !is_reflection_class_construction_receiver(ctx, object.value)
        || !crate::ir_lower::class_scans::any_initialization_effect(ctx)
    {
        return;
    }
    let borrowed = ctx.emit_value(Op::Borrow, vec![object.value], None,
        ctx.builder.value_php_type(object.value).clone(), Op::Borrow.default_effects(),
        Some(expr.span));
    let name = lower_property_get_from_value(ctx, borrowed, "__name", Op::PropGet, expr);
    crate::ir_lower::property_default_errors::for_dynamic_class(ctx, name, expr.span);
}
