//! Purpose:
//! Object construction, clone, and ReflectionParameter constructor operands.
//!
//! Called from:
//! - `crate::ir_lower::expr`.
//!
//! Key details:
//! - Preserves source-order evaluation, EIR typing, effects, and ownership contracts.

use super::*;

/// Returns whether any class-like, extern or packed class has this name.
fn is_known_class(ctx: &LoweringContext<'_, '_>, class: &str) -> bool {
    let class = class.trim_start_matches('\\');
    ctx.classes.contains_key(class) || ctx.interfaces.contains_key(class) || ctx.extern_classes.contains_key(class)
        || ctx.packed_classes.contains_key(class)
}

/// Lowers a call an engine method refuses: its arguments run, then the recorded exception is thrown.
///
/// An owned `receiver` lives until the refusal, as the arguments do. `constructs` names the class
/// of a `new` expression. The exception is itself built at this
/// span, so constructing its class is never the refused call.
pub(super) fn lower_refused_engine_call(
    ctx: &mut LoweringContext<'_, '_>,
    constructs: Option<&str>,
    receiver: Option<LoweredValue>,
    args: &[Expr],
    expr: &Expr,
    result: PhpType,
) -> Option<LoweredValue> {
    let crate::types::ThrowAccessKind::EngineCall { exception, message } = &ctx.throw_access_site(expr.span)?.kind else {
        return None;
    };
    if constructs.is_some_and(|class| class.trim_start_matches('\\') == *exception) {
        return None;
    }
    let (exception, message) = (*exception, message.clone());
    // The arguments stay published: unwinding from the refusal releases them, never the next one.
    begin_call_argument_evaluation(ctx);
    if let Some(receiver) = receiver {
        root_evaluated_call_argument(ctx, receiver, expr.span);
    }
    lower_late_bound_arguments(ctx, args, expr.span);
    finish_call_argument_evaluation(ctx, &mut []);
    Some(crate::ir_lower::stmt::lower_throw_access_exception_expr_as(ctx, exception, &message, expr.span, result))
}

/// Whether `class_name` is the checker-injected internal `Directory`, which only `dir()` builds.
pub(super) fn is_internal_directory(ctx: &LoweringContext<'_, '_>, class_name: &str) -> bool {
    let name = class_name.trim_start_matches('\\');
    php_symbol_key(name) == "directory"
        && ctx.classes.get("Directory").is_some_and(|info| info.is_internal)
}

/// php-src's `ReflectionException` text for constructor arguments to a class without one.
const DIRECTORY_REFLECTION_ARGUMENTS_ERROR: &str =
    "Class Directory does not have a constructor, so you cannot pass any constructor arguments";

/// Whether `class_name` may name the checker-injected internal `Directory` at run time: the class
/// is declared, and the value is a string or a boxed `mixed`, the shapes that name a class there.
pub(super) fn may_name_internal_directory(
    ctx: &mut LoweringContext<'_, '_>,
    class_name: LoweredValue,
) -> bool {
    ctx.classes.get("Directory").is_some_and(|info| info.is_internal)
        && matches!(
            ctx.builder.value_php_type(class_name.value).codegen_repr(),
            PhpType::Str | PhpType::Mixed | PhpType::Union(_)
        )
}

