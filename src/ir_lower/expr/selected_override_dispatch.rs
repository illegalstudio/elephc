//! Purpose:
//! Binds an instance method call's arguments for the override the receiver's runtime class
//! selects, when that override binds them differently from the method the call names.
//!
//! Called from:
//! - `method_calls::lower_method_call`, `nullable_method_calls::lower_method_call_with_receiver`
//!   and the class fallback of `enum_interface_calls::lower_enum_interface_call`.
//!
//! Key details:
//! - Without it, a call binds every argument with the signature of the receiver's static class
//!   (its parameter types, representations and defaults), while the vtable runs the override,
//!   compiled for its own parameters: a `mixed` or `?string` override then read a value
//!   converted for `string` or a register pair it does not expect (#2467).
//! - One arm per implementing class whose binding differs from the method enclosing it in the
//!   hierarchy; arms are tested deepest first with `InstanceOf`, and each lowers the call with
//!   that class as the receiver type, so its own signature binds the arguments (defaults,
//!   parameter names, scalar checks under the caller's `strict_types`).
//! - A positional by-value argument list is evaluated once, in source order, into hidden
//!   temporaries before the ladder (PHP has already selected the method then); each arm binds
//!   those. Otherwise only the selected arm evaluates the arguments. Either way PHP's evaluation
//!   order holds, and nested calls do not multiply the ladder per arm. Classes
//!   that bind like the named method, `null` receivers and eval-declared classes keep the
//!   ordinary call in the fallback arm.

use std::collections::HashSet;

use super::*;
use super::nullable_method_calls::lower_method_call_with_receiver_direct;

/// Lowers `$o->m(...)` through per-class arms when an override binds its arguments differently.
pub(super) fn lower(
    ctx: &mut LoweringContext<'_, '_>, object: LoweredValue, method: &str,
    args: &[Expr], op: Op, expr: &Expr,
) -> Option<LoweredValue> {
    if !matches!(op, Op::MethodCall | Op::NullsafeMethodCall) { return None; }
    // By-reference result assignments and runtime unpacks keep the ordinary call shape.
    let reference_assignment = ctx.reference_call_context.as_ref()
        .is_some_and(|context| context.depth == ctx.expression_depth);
    if reference_assignment { return None; }
    let object_type = ctx.builder.value_php_type(object.value);
    let (receiver_class, _) = singular_object_class(&object_type)?;
    let receiver_class = receiver_class.to_string();
    let named = method_signature(ctx, object.value, method)?;
    let expanded = expand_static_named_spreads(&named, args);
    let args = expanded.as_deref().unwrap_or(args);
    if has_dynamic_unpack(args) { return None; }
    let arms = plan(ctx, &receiver_class, method, &named, args);
    if arms.is_empty() { return None; }
    let evaluate_first = can_evaluate_arguments_first(&named, args);
    Some(dispatch(ctx, object, method, args, op, expr, &arms, evaluate_first))
}

/// Whether the call unpacks an argument list whose shape is only known at run time.
pub(super) fn has_dynamic_unpack(args: &[Expr]) -> bool {
    args.iter().any(is_spread_arg)
        && crate::types::call_args::expand_planned_positional_spreads(args).is_none()
}

