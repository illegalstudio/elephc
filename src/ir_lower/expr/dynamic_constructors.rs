//! Purpose:
//! Plans runtime class selection when constructors need named arguments, defaults, or unpack binding.
//!
//! Called from:
//! - Fixed and late-static dynamic construction in `object_construction` and `scoped_values`.
//!
//! Key details:
//! - Each selected class reuses signature-based fixed construction and its ordinary dispatch ABI.
//! - The class-name root remains borrowed across candidate probes and is retired once at the merge.

use super::*;

/// Lowers `new $class(...)` as a class-name dispatch chain when the call shape needs
/// per-class argument planning.
///
/// Returns `None` when the raw operand list is already correct for every class the
/// runtime dispatch could select, which keeps today's operand ABI for the common
/// exact-arity positional call. Otherwise the class name is evaluated once into a hidden
/// temporary, compared case-insensitively against each candidate class, and each matching
/// branch lowers a fixed-class `new` so named arguments, defaults for omitted optional
/// parameters, and runtime spreads all go through `plan_call_args`. The final `else`
/// branch keeps the generic dynamic-new opcode so runtime-registry classes, the eval
/// bridge, and PHP's class-not-found fatal behave exactly as before.
pub(super) fn lower_new_dynamic_planned_dispatch(
    ctx: &mut LoweringContext<'_, '_>,
    name_value: LoweredValue,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    let candidates = dynamic_new_planned_candidate_classes(ctx, args, false);
    if candidates.is_empty() {
        return None;
    }

    Some(lower_new_dynamic_planned_value(ctx, name_value, &candidates, args, expr, false, None))
}

/// Dispatches a retained runtime class name without consuming it on nonmatching branches.
///
/// With `unrecorded_guards`, each selected arm checks its declared scalar parameters from the
/// argument values' types (`GuardSource::Unrecorded`): the checker records no argument sites
/// for a dynamic constructor, whose signature it does not know.
///
/// `static_family` names the lexical class of a `new static(...)`: the classes no branch matches
/// then keep the late-bound opcode, which only constructs that class and its descendants. The
/// generic opcode would also bind the arguments to the constructors of unrelated classes, which
/// may not accept them (`string` into a `?int` pair).
pub(super) fn lower_new_dynamic_planned_value(
    ctx: &mut LoweringContext<'_, '_>,
    name_value: LoweredValue,
    candidates: &[String],
    args: &[Expr],
    expr: &Expr,
    unrecorded_guards: bool,
    static_family: Option<&str>,
) -> LoweredValue {
    let name_type = match ctx.builder.value_php_type(name_value.value).codegen_repr() {
        PhpType::Str => PhpType::Str,
        _ => PhpType::Mixed,
    };
    let name_temp = ctx.declare_hidden_temp(name_type.clone());
    store_value_into_temp(ctx, &name_temp, name_type.clone(), name_value, expr.span);
    register_owned_call_operand(ctx, ctx.local_slots[&name_temp], expr.span);
    let name_var = Expr::new(ExprKind::Variable(name_temp.clone()), expr.span);

    let result_temp = ctx.declare_owned_hidden_temp(PhpType::Mixed);
    let merge = ctx
        .builder
        .create_named_block("new.dynamic.planned.merge", Vec::new());
    let mut initialized_exits = Vec::new();

    for class_name in candidates {
        let match_block = ctx
            .builder
            .create_named_block("new.dynamic.planned.match", Vec::new());
        let next_block = ctx
            .builder
            .create_named_block("new.dynamic.planned.next", Vec::new());
        let mut condition = dynamic_new_class_name_match_expr(
            &name_var,
            class_name,
            name_type == PhpType::Str,
            expr.span,
        );
        // The instantiation of a PHPDoc template that owns the written name answers it too.
        if let Some(php_name) = owned_php_name(ctx, class_name) {
            let alias = dynamic_new_class_name_match_expr(
                &name_var,
                &php_name,
                name_type == PhpType::Str,
                expr.span,
            );
            condition = Expr::new(
                ExprKind::BinaryOp {
                    left: Box::new(condition),
                    op: BinOp::Or,
                    right: Box::new(alias),
                },
                expr.span,
            );
        }
        let condition = lower_expr(ctx, &condition);
        let condition = coerce_to_int_at_span(ctx, condition, Some(expr.span));
        ctx.builder.terminate(Terminator::CondBr {
            cond: condition.value,
            then_target: match_block,
            then_args: Vec::new(),
            else_target: next_block,
            else_args: Vec::new(),
        });
        let split_initialized = ctx.initialized_slots_snapshot();

        ctx.builder.position_at_end(match_block);
        let class = Name::unqualified(class_name.clone());
        ctx.scalar_guards_unrecorded = unrecorded_guards;
        let object = lower_new_object(ctx, &class, args, expr);
        ctx.scalar_guards_unrecorded = false;
        store_value_into_temp(ctx, &result_temp, PhpType::Mixed, object, expr.span);
        initialized_exits.push(ctx.initialized_slots_snapshot());
        branch_to(ctx, merge);

        ctx.builder.position_at_end(next_block);
        // Ref-bound aliases are MAY facts, but an owner created by a different class arm
        // is not initialized on this miss path. Restore MUST facts so each selected arm
        // emits its own idempotent promotion before a constructor can retain the binding.
        ctx.restore_initialized_slots(split_initialized);
    }

    let name_value = ctx.load_local(&name_temp, Some(expr.span));
    // The late-bound opcode takes positional operands only; the generic one carries names and
    // unpacks in a container that the constructor binds at run time.
    let names_or_unpacks = args.iter().any(is_spread_arg) || crate::types::call_args::has_named_args(args);
    let fallback = match static_family {
        Some(family) if !names_or_unpacks => {
            super::scoped_values::lower_late_static_new(ctx, name_value, family, args, expr)
        }
        _ => super::object_construction::lower_new_dynamic_generic(ctx, name_value, args, expr),
    };
    store_value_into_temp(ctx, &result_temp, PhpType::Mixed, fallback, expr.span);
    let mut joined_initialized = ctx.initialized_slots_snapshot();
    for arm in initialized_exits {
        joined_initialized.retain(|slot| arm.contains(slot));
    }
    branch_to(ctx, merge);

    ctx.builder.position_at_end(merge);
    ctx.restore_initialized_slots(joined_initialized);
    retire_owned_call_operand(ctx, ctx.local_slots[&name_temp], expr.span);
    take_owned_temp(ctx, &result_temp, expr.span)
}

