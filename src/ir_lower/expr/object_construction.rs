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
    // An internal class's constructor argument-count error was deferred to run time by the
    // checker (a recorded throw site on this `new` expression): throw the ArgumentCountError
    // with php's verbatim message instead of constructing.
    if let Some(info) = if ctx.in_throw_access_synthesis {
        None
    } else {
        ctx.throw_access_sites.get(&expr.span)
    } {
        match &info.kind {
            crate::types::ThrowAccessKind::ArgumentCount { message } => {
                return crate::ir_lower::stmt::lower_throw_access_error_of_class(
                    ctx,
                    "ArgumentCountError",
                    message,
                    expr.span,
                );
            }
            crate::types::ThrowAccessKind::ParamType { message } => {
                return crate::ir_lower::stmt::lower_throw_access_error_of_class(
                    ctx,
                    "TypeError",
                    message,
                    expr.span,
                );
            }
            _ => {}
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
    // php numbers a `new` receiver's handle BEFORE evaluating the constructor arguments, so a
    // nested `new ArrayObject(new ArrayObject($a))` numbers the OUTER object first. When an
    // argument can mint a handle (a nested `new`, a `clone`, or any call), reserve the
    // handle first and bind it after the arguments; every other construction keeps the
    // fused single-op form. A reserved handle whose argument evaluation throws is consumed
    // rather than returned to the pool — observable only as a number php would have reused.
    //
    // The reserved form only has a GENERIC backend lowering: the builtin special cases
    // (runtime-managed payloads, compact Throwable storage) own their whole allocation
    // sequence, so those classes keep the fused single-op form even with handle-minting
    // arguments.
    let php_ordered =
        class_uses_generic_object_new_path(ctx, class_name) && args_may_mint_a_handle(args);
    let reserved_handle = php_ordered.then(|| {
        ctx.emit_value(
            Op::ObjectHandleReserve,
            Vec::new(),
            None,
            PhpType::Int,
            Op::ObjectHandleReserve.default_effects(),
            Some(expr.span),
        )
    });
    let result_staging = prepublish_user_call_result(
        ctx,
        sig.as_ref(),
        &ReturnArgAlias::None,
        &php_type,
        expr.span,
    );
    begin_call_argument_evaluation(ctx);
    let mut operands = lower_args_with_signature(ctx, sig.as_ref(), args);
    let evaluation_intermediates = finish_call_argument_evaluation(ctx, &mut operands);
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
    let object = if let Some(handle) = reserved_handle {
        let mut reserved_operands = Vec::with_capacity(operands.len() + 1);
        reserved_operands.push(handle.value);
        reserved_operands.extend(operands.iter().copied());
        ctx.emit_value(
            Op::ObjectNewReserved,
            reserved_operands,
            Some(Immediate::Data(data)),
            php_type,
            Op::ObjectNewReserved.default_effects(),
            Some(expr.span),
        )
    } else {
        ctx.emit_value(
            Op::ObjectNew,
            operands.clone(),
            Some(Immediate::Data(data)),
            php_type,
            Op::ObjectNew.default_effects(),
            Some(expr.span),
        )
    };
    stage_call_result(ctx, result_staging.as_ref(), object, expr.span);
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
    take_prepublished_call_result(ctx, result_staging, object, expr.span)
}

/// Returns true when any expression in `args` can mint an object handle while being evaluated.
///
/// php mints a `new` receiver's handle BEFORE its arguments, so a construction whose arguments
/// can themselves create objects — a nested `new`, a `clone`, or any call, because user code can
/// `return new X()` — must reserve first. Only call-free leaves stay on the fused single-op
/// path; every composite shape takes the php-ordered split, because a missed shape would
/// silently keep the swapped handle order this split exists to fix.
fn args_may_mint_a_handle(args: &[Expr]) -> bool {
    args.iter().any(|arg| expr_may_mint_a_handle(&arg.kind))
}

/// Returns true when evaluating this expression may create an object handle.
fn expr_may_mint_a_handle(kind: &ExprKind) -> bool {
    match kind {
        // Leaves that cannot run code, let alone create an object.
        ExprKind::Variable(_)
        | ExprKind::IntLiteral(_)
        | ExprKind::FloatLiteral(_)
        | ExprKind::StringLiteral(_)
        | ExprKind::BoolLiteral(_)
        | ExprKind::Null => false,
        // Everything else is conservative: calls mint (`return new X()`), composites can wrap
        // calls, and the php-ordered path is semantically identical to the fused one either way.
        _ => true,
    }
}

/// Returns true when the class is served by the GENERIC fixed-class backend path AND its
/// synthetic constructor body does not hop through a parent constructor.
///
/// This is the lowering-side MIRROR of the builtin special-case dispatch in
/// `codegen::lower_inst::objects::fixed_new::lower_object_new`: the special cases own their
/// whole allocation sequence (runtime-managed payloads, compact Throwable storage), so only the
/// generic path knows how to bind a reserved handle. An entry added to one list MUST be added
/// to the other, or a special-case class reaches `lower_object_new_reserved` and fails the
/// build for a missing EIR constructor body.
///
/// The generic-path gate is currently tightened to the two container classes whose corpus
/// tests assert nested-construction handle numbers (php's `#1` OUTER before the `#2` inner):
/// every other class keeps the fused single-op form while the reserved-handle path is proven
/// across the decorator family (whose constructors dispatch `parent::__construct`).
fn class_uses_generic_object_new_path(ctx: &LoweringContext<'_, '_>, class_name: &str) -> bool {
    // The tightened gate: the corpus's nested-construction tests assert the two container
    // classes only; their synthetic constructors have no parent-constructor hop.
    let tightened = matches!(
        php_symbol_key(class_name.trim_start_matches('\\')).as_str(),
        "arrayobject" | "arrayiterator",
    );
    if !tightened {
        return false;
    }
    // Compiler-generated helper classes (the decorator internals) allocate through their own
    // dedicated emitters, not through this generic path.
    let normalized = class_name.trim_start_matches('\\');
    if normalized.starts_with("__Elephc") {
        return false;
    }
    let key = php_symbol_key(normalized);
    let key = key.as_str();
    if matches!(
        key,
        "fiber"
            | "callbackfilteriterator"
            | "recursivecallbackfilteriterator"
            | "iteratoriterator"
            | "spldoublylinkedlist"
            | "splstack"
            | "splqueue"
            | "splfixedarray"
            | "stdclass"
    ) {
        return false;
    }
    // The reflection owners lower their construction operands through dedicated paths here and
    // their emission through `reflection::lower_reflection_owner_new` in codegen.
    if matches!(
        key,
        "reflectionclass"
            | "reflectionobject"
            | "reflectionenum"
            | "reflectionfunction"
            | "reflectionmethod"
            | "reflectionproperty"
            | "reflectionparameter"
            | "reflectionclassconstant"
            | "reflectionenumunitcase"
            | "reflectionenumbackedcase"
    ) {
        return false;
    }
    // The builtin Throwable classes ride the compact payload emitter, and a user subclass that
    // extends one inherits that compact storage: both keep the fused path's allocation with the
    // constructor's own handle acquisition.
    if class_is_throwable_like(ctx, class_name) {
        return false;
    }
    // A SplFixedArray subclass reuses the runtime fixed-array payload while it declares no
    // properties of its own (a subclass that declares properties rides the generic path).
    let mut parent = ctx
        .classes
.get(normalized)
        .and_then(|info| info.parent.clone());
    while let Some(name) = parent.clone() {
        if name == "SplFixedArray" {
            let properties_empty = ctx
                .classes
        .get(normalized)
                .is_some_and(|info| info.properties.is_empty());
            return !properties_empty;
        }
        parent = ctx
            .classes
            .get(&name)
            .and_then(|info| info.parent.clone());
    }
    true
}

/// Returns true when the class is (or extends) a builtin Throwable.
///
/// The lowering-side mirror of the runtime's compact-payload throwable emitter: those classes
/// allocate through it rather than through the generic path, so they keep the fused
/// construction form. Every builtin throwable's parent chain terminates on `Exception` or
/// `Error`, so walking the chain with those two roots covers the whole compact family.
fn class_is_throwable_like(ctx: &LoweringContext<'_, '_>, class_name: &str) -> bool {
    let mut current = Some(class_name.trim_start_matches('\\').to_string());
    while let Some(name) = current {
        if matches!(name.as_str(), "Exception" | "Error") {
            return true;
        }
        current = ctx.classes.get(&name).and_then(|info| info.parent.clone());
    }
    false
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
    let (class_arg, method_arg) = reflection_method_constructor_regular_args(ctx, args)?;
    Some(vec![
        lower_expr(ctx, &class_arg).value,
        lower_expr(ctx, &method_arg).value,
    ])
}

/// Lowers PHP `clone $object` to a shallow object-copy opcode and optional `__clone()` hook.
pub(super) fn lower_clone(ctx: &mut LoweringContext<'_, '_>, inner: &Expr, expr: &Expr) -> LoweredValue {
    let object = lower_expr(ctx, inner);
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
    if let Some(value) = lower_new_dynamic_planned_dispatch(ctx, name_expr, &args, expr) {
        return value;
    }
    let name_value = lower_expr(ctx, name_expr);
    lower_new_dynamic_generic(ctx, name_value, &args, expr)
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
fn lower_new_dynamic_generic(
    ctx: &mut LoweringContext<'_, '_>,
    name_value: LoweredValue,
    args: &[Expr],
    expr: &Expr,
) -> LoweredValue {
    let mut operands = vec![name_value.value];
    let uses_runtime_arg_container =
        args.iter().any(is_spread_arg) || crate::types::call_args::has_named_args(args);
    let arg_container = if uses_runtime_arg_container {
        let arg_container = lower_untyped_descriptor_invoker_arg_container(ctx, args, expr.span);
        operands.push(arg_container.value);
        let owns_arguments = ctx.value_is_owning_temporary(arg_container);
        if owns_arguments && !ctx.has_call_argument_guard(arg_container.value) {
            guard_descriptor_container(ctx, arg_container, expr.span);
        }
        Some((arg_container, owns_arguments))
    } else {
        operands.extend(lower_args(ctx, args));
        None
    };
    let result = ctx.emit_value(
        Op::DynamicObjectNewMixed,
        operands,
        uses_runtime_arg_container.then_some(Immediate::Bool(true)),
        PhpType::Mixed,
        Op::DynamicObjectNewMixed.default_effects(),
        Some(expr.span),
    );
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
    }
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
    let mut operands = vec![lower_expr(ctx, class_name).value];
    operands.extend(lower_args(ctx, args));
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