/// Rewrites `m(...['x' => $v])` as `m(x: $v)`, so each arm binds the names its method declares.
///
/// Returns `None`, which keeps the unpack as written, unless every unpack is a literal whose keys
/// are all distinct non-numeric strings, no positional argument follows one, and no name repeats
/// an argument already passed (`named` gives the positional ones their names): PHP reports those
/// calls at run time, and the ordinary lowering does so.
pub(super) fn expand_static_named_spreads(named: &FunctionSig, args: &[Expr]) -> Option<Vec<Expr>> {
    if !args.iter().any(is_spread_arg) { return None; }
    let mut supplied: HashSet<String> = HashSet::new();
    let mut seen_name = false;
    for (index, arg) in args.iter().enumerate() {
        let names = match &arg.kind {
            ExprKind::NamedArg { name, .. } => vec![name.clone()],
            ExprKind::Spread(inner) => {
                let ExprKind::ArrayLiteralAssoc(pairs) = &inner.kind else { return None; };
                let expanded = crate::types::call_args::expand_static_assoc_spread_args(
                    std::slice::from_ref(arg));
                let names = expanded.iter().map(|arg| match &arg.kind {
                    ExprKind::NamedArg { name, .. } => Some(name.clone()),
                    _ => None,
                }).collect::<Option<Vec<_>>>()?;
                // A repeated key evaluates both values but passes one: keep the array.
                if names.len() != pairs.len() { return None; }
                names
            }
            _ if seen_name => return None,
            _ => {
                supplied.extend(named.params.get(index).map(|param| param.0.clone()));
                continue;
            }
        };
        seen_name = true;
        if names.into_iter().any(|name| !supplied.insert(name)) { return None; }
    }
    Some(crate::types::call_args::expand_static_assoc_spread_args(args))
}

/// Returns the implementing classes that need their own arm, deepest first.
fn plan(
    ctx: &LoweringContext<'_, '_>, receiver_class: &str, method: &str,
    named: &FunctionSig, args: &[Expr],
) -> Vec<String> {
    let key = php_symbol_key(method);
    if key == "__construct" { return Vec::new(); }
    let receiver_key = php_symbol_key(receiver_class);
    let is_interface = ctx.interfaces.contains_key(receiver_class);
    if let Some(info) = ctx.classes.get(receiver_class) {
        // A private method is never overridden, and a final one has no override to select.
        if info.is_final || info.final_methods.contains(&key)
            || info.method_visibilities.get(&key) == Some(&crate::parser::ast::Visibility::Private)
        {
            return Vec::new();
        }
    } else if !is_interface {
        return Vec::new();
    }
    // The classes whose method body runs for some instance the receiver can hold.
    let mut implementations: Vec<String> = Vec::new();
    for (name, info) in ctx.classes.iter() {
        // Enum implementations of an interface are selected by `enum_interface_calls` first.
        if info.is_abstract || ctx.enums.contains_key(name) { continue; }
        let related = super::property_access::class_extends_class(ctx, name, receiver_class)
            || info.interfaces.iter().any(|interface| php_symbol_key(interface) == receiver_key);
        if !related || !info.methods.contains_key(&key) { continue; }
        let implementation = info.method_impl_classes.get(&key).cloned().unwrap_or_else(|| name.clone());
        if !implementations.contains(&implementation) { implementations.push(implementation); }
    }
    // Shallowest first, so each implementation is compared with the nearest arm above it.
    implementations.sort_by_key(|name| (class_depth(ctx, name), name.clone()));
    let mut arms: Vec<String> = Vec::new();
    for implementation in implementations {
        let Some(selected) = ctx.classes.get(&implementation).and_then(|info| info.methods.get(&key))
        else { continue; };
        let enclosing = arms.iter().rev()
            .find(|arm| super::property_access::class_extends_class(ctx, &implementation, arm))
            .and_then(|arm| ctx.classes.get(arm).and_then(|info| info.methods.get(&key)))
            .unwrap_or(named);
        if binds_alike(enclosing, selected, args) { continue; }
        // A by-reference parameter of another type would write a value of that type back into
        // the caller's variable, whose storage keeps the named method's type: keep the
        // ordinary call for the whole site.
        let by_ref_type_differs = selected.ref_params.iter().enumerate().any(|(index, by_ref)| {
            *by_ref && selected.params.get(index).map(|param| &param.1)
                != enclosing.params.get(index).map(|param| &param.1)
        });
        if by_ref_type_differs { return Vec::new(); }
        arms.push(implementation);
    }
    arms.reverse();
    arms
}