/// Returns the PHP-visible name `class_name` answers by-name lookups for, when it owns one
/// (`ClassInfo::owns_php_name`, an instantiation of a PHPDoc template).
pub(super) fn owned_php_name(ctx: &LoweringContext<'_, '_>, class_name: &str) -> Option<String> {
    ctx.classes
        .get(class_name)
        .filter(|info| info.owns_php_name)
        .and_then(|info| info.php_name.clone())
}

/// Builds the case-insensitive class-name test for one dispatch-chain branch.
///
/// PHP class names are case-insensitive, so the comparison goes through `strcasecmp`.
/// A class-name expression that is not statically a string is guarded by `is_string`
/// first: `new $object()` and other non-string operands must keep falling through to the
/// generic dynamic-new opcode instead of being stringified here.
pub(super) fn dynamic_new_class_name_match_expr(
    name_var: &Expr,
    class_name: &str,
    name_is_string: bool,
    span: Span,
) -> Expr {
    let compare = Expr::new(
        ExprKind::BinaryOp {
            left: Box::new(Expr::new(
                ExprKind::FunctionCall {
                    name: Name::unqualified("strcasecmp"),
                    args: vec![
                        name_var.clone(),
                        Expr::new(ExprKind::StringLiteral(class_name.to_string()), span),
                    ],
                },
                span,
            )),
            op: BinOp::StrictEq,
            right: Box::new(Expr::new(ExprKind::IntLiteral(0), span)),
        },
        span,
    );
    if name_is_string {
        return compare;
    }
    Expr::new(
        ExprKind::BinaryOp {
            left: Box::new(Expr::new(
                ExprKind::FunctionCall {
                    name: Name::unqualified("is_string"),
                    args: vec![name_var.clone()],
                },
                span,
            )),
            op: BinOp::And,
            right: Box::new(compare),
        },
        span,
    )
}

/// Returns the classes whose constructor would receive different arguments than the raw
/// dynamic-new operand list, in deterministic order.
///
/// Only classes that EIR can construct as a fixed class are considered: compiler-internal
/// classes, runtime-managed builtin classes, and classes without an emitted constructor body
/// keep the generic opcode. A class qualifies when the shared call-argument rules accept the
/// call for its constructor, `lower_args_with_signature` is known to resolve it to exactly one
/// operand per declared parameter, *and* the result differs from the raw source arguments ,
/// that is exactly the set of classes the generic opcode's exact-arity candidate match would
/// otherwise silently skip or feed in source order.
pub(super) fn dynamic_new_planned_candidate_classes(
    ctx: &LoweringContext<'_, '_>,
    args: &[Expr],
    include_hidden_collectors: bool,
) -> Vec<String> {
    if args.is_empty() {
        return Vec::new();
    }
    let constructor_key = php_symbol_key("__construct");
    let mut candidates = ctx
        .classes
        .iter()
        .filter(|(class_name, class_info)| {
            dynamic_new_class_is_planning_candidate(
                ctx,
                class_name,
                class_info,
                &constructor_key,
                args,
                include_hidden_collectors,
            )
        })
        .map(|(class_name, _)| class_name.clone())
        .collect::<Vec<_>>();
    candidates.sort();
    candidates
}

