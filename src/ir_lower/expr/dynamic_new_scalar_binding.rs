//! Purpose:
//! Binds the arguments of a dynamic `new $class(...)` / `new static(...)` to the declared scalar
//! parameters of the constructor the runtime class selects, with PHP's parameter rules.
//!
//! Called from:
//! - `object_construction::lower_new_dynamic` and `scoped_values::lower_new_scoped_object`.
//!
//! Key details:
//! - The class is only known at run time, so the binding happens per candidate class: one
//!   class-name arm per user class whose constructor declares an `int`, `float`, `string`,
//!   `bool`, nullable or scalar-union parameter that some argument does not already match.
//!   Each arm lowers a fixed-class `new`, whose own signature converts the argument (weak
//!   mode) or throws PHP's `TypeError` under the caller's `strict_types`, naming that class.
//! - The arguments are evaluated once, in source order, before the class-name ladder, into
//!   hidden locals. An argument some candidate must convert at run time is stored boxed
//!   (`mixed`), so every arm binds it through `Op::ScalarParamGuard` / `Op::ScalarParamBind`
//!   (`scalar_param_guards`). Refcounted locals are published call-operand owners, retired after
//!   the merge or released by the unwinder, as PHP frees a call's arguments when it returns.
//! - A site whose arguments may feed a by-reference constructor parameter keeps the ordinary
//!   lowering: a staged copy would not alias the caller's variable. So do sites inside the
//!   compiler-generated methods of internal classes, and internal classes are never arms.

use super::*;

/// Lowers `new $class(...)` (or `new static(...)` within `family`) through per-class arms when
/// some candidate constructor must bind an argument to a declared scalar at run time.
///
/// Returns the constructed object as `mixed`, or `None` (nothing emitted) when no candidate
/// needs that binding, the call unpacks arguments, or any constructor takes one by reference.
pub(super) fn lower(
    ctx: &mut LoweringContext<'_, '_>,
    name_value: LoweredValue,
    args: &[Expr],
    expr: &Expr,
    family: Option<&str>,
) -> Option<LoweredValue> {
    // Compiler-generated bodies of internal classes (the reflection preludes construct objects
    // dynamically) keep the generic opcode rather than an arm per user class.
    let internal_scope = ctx.current_class.as_deref()
        .and_then(|class| ctx.classes.get(class))
        .is_some_and(|info| info.is_internal);
    if internal_scope || args.is_empty() || args.iter().any(is_spread_arg) {
        return None;
    }
    // Any constructor the site may reach, not only the arm candidates: the generic opcode
    // would hand a by-reference parameter the staged copy instead of the caller's variable.
    let by_reference = ctx.classes.keys().any(|class| {
        constructor_signature(ctx, &Name::from(class.clone())).is_some_and(|sig| {
            argument_params(sig, args).into_iter().flatten()
                .any(|param| sig.ref_params.get(param).copied().unwrap_or(false))
        })
    });
    if by_reference {
        return None;
    }
    let eligible = eligible_constructors(ctx, args, family);
    let predicted = args.iter()
        .map(|arg| materialized_expr_type_for_merge(ctx, argument_value(arg)))
        .collect::<Vec<_>>();
    let boxed = vec![false; args.len()];
    if !eligible.iter().any(|(_, sig)| constructor_needs_binding(sig, args, &predicted, &boxed)) {
        return None;
    }
    let (evaluated, types, boxed) = evaluate_arguments_first(ctx, args, &eligible);
    let owners = staged_owner_slots(ctx, &evaluated, args, eligible.first().map(|(_, sig)| sig));
    order_staged_owners(ctx, &owners, expr.span);
    let mut candidates = eligible.iter()
        .filter(|(_, sig)| constructor_needs_binding(sig, &evaluated, &types, &boxed))
        .map(|(class, _)| class.clone())
        .collect::<Vec<_>>();
    if family.is_none() {
        for class in dynamic_new_planned_candidate_classes(ctx, &evaluated, false) {
            if !candidates.contains(&class) {
                candidates.push(class);
            }
        }
        candidates.sort();
    }
    let result = lower_new_dynamic_planned_value(ctx, name_value, &candidates, &evaluated, expr, true, family);
    // Releasing a staged argument can run a throwing destructor: root the new object first.
    let guard_result = ctx.value_is_owning_temporary(result) && !ctx.has_call_argument_guard(result.value);
    if guard_result {
        guard_descriptor_container(ctx, result, expr.span);
    }
    release_staged_owners(ctx, &owners, expr.span);
    if guard_result {
        ctx.unguard_call_argument(result.value, expr.span);
    }
    Some(result)
}