/// Number of ancestors of `class`.
fn class_depth(ctx: &LoweringContext<'_, '_>, class: &str) -> usize {
    let mut depth = 0;
    let mut current = ctx.classes.get(class).and_then(|info| info.parent.clone());
    while let Some(parent) = current {
        depth += 1;
        current = ctx.classes.get(parent.trim_start_matches('\\')).and_then(|info| info.parent.clone());
    }
    depth
}

/// Whether a call with `args` binds them the same way for `selected` as for `named`: the same
/// declared parameter types and representations, the same defaults for the parameters the call
/// omits (a `self::X` default names its declaring class, so only literal defaults compare
/// equal), and, when the call passes named arguments, the same parameter names.
pub(super) fn binds_alike(named: &FunctionSig, selected: &FunctionSig, args: &[Expr]) -> bool {
    let named_arguments = crate::types::call_args::has_named_args(args);
    let types = |sig: &FunctionSig| sig.params.iter().map(|(_, ty)| ty.clone()).collect::<Vec<_>>();
    if types(named) != types(selected)
        || named.param_type_exprs != selected.param_type_exprs
        || named.declared_params != selected.declared_params
        || named.ref_params != selected.ref_params
        || named.variadic.is_some() != selected.variadic.is_some()
        || named.params.len() != selected.params.len()
    {
        return false;
    }
    if named_arguments && named.params.iter().zip(&selected.params).any(|(a, b)| a.0 != b.0) {
        return false;
    }
    // Positional calls without unpacking omit only the trailing parameters.
    let supplied = if named_arguments || args.iter().any(is_spread_arg) { 0 } else { args.len() };
    named.defaults.iter().zip(&selected.defaults).skip(supplied).all(|(a, b)| match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => same_literal_default(a, b),
        _ => false,
    })
}

/// Whether two literal defaults are the same value; floats compare by bits (`-0.0` is not `0.0`).
pub(super) fn same_literal_default(a: &Expr, b: &Expr) -> bool {
    match (&a.kind, &b.kind) {
        (ExprKind::FloatLiteral(a), ExprKind::FloatLiteral(b)) => a.to_bits() == b.to_bits(),
        (ExprKind::Negate(a), ExprKind::Negate(b)) => same_literal_default(a, b),
        (ExprKind::ArrayLiteral(a), ExprKind::ArrayLiteral(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_literal_default(a, b))
        }
        _ => is_literal_default(a) && a == b,
    }
}

/// Whether the call's arguments can be evaluated once before the arms: positional, no unpacking,
/// and no by-reference parameter (whose place each arm must bind itself).
pub(super) fn can_evaluate_arguments_first(named: &FunctionSig, args: &[Expr]) -> bool {
    !crate::types::call_args::has_named_args(args)
        && !args.iter().any(is_spread_arg)
        && named.variadic.is_none()
        && !named.ref_params.iter().any(|by_ref| *by_ref)
}

/// Evaluates each non-literal argument, in source order, into a synthetic local and returns the
/// argument list reading those locals (with the original spans, so recorded scalar checks still
/// apply). The locals follow user-assignment ownership (`declare_synthetic_php_local`): each arm
/// reads them as borrowed variables, exactly like `$t = <arg>; $o->m($t)`. Each one is also
/// published as an owner of the call, so a later argument or a callee that throws frees it while
/// unwinding, before a `catch` of this function runs, as PHP does.
pub(super) fn evaluate_arguments_first(ctx: &mut LoweringContext<'_, '_>, args: &[Expr]) -> Vec<Expr> {
    let mut evaluated = Vec::with_capacity(args.len());
    for arg in args {
        if is_literal_default(arg) {
            evaluated.push(arg.clone());
            continue;
        }
        let value = lower_expr(ctx, arg);
        let ty = ctx.builder.value_php_type(value.value);
        let name = ctx.declare_synthetic_php_local(ty.clone());
        store_value_into_temp(ctx, &name, ty.clone(), value, arg.span);
        if staged_argument_needs_owner(&ty) {
            register_owned_call_operand(ctx, ctx.local_slots[&name], arg.span);
        }
        evaluated.push(Expr::new(ExprKind::Variable(name), arg.span));
    }
    // Owner records are a stack. Put the first argument on top: PHP frees arguments first to
    // last, after the call and while unwinding, and the ones still waiting stay protected when
    // an earlier destructor throws.
    let owners = staged_argument_slots(ctx, &evaluated, args).into_iter()
        .filter(|slot| staged_argument_needs_owner(&ctx.builder.local_php_type(*slot)))
        .collect::<Vec<_>>();
    if let (true, Some(last)) = (owners.len() > 1, args.last()) {
        for slot in owners.iter().rev() { unregister_owned_call_operand(ctx, *slot, last.span); }
        for slot in owners.iter().rev() { register_owned_call_operand(ctx, *slot, last.span); }
    }
    evaluated
}