/// Returns true when a dynamic `new` should construct `class_name` through a fixed-class
/// branch instead of the generic dynamic-new opcode.
fn dynamic_new_class_is_planning_candidate(
    ctx: &LoweringContext<'_, '_>,
    class_name: &str,
    class_info: &crate::types::ClassInfo,
    constructor_key: &str,
    args: &[Expr],
    include_hidden_collectors: bool,
) -> bool {
    if class_info.is_abstract || ctx.enums.contains_key(class_name) {
        return false;
    }
    if php_symbol_key(class_name).starts_with("__elephc") {
        return false;
    }
    if crate::codegen_support::dynamic_new::known_dynamic_new_builtin_class_names()
        .contains(&class_name)
    {
        return false;
    }
    if include_hidden_collectors && constructor_signature(ctx, &Name::from(class_name.to_string())).is_some_and(|sig| {
        crate::func_args::sig_collects_surplus_args(sig)
            && args.iter().any(is_spread_arg)
            && !sig.ref_params.iter().any(|by_ref| *by_ref)
            && !crate::func_args::sig_has_hidden_argc_param(sig)
            && crate::types::call_args::plan_call_args(sig, args, args[0].span, false, false).is_ok()
    }) {
        return true;
    }
    let Some((sig, body_owner)) = emitted_constructor(ctx, class_name, class_info, constructor_key) else {
        return false;
    };
    let owns_promoted_references = body_owner.constructor_param_to_prop.iter().flatten()
        .any(|property| body_owner.visible_property_index(property)
            .is_some_and(|slot| body_owner.property_slot_owns_reference(slot)));
    // Eval and backtraces append a hidden collector even to nonvariadic constructors.
    // The generic padding thunk refuses references, so these constructors must retain the
    // fixed-class argument planner that promotes and transfers their caller-owned cells.
    if owns_promoted_references && crate::func_args::sig_collects_surplus_args(sig)
        && !args.iter().any(is_spread_arg)
    {
        if crate::types::call_args::has_named_args(args) {
            return crate::types::call_args::plan_call_args(sig, args, args[0].span, false, false).is_ok();
        }
        let regular = crate::types::call_args::regular_param_count(sig);
        return args.len() >= regular || sig.defaults[args.len()..regular].iter().all(Option::is_some);
    }
    if sig.variadic.is_some() {
        // The generic dynamic-new path converts a leading scalar argument before it reaches
        // the constructor thunk, so a variadic constructor whose declared scalar parameter
        // receives a runtime-typed positional argument is constructed through the fixed-class
        // branch too (`__construct(string $s, ...$rest)` refuses `new $c($null)`). A hidden
        // collector (eval, backtraces) is not a declared variadic and keeps the generic path.
        return !crate::func_args::sig_collects_surplus_args(sig)
            && !crate::func_args::sig_has_hidden_argc_param(sig)
            && !crate::types::call_args::has_named_args(args)
            && !args.iter().any(is_spread_arg)
            && dynamic_new_scalar_guard_is_planned(ctx, class_name, sig, args)
            && crate::types::call_args::plan_call_args(sig, args, args[0].span, false, false).is_ok();
    }
    if !dynamic_new_args_need_planning(sig, args)
        && !owns_promoted_references
        && !dynamic_new_scalar_guard_is_planned(ctx, class_name, sig, args)
    {
        return false;
    }
    dynamic_new_args_lower_to_exact_arity(ctx, sig, args)
}

/// Returns true when `class_name` is constructed through a fixed-class branch so that its
/// constructor checks a runtime-typed scalar argument.
///
/// Only an accessible constructor is planned (see [`dynamic_new_constructor_is_accessible`]).
/// A `Reflection*` owner subclass is not: its fixed-class `ObjectNew` fills the reflection
/// metadata from literal constructor operands at compile time, which a runtime-selected
/// construction never has (the runtime library's `ReflectionParameter::getDefaultValue()`
/// builds `new $class(...)` from stored values), so it keeps the generic dynamic-new path.
fn dynamic_new_scalar_guard_is_planned(
    ctx: &LoweringContext<'_, '_>,
    class_name: &str,
    sig: &FunctionSig,
    args: &[Expr],
) -> bool {
    dynamic_new_args_need_scalar_guard(ctx, sig, args)
        && dynamic_new_constructor_is_accessible(ctx, class_name)
        && !class_has_reflection_owner_ancestor(ctx, class_name)
}