/// The user classes a dynamic `new` with `args` can construct through a fixed-class arm, with
/// their constructor signatures, in deterministic order; `family` keeps only that class and
/// its descendants (`new static`).
fn eligible_constructors(
    ctx: &LoweringContext<'_, '_>,
    args: &[Expr],
    family: Option<&str>,
) -> Vec<(String, FunctionSig)> {
    let mut eligible = ctx.classes.keys()
        .filter(|class| family.is_none_or(|base| super::property_access::class_extends_class(ctx, class, base)))
        .filter_map(|class| dynamic_new_fixed_constructor(ctx, class, args)
            .map(|sig| (class.clone(), sig.clone())))
        .collect::<Vec<_>>();
    eligible.sort_by(|a, b| a.0.cmp(&b.0));
    eligible
}

/// The value expression of an argument (a named argument's value, or the argument itself).
fn argument_value(arg: &Expr) -> &Expr {
    match &arg.kind {
        ExprKind::NamedArg { value, .. } => value,
        _ => arg,
    }
}

/// The constructor parameter each argument binds, as the shared `CallArgPlan` matches it: `None`
/// for an argument a variadic parameter collects, and for every argument of a call the planner
/// refuses (that call fails the same way whichever path lowers it).
fn argument_params(sig: &FunctionSig, args: &[Expr]) -> Vec<Option<usize>> {
    let Some(first) = args.first() else { return Vec::new(); };
    let Ok(plan) = crate::types::call_args::plan_call_args(sig, args, first.span, false, true) else {
        return vec![None; args.len()];
    };
    (0..args.len()).map(|index| plan.param_for_source(index)).collect()
}

/// Whether a constructor binds some argument differently from the generic opcode's pass-through:
/// a declared scalar parameter (`runtime_scalar_guard_param`) receiving a value of another type
/// or representation, or a boxed value, or any
/// declared, non-`mixed` parameter receiving a value this lowering boxed (`boxed`), whose
/// fixed-class arm restores the parameter's own binding.
fn constructor_needs_binding(sig: &FunctionSig, args: &[Expr], types: &[PhpType], boxed: &[bool]) -> bool {
    let params = argument_params(sig, args);
    params.iter().enumerate().any(|(index, param)| {
        let Some(param) = *param else { return false; };
        if let Some(declared) = crate::types::param_binding::runtime_scalar_guard_param(sig, param) {
            // The generic opcode passes a scalar through in its own representation, so an
            // `int` bound to `float` (or to a union's box) needs the arm's conversion too.
            return types[index].codegen_repr() != declared.codegen_repr()
                || scalar_binding_needs_runtime(declared, &types[index]);
        }
        boxed[index]
            && sig.declared_params.get(param).copied().unwrap_or(false)
            && sig.params[param].1.codegen_repr() != PhpType::Mixed
    })
}

/// Whether binding a value of static type `actual` to the declared scalar `declared` needs the
/// runtime conversion: a boxed or union value, or a scalar that is neither a member of the
/// declaration nor an `int` widened to `float` (which every binding path performs).
fn scalar_binding_needs_runtime(declared: &PhpType, actual: &PhpType) -> bool {
    let members = match declared {
        PhpType::Union(members) => members.as_slice(),
        other => std::slice::from_ref(other),
    };
    match actual {
        PhpType::Mixed | PhpType::Union(_) => true,
        PhpType::TaggedScalar => !(members.contains(&PhpType::Int) && members.contains(&PhpType::Void)),
        PhpType::False => !members.iter().any(|member| matches!(member, PhpType::Bool | PhpType::False)),
        PhpType::Int if *declared == PhpType::Float => false,
        actual => !members.contains(actual),
    }
}