/// Whether a staged argument of type `ty` owns a reference that unwinding has to release.
fn staged_argument_needs_owner(ty: &PhpType) -> bool {
    Ownership::php_type_needs_lifetime_tracking(ty) && !matches!(ty.codegen_repr(), PhpType::Buffer(_))
}

/// Releases the locals `evaluate_arguments_first` staged, once the call has returned: PHP frees
/// a call's argument values then, so a destructor or a weak reference must not see them live
/// until the caller's frame ends. `evaluated` and `args` are the staged and the source lists.
pub(super) fn release_evaluated_arguments(
    ctx: &mut LoweringContext<'_, '_>, evaluated: &[Expr], args: &[Expr], span: Span,
) {
    for slot in staged_argument_slots(ctx, evaluated, args) {
        if staged_argument_needs_owner(&ctx.builder.local_php_type(slot)) {
            unregister_owned_call_operand(ctx, slot, span);
        }
        ctx.emit_void(Op::ReleaseLocalSlot, Vec::new(), Some(Immediate::LocalSlot(slot)),
            Op::ReleaseLocalSlot.default_effects(), Some(span));
        ctx.emit_void(Op::ZeroLocalSlot, Vec::new(), Some(Immediate::LocalSlot(slot)),
            Op::ZeroLocalSlot.default_effects(), Some(span));
    }
}

/// The slots of the arguments `evaluate_arguments_first` staged, in source order.
fn staged_argument_slots(
    ctx: &LoweringContext<'_, '_>, evaluated: &[Expr], args: &[Expr],
) -> Vec<LocalSlotId> {
    evaluated.iter().zip(args).filter_map(|(staged, source)| {
        if std::ptr::eq(staged, source) || staged == source { return None; }
        let ExprKind::Variable(name) = &staged.kind else { return None; };
        ctx.local_slots.get(name).copied()
    }).collect()
}

/// A default that evaluates to the same value whichever class declares it.
fn is_literal_default(default: &Expr) -> bool {
    match &default.kind {
        ExprKind::IntLiteral(_) | ExprKind::FloatLiteral(_) | ExprKind::StringLiteral(_)
            | ExprKind::BoolLiteral(_) | ExprKind::Null => true,
        ExprKind::Negate(inner) => is_literal_default(inner),
        ExprKind::ArrayLiteral(items) => items.iter().all(is_literal_default),
        _ => false,
    }
}