/// Returns true when `class_name` is a builtin `Reflection*` owner class or extends one.
fn class_has_reflection_owner_ancestor(ctx: &LoweringContext<'_, '_>, class_name: &str) -> bool {
    [
        "ReflectionClass",
        "ReflectionObject",
        "ReflectionEnum",
        "ReflectionFunction",
        "ReflectionMethod",
        "ReflectionProperty",
        "ReflectionParameter",
        "ReflectionClassConstant",
        "ReflectionEnumUnitCase",
        "ReflectionEnumBackedCase",
    ]
    .iter()
    .any(|owner| class_extends_class(ctx, class_name, owner))
}

/// Returns true when a positional argument the checker recorded as runtime-typed binds a
/// declared non-nullable scalar parameter of `sig`.
///
/// PHP checks that argument against the constructor of the class selected at run time. The
/// generic dynamic-new opcode binds it with a lenient cast, so such a class is constructed
/// through the fixed-class branch, whose argument binding raises the `TypeError`.
pub(super) fn dynamic_new_args_need_scalar_guard(
    ctx: &LoweringContext<'_, '_>,
    sig: &FunctionSig,
    args: &[Expr],
) -> bool {
    args.iter()
        .take_while(|arg| !is_spread_arg(arg) && !matches!(arg.kind, ExprKind::NamedArg { .. }))
        .enumerate()
        .any(|(index, arg)| {
            ctx.scalar_guard_arg_sites.contains(&arg.span)
                && super::scalar_param_guards::plain_scalar_guard_param(sig, index).is_some()
        })
}

/// Returns true when the current scope may call `class_name`'s constructor.
///
/// A fixed-class branch runs the constructor without the visibility check the generic
/// dynamic-new instruction performs (`Call to private A::__construct() from global scope`), so
/// only an accessible constructor is planned for a scalar check. PHP refuses the call before
/// checking any argument, and the generic instruction keeps that order. Mirrors the codegen
/// refusal (`constructor_visibility_refusal`): a protected constructor is callable from its
/// class's ancestors and descendants.
pub(super) fn dynamic_new_constructor_is_accessible(ctx: &LoweringContext<'_, '_>, class_name: &str) -> bool {
    let Some((owner_name, owner)) = crate::types::constructor_owner(ctx.classes, class_name) else {
        return true;
    };
    let scope = ctx.current_class.as_deref();
    match owner.method_visibilities.get(&php_symbol_key("__construct")) {
        None | Some(Visibility::Public) => true,
        Some(Visibility::Private) => scope.is_some_and(|scope| php_symbol_key(scope) == php_symbol_key(owner_name)),
        Some(Visibility::Protected) => scope.is_some_and(|scope| {
            class_extends_class(ctx, scope, owner_name) || class_extends_class(ctx, owner_name, scope)
        }),
    }
}

/// Returns the constructor signature of a class whose constructor body EIR emits, with the
/// class that declares that body.
///
/// Runtime-registered builtin classes carry no source constructor body, so a fixed-class
/// `ObjectNew` branch would reference a method symbol EIR never emits; those, classes without a
/// constructor, and classes whose constructor the current scope may not call answer `None`.
fn emitted_constructor<'a>(
    ctx: &'a LoweringContext<'_, '_>,
    class_name: &str,
    class_info: &crate::types::ClassInfo,
    constructor_key: &str,
) -> Option<(&'a FunctionSig, &'a crate::types::ClassInfo)> {
    if class_info.declaration_span == Span::dummy() {
        return None;
    }
    let (owner_name, constructor_owner) = crate::types::constructor_owner(ctx.classes, class_name)?;
    if !constructor_callable_from_scope(ctx, owner_name, constructor_owner, constructor_key) {
        return None;
    }
    let implementation = constructor_owner.method_impl_classes.get(constructor_key)
        .map(String::as_str).unwrap_or(owner_name);
    let body_owner = ctx.classes.get(implementation)?;
    if body_owner.declaration_span == Span::dummy() || !body_owner
        .method_decls
        .iter()
        .any(|method| php_symbol_key(&method.name) == constructor_key && method.has_body)
    {
        return None;
    }
    Some((constructor_owner.methods.get(constructor_key)?, body_owner))
}