/// Evaluates each argument once, in source order, into a hidden local, and returns the
/// argument list reading those locals (named arguments keep their names), with each staged
/// value's type and whether it was boxed.
///
/// A value some eligible constructor converts at run time is stored as `mixed`, so each arm's
/// binding sees the boxed value; any other value keeps its own type, and a literal no arm
/// converts is passed through unchanged. Each refcounted local is published as a call operand
/// owner: each arm borrows it, and the unwinder releases it when a constructor or a binding
/// throws, so an argument dies before the `catch` runs, as in PHP.
fn evaluate_arguments_first(
    ctx: &mut LoweringContext<'_, '_>,
    args: &[Expr],
    eligible: &[(String, FunctionSig)],
) -> (Vec<Expr>, Vec<PhpType>, Vec<bool>) {
    let mut evaluated = Vec::with_capacity(args.len());
    let mut types = Vec::with_capacity(args.len());
    let mut boxed = Vec::with_capacity(args.len());
    let params = eligible.iter().map(|(_, sig)| argument_params(sig, args)).collect::<Vec<_>>();
    for (index, arg) in args.iter().enumerate() {
        let source = argument_value(arg);
        let needs_box = |ty: &PhpType| eligible.iter().zip(&params).any(|((_, sig), params)| params[index]
            .and_then(|param| crate::types::param_binding::runtime_scalar_guard_param(sig, param))
            .is_some_and(|declared| scalar_binding_needs_runtime(declared, ty)));
        if let Some(literal) = literal_type(source) {
            if !needs_box(&literal) {
                evaluated.push(arg.clone());
                types.push(literal);
                boxed.push(false);
                continue;
            }
        }
        let value = lower_expr(ctx, source);
        let actual = ctx.builder.value_php_type(value.value);
        let box_value = needs_box(&actual) && !matches!(actual, PhpType::Mixed);
        let ty = if box_value || matches!(actual, PhpType::Union(_)) { PhpType::Mixed } else { actual };
        let name = ctx.declare_hidden_temp(ty.clone());
        store_value_into_temp(ctx, &name, ty.clone(), value, source.span);
        if Ownership::php_type_needs_lifetime_tracking(&ty) {
            register_owned_call_operand(ctx, ctx.local_slots[&name], source.span);
        }
        let read = Expr::new(ExprKind::Variable(name), source.span);
        evaluated.push(match &arg.kind {
            ExprKind::NamedArg { name, .. } => Expr::new(
                ExprKind::NamedArg { name: name.clone(), value: Box::new(read) },
                arg.span,
            ),
            _ => read,
        });
        types.push(ty);
        boxed.push(box_value);
    }
    (evaluated, types, boxed)
}

/// The PHP type of a scalar literal argument (a `null` literal is lowered and staged like any
/// other value).
fn literal_type(expr: &Expr) -> Option<PhpType> {
    Some(match &expr.kind {
        ExprKind::IntLiteral(_) => PhpType::Int,
        ExprKind::FloatLiteral(_) => PhpType::Float,
        ExprKind::StringLiteral(_) => PhpType::Str,
        ExprKind::BoolLiteral(_) => PhpType::Bool,
        _ => return None,
    })
}

/// The slots of the refcounted arguments `evaluate_arguments_first` staged, in the order PHP
/// frees them: the constructor's parameter order, which named arguments can make differ from the
/// source order. `signature` is that of the first constructor the call can bind, so constructors
/// that declare the same names in another order still free them in this one's order.
fn staged_owner_slots(
    ctx: &LoweringContext<'_, '_>, evaluated: &[Expr], args: &[Expr], signature: Option<&FunctionSig>,
) -> Vec<crate::ir::LocalSlotId> {
    let params = signature.map(|sig| argument_params(sig, args));
    let mut slots = evaluated.iter().zip(args).enumerate().filter_map(|(index, (staged, source))| {
        if staged == source {
            return None;
        }
        let ExprKind::Variable(name) = &argument_value(staged).kind else { return None; };
        if !Ownership::php_type_needs_lifetime_tracking(&ctx.local_type(name)) {
            return None;
        }
        let param = params.as_ref().and_then(|params| params[index]).unwrap_or(usize::MAX);
        Some(((param, index), ctx.local_slots.get(name).copied()?))
    }).collect::<Vec<_>>();
    slots.sort_by_key(|(order, _)| *order);
    slots.into_iter().map(|(_, slot)| slot).collect()
}

/// Republishes the staged owners so that the first one PHP frees is on top of the owner stack:
/// unwinding then frees them in that order, and the ones still waiting stay protected when an
/// earlier destructor throws.
fn order_staged_owners(ctx: &mut LoweringContext<'_, '_>, owners: &[crate::ir::LocalSlotId], span: Span) {
    if owners.len() < 2 {
        return;
    }
    // A pop removes the newest record whichever slot it names.
    for slot in owners {
        unregister_owned_call_operand(ctx, *slot, span);
    }
    for slot in owners.iter().rev() {
        register_owned_call_operand(ctx, *slot, span);
    }
}

/// Retires the owners `order_staged_owners` published, once the construction returned: PHP frees
/// a call's argument values then, so a destructor must not see them live until the caller's
/// frame ends.
fn release_staged_owners(ctx: &mut LoweringContext<'_, '_>, owners: &[crate::ir::LocalSlotId], span: Span) {
    for slot in owners {
        retire_owned_call_operand(ctx, *slot, span);
    }
}