/// Emits the `InstanceOf` ladder: one arm per class in `arms`, then the ordinary call.
fn dispatch(
    ctx: &mut LoweringContext<'_, '_>, object: LoweredValue, method: &str,
    args: &[Expr], op: Op, expr: &Expr, arms: &[String], evaluate_first: bool,
) -> LoweredValue {
    let span = expr.span;
    let object_type = ctx.builder.value_php_type(object.value);
    let result_type = method_call_result_type(ctx, object.value, method, op, expr);
    let result_needs_owner = Ownership::php_type_needs_lifetime_tracking(&result_type)
        && !matches!(result_type.codegen_repr(), PhpType::Buffer(_));
    let result = ctx.declare_owned_hidden_temp(result_type.clone());
    // Heap cleanup treats the slot as a pointer: zero it before an arm can throw.
    if result_needs_owner {
        ctx.emit_void(Op::ZeroLocalSlot, Vec::new(), Some(Immediate::LocalSlot(ctx.local_slots[&result])),
            Op::ZeroLocalSlot.default_effects(), Some(span));
        register_owned_call_operand(ctx, ctx.local_slots[&result], span);
    }
    let (object, owner) = root_owned_call_operand(ctx, object, span);
    let original_args = args;
    let evaluated = if evaluate_first { evaluate_arguments_first(ctx, args) } else { args.to_vec() };
    let args = evaluated.as_slice();
    let initial = ctx.initialized_slots_snapshot();
    let merge = ctx.builder.create_named_block("method.override.merge", Vec::new());
    let mut merged: Option<HashSet<LocalSlotId>> = None;
    let key = php_symbol_key(method);
    for class in arms {
        let selected = ctx.builder.create_named_block("method.override.selected", Vec::new());
        let next = ctx.builder.create_named_block("method.override.next", Vec::new());
        let data = ctx.intern_class_name(class);
        let matches = ctx.emit_value(Op::InstanceOf, vec![object.value], Some(Immediate::Data(data)),
            PhpType::Bool, Op::InstanceOf.default_effects(), Some(span));
        ctx.builder.terminate(Terminator::CondBr {
            cond: matches.value, then_target: selected, then_args: Vec::new(),
            else_target: next, else_args: Vec::new(),
        });
        ctx.builder.position_at_end(selected);
        let signature = ctx.classes.get(class).and_then(|info| info.methods.get(&key)).cloned();
        let rejected = signature.as_ref().is_some_and(|signature| {
            super::selected_method_arguments::reject_invalid_at_call_site(ctx, class, method, signature, args, span)
        });
        if !rejected {
            let ty = PhpType::Object(class.clone());
            // A boxed receiver (`?Base`) holds the object in its payload.
            let receiver = if matches!(object_type.codegen_repr(), PhpType::Object(_)) {
                let receiver = ctx.emit_value(Op::Borrow, vec![object.value], None, ty,
                    Op::Borrow.default_effects(), Some(span));
                ctx.builder.set_value_ownership(receiver.value, Ownership::Borrowed);
                receiver
            } else {
                ctx.emit_owned_value(Op::MixedUnbox, vec![object.value], None, ty.clone(),
                    Op::mixed_unbox_effects(&ty), Some(span))
            };
            let call = lower_method_call_with_receiver_direct(ctx, receiver, method, args, op, expr);
            store_value_into_temp(ctx, &result, result_type.clone(), call, span);
            branch_to(ctx, merge);
            let slots = ctx.initialized_slots_snapshot();
            merged = Some(match merged {
                Some(previous) => previous.intersection(&slots).copied().collect(),
                None => slots,
            });
        }
        ctx.builder.position_at_end(next);
        ctx.restore_initialized_slots(initial.clone());
    }
    let receiver = ctx.emit_value(Op::Borrow, vec![object.value], None, object_type,
        Op::Borrow.default_effects(), Some(span));
    ctx.builder.set_value_ownership(receiver.value, Ownership::Borrowed);
    let call = lower_method_call_with_receiver_direct(ctx, receiver, method, args, op, expr);
    store_value_into_temp(ctx, &result, result_type, call, span);
    branch_to(ctx, merge);
    let slots = ctx.initialized_slots_snapshot();
    let merged = merged.map_or_else(|| slots.clone(), |previous| previous.intersection(&slots).copied().collect());
    ctx.builder.position_at_end(merge);
    ctx.restore_initialized_slots(merged);
    if evaluate_first { release_evaluated_arguments(ctx, args, original_args, span); }
    if let Some(owner) = owner { retire_owned_call_operand(ctx, owner, span); }
    if result_needs_owner {
        unregister_owned_call_operand(ctx, ctx.local_slots[&result], span);
    }
    take_owned_temp(ctx, &result, span)
}