/// Returns whether the current lexical class may call the constructor `owner_name` declares,
/// with the rule the generic opcode's refusal applies (`constructor_visibility_refusal`): a
/// private constructor from its own class, a protected one from a class related to it.
/// A refused class stays on the generic opcode, which throws PHP's `Error`.
fn constructor_callable_from_scope(
    ctx: &LoweringContext<'_, '_>,
    owner_name: &str,
    owner: &crate::types::ClassInfo,
    constructor_key: &str,
) -> bool {
    use crate::parser::ast::Visibility;
    let scope = ctx.current_class.as_deref();
    match owner.method_visibilities.get(constructor_key) {
        None | Some(Visibility::Public) => true,
        Some(Visibility::Private) => scope.is_some_and(|scope| php_symbol_key(scope) == php_symbol_key(owner_name)),
        Some(Visibility::Protected) => scope.is_some_and(|scope| {
            super::property_access::class_extends_class(ctx, scope, owner_name)
                || super::property_access::class_extends_class(ctx, owner_name, scope)
        }),
    }
}

/// Returns the constructor signature `new $class(...)` binds when it constructs `class_name`
/// as a fixed class: a concrete user class (not an enum, nor a class elephc declares itself,
/// whose constructor implements its own argument coercion) with an emitted, non-variadic constructor to which `args` resolve to exactly
/// one operand per declared parameter.
pub(super) fn dynamic_new_fixed_constructor<'a>(
    ctx: &'a LoweringContext<'_, '_>,
    class_name: &str,
    args: &[Expr],
) -> Option<&'a FunctionSig> {
    let class_info = ctx.classes.get(class_name)?;
    if class_info.is_abstract || class_info.is_internal || ctx.enums.contains_key(class_name)
        || php_symbol_key(class_name).starts_with("__elephc")
        || crate::codegen_support::dynamic_new::known_dynamic_new_builtin_class_names()
            .contains(&class_name)
        // A `Reflection*` subclass keeps the generic path (see `dynamic_new_scalar_guard_is_planned`).
        || class_has_reflection_owner_ancestor(ctx, class_name)
    {
        return None;
    }
    let (sig, _) = emitted_constructor(ctx, class_name, class_info, &php_symbol_key("__construct"))?;
    if sig.variadic.is_some() || args.is_empty() || !dynamic_new_args_lower_to_exact_arity(ctx, sig, args) {
        return None;
    }
    Some(sig)
}

/// Returns true when a constructor signature would reshape the source argument list.
///
/// The generic dynamic-new opcode forwards operands positionally and only selects a
/// candidate whose constructor arity matches the operand count exactly, so any named
/// argument, spread, or omitted optional parameter needs the planned path.
fn dynamic_new_args_need_planning(sig: &FunctionSig, args: &[Expr]) -> bool {
    crate::types::call_args::has_named_args(args)
        || args.iter().any(is_spread_arg)
        || sig.params.len() != args.len()
}

/// Returns true when `lower_args_with_signature` resolves this call to exactly one operand
/// per declared constructor parameter.
///
/// The fixed-class `ObjectNew` opcode is arity-exact, and the shared argument lowering falls
/// back to a raw source-order operand list for call shapes it cannot resolve (dynamic
/// associative spreads, multiple spreads, spreads that do not feed the parameter tail). Those
/// shapes must keep the generic dynamic-new opcode rather than produce a mis-arity call.
fn dynamic_new_args_lower_to_exact_arity(
    ctx: &LoweringContext<'_, '_>,
    sig: &FunctionSig,
    args: &[Expr],
) -> bool {
    let regular_param_count = crate::types::call_args::regular_param_count(sig);
    if crate::types::call_args::has_named_args(args) {
        let Ok(plan) =
            crate::types::call_args::plan_call_args_with_regular_param_count_and_assoc_spreads(
                sig,
                args,
                args[0].span,
                regular_param_count,
                false,
                true,
                &assoc_spread_sources(ctx, args),
            )
        else {
            return false;
        };
        return !plan.has_spread_args() && plan.regular_args.len() == sig.params.len();
    }
    if args.iter().any(is_spread_arg) {
        return single_trailing_indexed_spread_arg(ctx, args)
            .is_some_and(|spread_idx| spread_idx <= regular_param_count);
    }
    if args.len() > sig.params.len() {
        return false;
    }
    (args.len()..sig.params.len()).all(|index| {
        sig.defaults
            .get(index)
            .is_some_and(|default| default.is_some())
    })
}