/// Throws php-src's `Directory` refusal when `class_name` names the internal `Directory` at run
/// time, and leaves the insertion point on the accepting edge otherwise. It serves
/// `ReflectionClass::newInstance*()` and compiler-generated `new` expressions, whose `Error`
/// takes the caller's published line from its EIR construction.
///
/// `before_throw` runs first on the refusing edge: reflection evaluates its arguments there, as
/// PHP does before `newInstance*()` runs, and releases what it holds. With `reflection_arguments`, the
/// construction `Error` becomes the previous of the `ReflectionException` php-src throws next for
/// arguments to a class without a constructor. When the argument count is known only once the
/// arguments ran (a runtime spread), `before_throw` answers a `bool` value instead, which picks
/// between the two throwables at run time. The refusing edge is a dead end, so the local facts it
/// changed are restored for the other.
pub(super) fn refuse_runtime_directory_name(
    ctx: &mut LoweringContext<'_, '_>,
    class_name: LoweredValue,
    reflection_arguments: bool,
    span: Span,
    before_throw: impl FnOnce(&mut LoweringContext<'_, '_>) -> Option<LoweredValue>,
) {
    let names_directory = ctx.emit_value(
        Op::RuntimeCall,
        vec![class_name.value],
        Some(Immediate::RuntimeCall(crate::ir::RuntimeCallTarget::DirectoryClassName)),
        PhpType::Bool,
        Effects::READS_HEAP,
        Some(span),
    );
    let refused = ctx.builder.create_named_block("new.directory.refused", Vec::new());
    let accepted = ctx.builder.create_named_block("new.directory.accepted", Vec::new());
    ctx.builder.terminate(Terminator::CondBr {
        cond: names_directory.value,
        then_target: refused,
        then_args: Vec::new(),
        else_target: accepted,
        else_args: Vec::new(),
    });
    let saved_types = ctx.local_types_snapshot();
    let saved_initialized = ctx.initialized_slots_snapshot();
    ctx.builder.position_at_end(refused);
    let counted_at_run_time = before_throw(ctx);
    if !ctx.builder.insertion_block_is_terminated() {
        match counted_at_run_time {
            None => throw_directory_refusal(ctx, reflection_arguments, span),
            Some(counted) => {
                let with_arguments =
                    ctx.builder.create_named_block("new.directory.refused.arguments", Vec::new());
                let without_arguments =
                    ctx.builder.create_named_block("new.directory.refused.no_arguments", Vec::new());
                ctx.builder.terminate(Terminator::CondBr {
                    cond: counted.value,
                    then_target: with_arguments,
                    then_args: Vec::new(),
                    else_target: without_arguments,
                    else_args: Vec::new(),
                });
                ctx.builder.position_at_end(with_arguments);
                throw_directory_refusal(ctx, true, span);
                ctx.builder.position_at_end(without_arguments);
                throw_directory_refusal(ctx, false, span);
            }
        }
    }
    if !ctx.builder.insertion_block_is_terminated() {
        ctx.builder.terminate(Terminator::Unreachable);
    }
    ctx.builder.position_at_end(accepted);
    ctx.restore_local_types(saved_types);
    ctx.restore_initialized_slots(saved_initialized);
}

/// Throws the construction `Error`, or with `reflection_arguments` php-src's
/// `ReflectionException` over it, and closes the current block.
fn throw_directory_refusal(ctx: &mut LoweringContext<'_, '_>, reflection_arguments: bool, span: Span) {
    let error = Expr::new(
        ExprKind::NewObject {
            class_name: Name::unqualified("Error"),
            args: vec![Expr::new(
                ExprKind::StringLiteral(
                    crate::types::checker::builtin_directory::CONSTRUCTION_ERROR.to_string(),
                ),
                span,
            )],
        },
        span,
    );
    let thrown = if reflection_arguments {
        Expr::new(
            ExprKind::NewObject {
                class_name: Name::unqualified("ReflectionException"),
                args: vec![
                    Expr::new(
                        ExprKind::StringLiteral(DIRECTORY_REFLECTION_ARGUMENTS_ERROR.to_string()),
                        span,
                    ),
                    Expr::new(ExprKind::IntLiteral(0), span),
                    error,
                ],
            },
            span,
        )
    } else {
        error
    };
    let thrown = lower_expr(ctx, &thrown);
    ctx.emit_void(
        Op::ThrowException,
        vec![thrown.value],
        None,
        Op::ThrowException.default_effects(),
        Some(span),
    );
    if !ctx.builder.insertion_block_is_terminated() {
        ctx.builder.terminate(Terminator::Unreachable);
    }
}

/// Lowers fixed-class object construction.
pub(super) fn lower_new_object(
    ctx: &mut LoweringContext<'_, '_>,
    class_name: &Name,
    args: &[Expr],
    expr: &Expr,
) -> LoweredValue {
    let object_type = PhpType::Object(class_name.as_str().to_string());
    if is_internal_directory(ctx, class_name.as_str()) {
        // php-src's `get_constructor` handler for Directory throws before any argument runs.
        return crate::ir_lower::stmt::lower_throw_access_error_expr_as(
            ctx,
            crate::types::checker::builtin_directory::CONSTRUCTION_ERROR,
            expr.span,
            object_type,
        );
    }
    if crate::reflection_prelude::active() && !is_known_class(ctx, class_name.as_str()) {
        let message = format!("Class \"{}\" not found", class_name.as_str().trim_start_matches('\\'));
        return crate::ir_lower::stmt::lower_throw_access_error_expr_as(ctx, &message, expr.span, PhpType::Mixed);
    }
    if let Some(refused) = lower_refused_engine_call(ctx, Some(class_name.as_str()), None, args, expr, object_type.clone()) {
        return refused;
    }
    let constructor_throw_site = ctx.throw_access_site(expr.span).cloned();
    if let Some(info) = constructor_throw_site {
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
    if php_symbol_key(class_name.as_str().trim_start_matches('\\')) == "reflectionclass" {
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
    if ctx.has_eval_barrier()
        && !ctx.classes.contains_key(class_name.as_str())
        && plain_positional_call_args(args)
    {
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
    let sig = constructor_signature(ctx, class_name).cloned();
    let php_type = PhpType::Object(class_name.as_str().to_string());
    let result_staging = prepublish_constructed_object(ctx, &php_type, expr.span);
    let handle = reserve_object_handle(ctx, args, expr.span);
    let reference_property_guard_mark = ctx.reference_property_guards.len();
    begin_call_argument_evaluation(ctx);
    ctx.call_argument_evaluation_scopes
        .last_mut()
        .expect("call argument scope")
        .live_property_reference_arguments = !args.iter().any(is_spread_arg);
    let previous_description = ctx.call_description.replace(
        super::scalar_param_guards::method_guard_description(ctx, class_name.as_str(), "__construct", false),
    );
    // `new C()` runs C's constructor: the class is named, never selected at run time.
    let previous_dispatch = ctx.call_guard_dispatch.replace(super::GuardDispatch::Exact);
    let previous_call_site = ctx.call_site_span.replace(expr.span);
    let ref_place_rewrite = sig.as_ref().and_then(|signature| {
        super::ref_place_args::rewrite_typed_property_ref_args(ctx, signature, args)
    });
    let call_args = ref_place_rewrite
        .as_ref()
        .map_or(args, |rewrite| rewrite.args.as_slice());
    let mut operands = dynamic_spreads::lower_user_call_args(ctx, sig.as_ref(), call_args, "");
    ctx.call_description = previous_description;
    ctx.call_guard_dispatch = previous_dispatch;
    ctx.call_site_span = previous_call_site;
    let evaluation_intermediates = finish_call_argument_evaluation(ctx, &mut operands);
    // Publish AFTER argument evaluation: a nested construction executed by an argument
    // (possibly from an included weak file) must not leave its own strictness behind for
    // this constructor to read.
    if reads_call_strictness(ctx, class_name.as_str()) {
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
    let data = ctx.intern_class_name(class_name.as_str());
    return_object_handle(ctx, handle, expr.span);
    let object = ctx.emit_value(
        Op::ObjectNew,
        operands.clone(),
        Some(Immediate::Data(data)),
        php_type,
        Op::ObjectNew.default_effects(),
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
    let object = take_prepublished_call_result(ctx, result_staging, object, expr.span);
    finish_object_handle(ctx, handle, expr.span);
    object
}

/// Returns whether evaluating a constructor argument visibly takes an object number.
///
/// Calls are left out: most return scalars, and a reservation costs an allocation.
fn creates_object(arg: &Expr) -> bool {
    match &arg.kind {
        ExprKind::NewObject { .. }
        | ExprKind::NewDynamic { .. }
        | ExprKind::NewDynamicObject { .. }
        | ExprKind::NewScopedObject { .. }
        | ExprKind::Closure { .. }
        | ExprKind::FirstClassCallable(_)
        | ExprKind::Clone(_) => true,
        ExprKind::NamedArg { value, .. } => creates_object(value),
        _ => false,
    }
}

/// Numbers the object of a `new` before its arguments run, when one of them takes a number itself.
///
/// An empty object holds the number. It is a published call operand, so an argument that throws
/// releases it and the number returns to the pool. It carries no source position, which tells it
/// from a `new stdClass` of the program.
pub(super) fn reserve_object_handle(ctx: &mut LoweringContext<'_, '_>, args: &[Expr], span: Span) -> Option<LocalSlotId> {
    if !args.iter().any(creates_object) {
        return None;
    }
    let ty = PhpType::Object("stdClass".to_string());
    let data = ctx.intern_class_name("stdClass");
    let effects = Op::ObjectNew.default_effects();
    let holder = ctx.emit_value(Op::ObjectNew, Vec::new(), Some(Immediate::Data(data)), ty.clone(), effects, None);
    let name = ctx.declare_owned_hidden_temp(ty.clone());
    ctx.store_local(&name, holder, ty, None);
    let slot = ctx.local_slots[&name];
    super::call_operand_owners::register_owned_call_operand(ctx, slot, span);
    Some(slot)
}

/// Gives a reserved number to the allocation that follows immediately.
///
/// The record of the emptied slot stays below those of the arguments: records retire in reverse
/// order, so `finish_object_handle` removes it once the arguments are gone.
pub(super) fn return_object_handle(ctx: &mut LoweringContext<'_, '_>, holder: Option<LocalSlotId>, span: Span) {
    if let Some(slot) = holder {
        let effects = Op::ReleaseLocalSlot.default_effects();
        ctx.emit_void(Op::ReleaseLocalSlot, Vec::new(), Some(Immediate::LocalSlot(slot)), effects, Some(span));
    }
}

/// Removes the cleanup record of a reserved number, after the records of the arguments.
pub(super) fn finish_object_handle(ctx: &mut LoweringContext<'_, '_>, holder: Option<LocalSlotId>, span: Span) {
    if let Some(slot) = holder {
        super::call_operand_owners::unregister_owned_call_operand(ctx, slot, span);
    }
}

/// Returns whether a resolved class name is `Random\Engine\Mt19937`, a reflector, or inherits
/// from one.
///
/// A subclass keeps the injected constructor, so constructing it must publish the call
/// site's strictness exactly like a direct construction.
fn reads_call_strictness(ctx: &LoweringContext<'_, '_>, class_name: &str) -> bool {
    let mut current = Some(class_name.trim_start_matches('\\').to_string());
    while let Some(name) = current {
        if php_symbol_key(&name) == "random\\engine\\mt19937" || crate::reflection_prelude::is_engine_class(&name) {
            return true;
        }
        current = ctx.classes.get(&name).and_then(|info| info.parent.clone());
    }
    false
}

/// Publishes the constructing file's `strict_types` state for the next constructor call.
///
/// A prelude constructor cannot read the call site's source profile from PHP, so every site
/// that may construct `Random\Engine\Mt19937` or a reflector stores it in the runtime slot the injected
/// `__elephc_call_strict_types()` builtin reads. Fixed construction publishes for those classes
/// and their subclasses; dynamic construction publishes unconditionally because the class is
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
    if reads_call_strictness(ctx, &class_name) {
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
    let data = ctx.intern_class_name(class_name);
    let object = ctx.emit_value(
        Op::ObjectNew,
        operands.clone(),
        Some(Immediate::Data(data)),
        php_type,
        Op::ObjectNew.default_effects(),
        Some(span),
    );
    release_owned_call_arg_temporaries(
        ctx,
        &operands,
        None,
        &ReturnArgAlias::None,
        span,
    );
    object
}

/// Lowers `ReflectionClass(object)` while preserving object operands for runtime class metadata.
pub(super) fn lower_reflection_class_constructor_operands(
    ctx: &mut LoweringContext<'_, '_>,
    args: &[Expr],
) -> Option<Vec<ValueId>> {
    if crate::reflection_prelude::active() {
        return None;
    }
    let reflected_arg = reflection_class_constructor_class_arg(ctx, args)?;
    let class_name = instance_callable_object_class(ctx, &reflected_arg)?;
    let lowered = lower_expr(ctx, &reflected_arg);
    if matches!(
        ctx.builder.value_php_type(lowered.value).codegen_repr(),
        PhpType::Object(_)
    ) {
        return Some(vec![lowered.value]);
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
    if crate::reflection_prelude::active() {
        return None;
    }
    let (class_arg, method_arg) = reflection_method_constructor_regular_args(ctx, args)?;
    Some(vec![
        lower_expr(ctx, &class_arg).value,
        lower_expr(ctx, &method_arg).value,
    ])
}

/// Lowers PHP `clone $object` to a shallow object-copy opcode and optional `__clone()` hook.
pub(super) fn lower_clone(ctx: &mut LoweringContext<'_, '_>, inner: &Expr, expr: &Expr) -> LoweredValue {
    let object = lower_expr(ctx, inner);
    if ctx.clones_lazily(object.value) {
        return super::lazy_clone::lower_lazy_clone(ctx, object, None, expr);
    }
    let object_ty = ctx.builder.value_php_type(object.value);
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
    if crate::reflection_prelude::active() {
        return None;
    }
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
    if may_name_internal_directory(ctx, name_value) {
        // php-src's `get_constructor` handler for Directory throws before any argument runs; the
        // owner registered above releases the name if it does.
        if expr.span.is_from_source() {
            ctx.emit_void(
                Op::RuntimeCall,
                vec![name_value.value],
                Some(Immediate::RuntimeCall(crate::ir::RuntimeCallTarget::DirectoryRefuseNew)),
                Effects::READS_HEAP | Effects::MAY_THROW,
                Some(expr.span),
            );
        } else {
            // A compiler-generated `new` (the indirect `ReflectionClass::newInstance()` body) has
            // no line of its own: the Error built in EIR records the caller's published line.
            refuse_runtime_directory_name(ctx, name_value, false, expr.span, |_| None);
        }
    }
    crate::ir_lower::property_default_errors::for_dynamic_class(ctx, name_value, expr.span);
    let result = lower_new_dynamic_planned_dispatch(ctx, name_value, &args, expr)
        .unwrap_or_else(|| lower_new_dynamic_generic(ctx, name_value, &args, expr));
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
pub(super) fn lower_new_dynamic_generic(
    ctx: &mut LoweringContext<'_, '_>,
    name_value: LoweredValue,
    args: &[Expr],
    expr: &Expr,
) -> LoweredValue {
    let handle = reserve_object_handle(ctx, args, expr.span);
    let mut operands = vec![name_value.value];
    let uses_runtime_arg_container =
        args.iter().any(is_spread_arg) || crate::types::call_args::has_named_args(args);
    let result_staging = if uses_runtime_arg_container { None } else {
        prepublish_constructed_object(ctx, &PhpType::Mixed, expr.span)
    };
    let mut positional = Vec::new();
    let mut intermediates = Vec::new();
    let mut roots = Vec::new();
    let arg_container = if uses_runtime_arg_container {
        let arg_container = lower_untyped_descriptor_invoker_arg_container(ctx, args, expr.span);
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
        ctx.record_late_bound_constructor_bindings(None, args, &positional);
        operands.extend(positional.iter().copied());
        None
    };
    // Arguments are fully evaluated above; a nested construction cannot overwrite the
    // published strictness before this constructor runs.
    publish_call_strictness(ctx, expr.span);
    return_object_handle(ctx, handle, expr.span);
    let result = ctx.emit_value(
        Op::DynamicObjectNewMixed,
        operands,
        uses_runtime_arg_container.then_some(Immediate::Bool(true)),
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
    let result = take_prepublished_call_result(ctx, result_staging, result, expr.span);
    finish_object_handle(ctx, handle, expr.span);
    result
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
        ctx, class_name, fallback_class.as_str(), args, expr,
    ) {
        return value;
    }
    let object_type = PhpType::Object(fallback_class.as_str().to_string());
    let result_staging = prepublish_constructed_object(ctx, &object_type, expr.span);
    let handle = reserve_object_handle(ctx, args, expr.span);
    let arguments = lower_late_bound_arguments(ctx, args, expr.span);
    let mut operands = vec![class_name.value];
    operands.extend(arguments.values.iter().copied());
    ctx.record_late_bound_constructor_bindings(
        Some(required_parent.as_str()), args, &operands[1..],
    );
    publish_call_strictness(ctx, expr.span);
    return_object_handle(ctx, handle, expr.span);
    let name = format!("{}|{}", fallback_class.as_str(), required_parent.as_str());
    let data = ctx.intern_class_name(&name);
    let object = ctx.emit_value(
        Op::DynamicObjectNew,
        operands,
        Some(Immediate::Data(data)),
        object_type,
        Op::DynamicObjectNew.default_effects(),
        Some(expr.span),
    );
    stage_call_result(ctx, result_staging.as_ref(), object, expr.span);
    arguments.retire(ctx, expr.span);
    let object = take_prepublished_call_result(ctx, result_staging, object, expr.span);
    finish_object_handle(ctx, handle, expr.span);
    object
}

/// Arguments of a constructor selected at run time, with the owners that release them.
pub(super) struct LateBoundArguments {
    pub(super) values: Vec<ValueId>,
    intermediates: Vec<super::call_operand_owners::CallArgumentIntermediate>,
    roots: Vec<(usize, LocalSlotId)>,
}

/// Evaluates such arguments so that a throw, in one of them or in the constructor, releases them.
pub(super) fn lower_late_bound_arguments(ctx: &mut LoweringContext<'_, '_>, args: &[Expr], span: Span) -> LateBoundArguments {
    begin_call_argument_evaluation(ctx);
    let mut values = lower_args(ctx, args);
    let intermediates = finish_call_argument_evaluation(ctx, &mut values);
    let roots = root_user_call_operands(ctx, &mut values, None, &ReturnArgAlias::None, &PhpType::Mixed, span);
    LateBoundArguments { values, intermediates, roots }
}

impl LateBoundArguments {
    /// Releases the arguments once the constructor has returned.
    pub(super) fn retire(self, ctx: &mut LoweringContext<'_, '_>, span: Span) {
        release_owned_call_arg_temporaries_with_roots(ctx, &self.values, None, &ReturnArgAlias::None, None, &self.roots, span);
        retire_call_argument_intermediates(ctx, &self.intermediates);
    }
}

/// Reuses fixed-class argument binding for late-bound constructors with hidden collectors.
pub(super) fn lower_planned_collector_new(
    ctx: &mut LoweringContext<'_, '_>,
    class_name: LoweredValue,
    fallback: &str,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    if !args.iter().any(is_spread_arg)
        || !constructor_signature(ctx, &Name::from(fallback.to_string()))
            .is_some_and(crate::func_args::sig_collects_surplus_args)
    {
        return None;
    }
    let candidates = dynamic_new_planned_candidate_classes(ctx, args, true);
    if candidates.is_empty() { return None; }
    let mixed = lower_new_dynamic_planned_value(ctx, class_name, &candidates, args, expr, None);
    let ty = PhpType::Object(fallback.to_string());
    let object = ctx.emit_owned_value(Op::MixedUnbox, vec![mixed.value], None, ty.clone(),
        Op::mixed_unbox_effects(&ty), Some(expr.span));
    release_coerced_source_if_owned(ctx, mixed, Some(expr.span));
    Some(object)
}

/// Constructs `new static(...)` through fixed-class branches when a runtime-typed argument
/// binds a declared scalar constructor parameter of a class the late-bound name can select.
///
/// PHP checks the argument against the selected class's constructor
/// (`B::__construct(): Argument #1 ($t) must be of type string, null given`). The
/// late-bound dynamic-new opcode binds with a lenient cast, so each class of `fallback`'s
/// subtree that needs the check is constructed by `lower_new_object`, which checks it as for
/// `new B(...)`. The other classes keep the generic dispatch.
pub(super) fn lower_planned_guarded_static_new(
    ctx: &mut LoweringContext<'_, '_>,
    class_name: LoweredValue,
    fallback: &str,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    if let Some(object) = lower_unpacked_static_new(ctx, class_name, fallback, args, expr) {
        return Some(object);
    }
    if !args.iter().any(|arg| ctx.scalar_guard_arg_sites.contains(&arg.span)) {
        return None;
    }
    let candidates = dynamic_new_planned_candidate_classes(ctx, args, false)
        .into_iter()
        .filter(|candidate| class_extends_class(ctx, candidate, fallback))
        // An inaccessible constructor keeps the generic dispatch, which refuses the call.
        .filter(|candidate| super::dynamic_constructors::dynamic_new_constructor_is_accessible(ctx, candidate))
        .collect::<Vec<_>>();
    let constructor_key = php_symbol_key("__construct");
    let guarded = candidates.iter().any(|candidate| {
        crate::types::constructor_owner(ctx.classes, candidate)
            .and_then(|(_, owner)| owner.methods.get(&constructor_key))
            .is_some_and(|sig| super::dynamic_constructors::dynamic_new_args_need_scalar_guard(ctx, sig, args))
    });
    if !guarded {
        return None;
    }
    let mixed = lower_new_dynamic_planned_value(ctx, class_name, &candidates, args, expr, Some(fallback));
    let ty = PhpType::Object(fallback.to_string());
    let object = ctx.emit_owned_value(Op::MixedUnbox, vec![mixed.value], None, ty.clone(),
        Op::mixed_unbox_effects(&ty), Some(expr.span));
    release_coerced_source_if_owned(ctx, mixed, Some(expr.span));
    Some(object)
}

/// Constructs `new static(...$args)` through fixed-class branches when `$args` is only known at
/// run time.
///
/// The late-bound opcode passes one operand per argument expression, so it would hand the array
/// itself to the constructor. Each class of `fallback`'s subtree binds the elements to its own
/// constructor instead, as `new B(...$args)` does.
fn lower_unpacked_static_new(
    ctx: &mut LoweringContext<'_, '_>,
    class_name: LoweredValue,
    fallback: &str,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    if !args.iter().any(is_spread_arg) {
        return None;
    }
    let mut candidates = ctx.classes.iter()
        .filter(|(name, info)| !info.is_abstract && class_extends_class(ctx, name, fallback))
        .filter(|(name, _)| constructor_signature(ctx, &Name::from(name.to_string()))
            .is_some_and(|sig| super::dynamic_spreads::binds_user_call_at_run_time(ctx, sig, args)))
        // An inaccessible constructor keeps the generic dispatch, which refuses the call.
        .filter(|(name, _)| super::dynamic_constructors::dynamic_new_constructor_is_accessible(ctx, name))
        .map(|(name, _)| name.clone())
        .collect::<Vec<_>>();
    if candidates.is_empty() {
        return None;
    }
    candidates.sort();
    let mixed = lower_new_dynamic_planned_value(ctx, class_name, &candidates, args, expr, Some(fallback));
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
