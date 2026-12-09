//! Purpose:
//! General call argument lowering and parameter storage coercion.
//!
//! Called from:
//! - `crate::ir_lower::expr`.
//!
//! Key details:
//! - Preserves source-order evaluation, EIR typing, effects, and ownership contracts.

use super::*;
use crate::ir_lower::context::{DeferredObjectParamCheck, ReferencePropertyGuard};

/// Lowers positional/named/spread call arguments in source order.
pub(super) fn lower_args(ctx: &mut LoweringContext<'_, '_>, args: &[Expr]) -> Vec<crate::ir::ValueId> {
    args.iter()
        .enumerate()
        .map(|(index, arg)| {
            let value = lower_expr(ctx, arg);
            if index + 1 < args.len() {
                root_evaluated_call_argument(ctx, value, arg.span).value
            } else {
                value.value
            }
        })
        .collect()
}

/// Boxes an array_walk receiver whose elements need the boxed walker.
///
/// `array_walk()` and `array_walk_recursive()` take `mixed &$array`. Their static callback path
/// handles one-word scalar elements, while object or nested-container elements are only
/// representable through the boxed runtime walker. Widening the local to a boxed `Mixed` value
/// keeps the same PHP value and lets the walker mutate it and publish the result back.
pub(super) fn box_heap_element_array_local(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    span: crate::span::Span,
) {
    if ctx.is_ref_bound_local(name) {
        return;
    }
    let source_ty = ctx.local_type(name).codegen_repr();
    let element_ty = match &source_ty {
        PhpType::Array(element) => element.codegen_repr(),
        PhpType::AssocArray { value: element, .. } => element.codegen_repr(),
        _ => return,
    };
    if !matches!(
        element_ty,
        PhpType::Object(_)
            | PhpType::Array(_)
            | PhpType::AssocArray { .. }
            | PhpType::Union(_)
            | PhpType::Callable
    ) {
        return;
    }
    let loaded = ctx.load_local(name, Some(span));
    let boxed = ctx.emit_owned_value(
        Op::MixedBox,
        vec![loaded.value],
        None,
        PhpType::Mixed,
        Op::MixedBox.default_effects(),
        Some(span),
    );
    let slot = ctx.declare_local(name, PhpType::Mixed);
    ctx.builder.widen_local_storage_type(slot, PhpType::Mixed);
    ctx.set_local_type(name, PhpType::Mixed);
    ctx.set_local_logical_type(name, PhpType::Mixed);
    ctx.store_local(name, boxed, PhpType::Mixed, Some(span));
}

/// Lowers one argument while applying by-reference storage normalization from a signature.
pub(super) fn lower_arg_with_signature(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    arg: &Expr,
) -> crate::ir::ValueId {
    let value = lower_signature_argument(ctx, sig, index, arg);
    if sig.ref_params.get(index).copied().unwrap_or(false) {
        root_reference_value_view(ctx, value, arg.span);
        define_by_ref_bound_variable(ctx, arg);
    }
    value
}

/// Binding a bare variable to a by-reference parameter defines it, as in php (`preg_match($p,
/// $s, $m)` leaves `$m` set even when the callee never writes it).
///
/// Paths that pass the slot without any store or promotion (an array output handed over as its
/// raw container) emitted nothing the builder could read as a definition, so a tracked
/// variable's run-time flag stayed clear and the read after the call warned `Undefined
/// variable` (Symfony Yaml's `Parser::doParse`, `self::preg_match(.., $values)`).
fn define_by_ref_bound_variable(ctx: &mut LoweringContext<'_, '_>, arg: &Expr) {
    let mut place = arg;
    while let ExprKind::NamedArg { value, .. } = &place.kind {
        place = value;
    }
    let ExprKind::Variable(name) = &place.kind else {
        return;
    };
    if let Some(slot) = ctx.local_slots.get(name).copied() {
        ctx.note_slot_initialized(slot);
        crate::ir_lower::local_definedness::note_bound_by_reference(ctx, name);
    }
}

/// Normalizes one argument while allowing recursive rewrites of addressable places.
fn lower_signature_argument(
    ctx: &mut LoweringContext<'_, '_>, sig: &FunctionSig, index: usize, arg: &Expr,
) -> crate::ir::ValueId {
    // Taken first: only this argument's own binding may be deferred, never a nested call's.
    let defer_binding = std::mem::take(&mut ctx.defer_arg_binding);
    if sig.ref_params.get(index).copied().unwrap_or(false)
        && index < crate::types::call_args::regular_param_count(sig)
        && ctx.call_argument_evaluation_scopes.last().is_some_and(|scope|
            scope.live_property_reference_arguments && scope.expression_depth == ctx.expression_depth)
        && sig.params.get(index).is_some_and(|(_, ty)|
            super::ref_place_args::live_mixed_property_argument(ctx, arg, ty))
    {
        let alias = ctx.declare_synthetic_php_local(PhpType::Mixed);
        let owner = ctx.declare_ref_cell_owner(&alias, PhpType::Mixed);
        ctx.builder.mark_reference_argument_owner(owner);
        // Receiver cleanup can throw after the cell binds, including into a same-frame catch.
        publish_scoped_ref_receiver_alias(ctx, &alias, arg.span);
        lower_ref_assign_property(ctx, &alias, arg, arg.span);
        let variable = Expr::new(ExprKind::Variable(alias), arg.span);
        return lower_arg_with_signature(ctx, sig, index, &variable);
    }
    if sig.ref_params.get(index).copied().unwrap_or(false)
        && is_native_selection_reference_argument(ctx, arg)
    {
        let alias = stage_native_selection_reference(ctx, arg);
        let variable = Expr::new(ExprKind::Variable(alias), arg.span);
        return lower_arg_with_signature(ctx, sig, index, &variable);
    }
    // Named-argument wrappers are planner metadata, and `@` only changes diagnostics: the
    // storage place underneath is what the by-reference property and array-element rewrites
    // must see, while the argument itself still has to be lowered with suppression intact.
    let (place_arg, suppressed) = ref_argument_place(arg);
    let mut guarded_place: Option<Expr> = None;
    // PHP checks a property reference against a declared by-reference parameter at the call
    // boundary, after evaluating the place, and raises its argument `TypeError` before the
    // callee body runs. The checker recorded the declared parameter type, so read the property
    // once, test its CURRENT value strictly, and only continue to the ordinary copy-in/out
    // argument path when that value satisfies the parameter. A declared union may hold a
    // compatible member even though its static type also includes incompatible ones.
    if sig.ref_params.get(index).copied().unwrap_or(false) {
        let throw_site = ctx
            .throw_access_sites
            .get(&(ctx.loop_storage_scope.clone(), place_arg.span))
            .cloned();
        if let Some(info) = throw_site {
            if let ThrowAccessKind::ReferenceArgumentType {
                prefix,
                expected,
                conditional,
                coerces_weakly,
                given,
            } = &info.kind
            {
                if !*conditional {
                    // A concrete property type that cannot satisfy the parameter has no
                    // compatible current value. Read the place for its side effects now, but
                    // record the throw for the call's post-evaluation pass: PHP runs every
                    // later argument first. The pointer placeholder only satisfies EIR typing.
                    let read = lower_expr(ctx, place_arg);
                    crate::ir_lower::ownership::release_if_owned(
                        ctx,
                        read,
                        Some(place_arg.span),
                    );
                    let guard = crate::ir_lower::context::PendingPropertyTypeGuard {
                        place: None,
                        prefix: prefix.clone(),
                        expected: expected.clone(),
                        coerces_weakly: false,
                        temp: None,
                        callee_temp: None,
                        callee_temp_ty: None,
                        span: place_arg.span,
                        unconditional_message: Some(format!("{prefix}{given} given")),
                        param_index: index,
                    };
                    if !defer_property_type_guard(ctx, guard.clone()) {
                        emit_property_type_guard(ctx, &guard);
                    }
                    return ctx
                        .emit_value(
                            Op::ConstI64,
                            Vec::new(),
                            Some(Immediate::I64(0)),
                            PhpType::Pointer(None),
                            Op::ConstI64.default_effects(),
                            Some(place_arg.span),
                        )
                        .value;
                }
                // Stabilize the receiver once, so the call-boundary re-read cannot repeat
                // a side effect from a nested receiver expression.
                let place = super::ref_place_args::stabilize_property_receiver_place(ctx, place_arg);
                guarded_place = Some(place.clone());
                let read = lower_expr(ctx, &place);
                // The snapshot is boxed: a later argument may replace the property with a
                // value of another type, which is exactly what the call-boundary check
                // must see.
                let temp = ctx.declare_synthetic_php_local(PhpType::Mixed);
                store_value_into_temp(ctx, &temp, PhpType::Mixed, read, place_arg.span);
                let guard = crate::ir_lower::context::PendingPropertyTypeGuard {
                    place: Some(place),
                    prefix: prefix.clone(),
                    expected: expected.clone(),
                    coerces_weakly: *coerces_weakly,
                    temp: Some(temp),
                    callee_temp: None,
                    callee_temp_ty: None,
                    span: place_arg.span,
                    unconditional_message: None,
                    param_index: index,
                };
                if !defer_property_type_guard(ctx, guard.clone()) {
                    emit_property_type_guard(ctx, &guard);
                }
            }
        }
    }
    if sig.ref_params.get(index).copied().unwrap_or(false)
        && matches!(&place_arg.kind, ExprKind::ArrayAccess { array, .. }
            if instance_object_class_for_ir(ctx, array)
                .is_some_and(|class| class.eq_ignore_ascii_case("WeakMap")))
    {
        let alias = ctx.declare_synthetic_php_local(PhpType::Mixed);
        lower_ref_assign_array_elem(ctx, &alias, place_arg, place_arg.span);
        publish_scoped_ref_receiver_alias(ctx, &alias, place_arg.span);
        let variable = Expr::new(ExprKind::Variable(alias), place_arg.span);
        return lower_arg_with_signature(ctx, sig, index, &variable);
    }
    if sig.ref_params.get(index).copied().unwrap_or(false)
        && matches!(
            &place_arg.kind,
            ExprKind::ArrayAccess { array, .. }
                if !matches!(&array.kind, ExprKind::Variable(_))
        )
    {
        if let Some((alias, aliases)) = prepare_scoped_addressable_ref_array_receiver(ctx, place_arg) {
            let value = lower_arg_with_signature(ctx, sig, index, &alias);
            retire_scoped_ref_receiver_aliases(ctx, &aliases);
            return value;
        }
    }
    if sig.ref_params.get(index).copied().unwrap_or(false)
        && property_argument_is_declared(ctx, place_arg)
        && !typed_property_cell_is_the_argument(ctx, sig, index, place_arg)
    {
        // A property's slot stores the property's own representation, so the cell cannot be
        // shared with a `mixed` parameter. Evaluate the receiver once, hand the callee a
        // temporary whose storage matches the parameter (boxed `Mixed` for mixed/union
        // parameters), and write the temporary back through the typed property store.
        let place = guarded_place
            .take()
            .unwrap_or_else(|| super::ref_place_args::stabilize_property_receiver_place(ctx, place_arg));
        // PHP binds the property for WRITE: a null receiver raises its modification Error
        // before the callee, and only then is the current value checked against the
        // parameter. Select that receiver in write context so intermediate null hops do not
        // degrade into read warnings.
        if let ExprKind::PropertyAccess { object, property } = &place.kind {
            let receiver = super::property_access::write_select::lower_property_write_receiver(
                ctx,
                object,
            );
            crate::ir_lower::stmt::property_write_receiver::guard_write_receiver_not_null(
                ctx,
                receiver,
                property,
                place_arg.span,
            );
            crate::ir_lower::ownership::release_if_owned(ctx, receiver, Some(place_arg.span));
        }
        let read_target = if suppressed {
            Expr::new(ExprKind::ErrorSuppress(Box::new(place.clone())), arg.span)
        } else {
            place.clone()
        };
        let read = lower_expr(ctx, &read_target);
        // An untyped parameter is represented as the argument's inferred type in
        // `sig.params`, but PHP gives the callee a boxed Mixed cell for it. Use Mixed so a
        // concrete property is staged through the boxed-temporary write-back path.
        let param_ty = if sig.declared_params.get(index).copied().unwrap_or(true) {
            sig.params
                .get(index)
                .map(|(_, ty)| ty.codegen_repr())
                .unwrap_or(PhpType::Mixed)
        } else {
            PhpType::Mixed
        };
        let temp_ty = match param_ty {
            PhpType::Mixed | PhpType::Union(_) => PhpType::Mixed,
            concrete => concrete,
        };
        let temp = ctx.declare_synthetic_php_local(temp_ty.clone());
        // The call-boundary guard must refresh the very temporary the callee receives:
        // PHP binds the live property, so a later argument's write is what the callee sees.
        if let Some(scope) = ctx.call_argument_evaluation_scopes.last_mut() {
            if let Some(guard) = scope
                .pending_property_type_guards
                .iter_mut()
                .rev()
                .find(|guard| guard.span == place_arg.span && guard.callee_temp.is_none())
            {
                guard.callee_temp = Some(temp.clone());
                guard.callee_temp_ty = Some(temp_ty.clone());
            }
        }
        // The property may hold a wider value than the parameter representation (an untyped
        // slot coerced to `int`, `string` or a class). Convert before publishing the
        // temporary the callee and the write-back share. A bool target needs PHP truthiness,
        // not the merge-temp integer cast: `"x"` is true and `"0.0"` is false.
        let read = if temp_ty.codegen_repr() == PhpType::Bool {
            super::unary_logic::lower_truthy_bool(ctx, read, Some(place_arg.span))
        } else {
            super::merge_temps::coerce_value_for_temp(ctx, read, &temp_ty, place_arg.span)
        };
        ctx.store_local(&temp, read, temp_ty, Some(place_arg.span));
        let variable = Expr::new(ExprKind::Variable(temp.clone()), place_arg.span);
        let value = lower_arg_with_signature(ctx, sig, index, &variable);
        let details = match &place.kind {
            ExprKind::PropertyAccess { object, property } => receiver_class_name(ctx, object)
                .map(|class| {
                    let (class_name, declared) =
                        match declared_property_type(ctx, &class, property) {
                            Some((declaring, ty)) => (declaring, Some(ty)),
                            None => (class, None),
                        };
                    (class_name, property.clone(), declared)
                }),
            _ => None,
        };
        if let Some((class_name, property, declared)) = details {
            ctx.reference_property_guards.push(ReferencePropertyGuard {
                temp,
                place,
                class_name,
                property,
                declared,
            });
        }
        return value;
    }
    if let Some(value) = lower_by_ref_property_arg_with_signature(ctx, sig, index, place_arg) {
        return value;
    }
    if let Some(value) = lower_global_storage_ref_arg(ctx, sig, index, place_arg) {
        return value;
    }
    if let Some(value) = lower_by_ref_array_element_arg_with_signature(ctx, sig, index, place_arg) {
        return value;
    }
    if let Some(value) = lower_by_ref_array_arg_with_signature(ctx, sig, index, place_arg) {
        return value;
    }
    // PHP binds an undefined variable passed to a boxed by-reference parameter as a null
    // reference cell before the call; leaving the frame slot uninitialized crashes the callee.
    if sig.ref_params.get(index).copied().unwrap_or(false)
        && sig
            .params
            .get(index)
            .is_some_and(|(_, ty)| ty.codegen_repr() == PhpType::Mixed)
    {
        if let ExprKind::Variable(name) = &arg.kind {
            let uninitialized = ctx
                .local_slots
                .get(name)
                .is_none_or(|slot| !ctx.slot_is_initialized(*slot));
            if uninitialized && !ctx.local_uses_global_storage(name) {
                let null = crate::ir_lower::expr::scalar_literals::lower_boxed_null(ctx, arg);
                ctx.store_local(name, null, PhpType::Mixed, Some(arg.span));
                ctx.promote_local_mixed_ref_cell(name, Some(arg.span));
            }
        }
    }
    guard_boxed_object_reference_argument(ctx, sig, index, place_arg);
    promote_boxed_reference_local_argument(ctx, sig, index, place_arg);
    promote_reference_return_local_argument(ctx, sig, index, place_arg);
    // A property by-reference rewrite stages `$temp = <place>` as the argument so the read
    // happens at this argument's source position. Execute that assignment now, then pass the
    // hidden local's storage exactly like an ordinary variable argument.
    if sig.ref_params.get(index).copied().unwrap_or(false) {
        if let ExprKind::Assignment { target, .. } = &place_arg.kind {
            if let ExprKind::Variable(name) = &target.kind {
                if name.starts_with(crate::names::SYNTHETIC_PLACE_LOCAL_STEM) {
                    let assigned = lower_expr(ctx, arg);
                    if ctx.value_is_owning_temporary(assigned) {
                        crate::ir_lower::ownership::release_if_owned(ctx, assigned, Some(arg.span));
                    }
                    let variable = Expr::new(ExprKind::Variable(name.clone()), place_arg.span);
                    return lower_arg_with_signature(ctx, sig, index, &variable);
                }
            }
        }
    }
    note_by_ref_argument_param_slot(ctx, sig, index, place_arg);
    if let Some(lowered) = lower_tracked_callable_array_param(ctx, sig, index, place_arg) {
        return lowered.value;
    }
    let reference_local = sig.ref_params.get(index).copied().unwrap_or(false)
        .then(|| local_values::lower_reference_local(ctx, place_arg)).flatten();
    let lowered = reference_local.unwrap_or_else(|| match sig.params.get(index) {
        Some((_, param_ty)) => lower_expr_for_parameter(
            ctx, arg, param_ty, super::integer_destinations::parameter_is_source_typed(sig, index),
        ),
        None => lower_expr(ctx, arg),
    });
    record_pointer_reference_argument(ctx, sig, index, arg);
    if defer_binding && binding_may_throw(ctx, sig, index, lowered) {
        // php evaluates every argument first and binds them in the callee: the caller binds this
        // one after the last argument (see `bind_deferred_arguments`).
        ctx.pending_arg_binding = Some(lowered);
        return lowered.value;
    }
    coerce_scalar_arg_to_param_storage(ctx, sig, index, lowered, arg).value
}

/// Whether binding `value` to the declared by-value parameter `index` can raise a `TypeError`
/// at run time: a declared parameter whose type differs from the value's own. A value that
/// already has the parameter's type (every well-typed call) binds without a check.
fn binding_may_throw(
    ctx: &LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    value: LoweredValue,
) -> bool {
    let Some((_, param_ty)) = sig.params.get(index) else {
        return false;
    };
    if sig.ref_params.get(index).copied().unwrap_or(false)
        || !sig.declared_params.get(index).copied().unwrap_or(false)
        || index >= crate::types::call_args::regular_param_count(sig)
        || *param_ty == PhpType::Mixed
    {
        return false;
    }
    ctx.builder.value_php_type(value.value) != *param_ty
}

/// Lowers one by-value argument of a call whose later arguments run code: when its binding can
/// throw, the binding is split off and returned with the evaluated (rooted) value, to be applied
/// by [`bind_deferred_arguments`] once every argument has been evaluated.
fn lower_arg_deferring_binding(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    arg: &Expr,
    later_args_run_code: bool,
) -> (crate::ir::ValueId, bool) {
    let by_value = !sig.ref_params.get(index).copied().unwrap_or(false);
    ctx.defer_arg_binding = by_value;
    ctx.pending_arg_binding = None;
    let value = lower_arg_with_signature_options(ctx, sig, index, arg, false);
    ctx.defer_arg_binding = false;
    match ctx.pending_arg_binding.take() {
        Some(pending) => {
            // The unbound value must survive the later arguments' evaluation and the code of
            // the bindings applied before its own (a string result is not stable across them).
            // A plain variable read stays alive in its own slot, and literal arguments after it
            // run no code that could reassign it (7f0fa31c8d: such an argument pins nothing), so
            // only a value another expression produced needs the root.
            let mut place = arg;
            while let ExprKind::NamedArg { value, .. } = &place.kind {
                place = value;
            }
            if !later_args_run_code && matches!(place.kind, ExprKind::Variable(_)) {
                return (pending.value, true);
            }
            // A later argument can overwrite a borrowed local without naming it (a reference
            // or global alias, `use (&$x)`, `$$n`, `extract()`, an include), so every borrowed
            // load is pinned whenever a later argument runs code. The pin retires with the
            // call's owners, and a variable-less catch releases its exception at the end of
            // its body, so a refusal does not delay the value's release.
            let rooted = pin_evaluated_call_argument(ctx, pending, arg.span);
            (rooted.value, true)
        }
        None => (value, false),
    }
}

/// Binds the arguments whose binding was deferred, in parameter order, once every argument has
/// been evaluated.
fn bind_deferred_arguments(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    args: &[Expr],
    operands: &mut [crate::ir::ValueId],
    deferred: &[bool],
) {
    for (index, is_deferred) in deferred.iter().enumerate() {
        if !*is_deferred {
            continue;
        }
        let lowered = lowered_value_from_id(ctx, operands[index]);
        // php prints every argument in the callee's frame. Only the arguments the caller wrote
        // appear: omitted defaults and the hidden tail do not.
        let written = deferred.len();
        ctx.binding_trace = (written > 1).then(|| (operands[..written].to_vec(), index));
        let bound = coerce_scalar_arg_to_param_storage(ctx, sig, index, lowered, &args[index]);
        ctx.binding_trace = None;
        // A later binding's failure lists this bound value in the frame: keep it alive until
        // the call (a converted string may borrow storage the conversion released).
        // A plain variable that binding left as it was stays alive in its slot, and literals
        // after it run no code that could reassign it (7f0fa31c8d), so it needs no root.
        let mut place = &args[index];
        while let ExprKind::NamedArg { value, .. } = &place.kind {
            place = value;
        }
        let unchanged_variable = bound.value == operands[index]
            && matches!(place.kind, ExprKind::Variable(_))
            && arguments_run_no_code(&args[index + 1..]);
        operands[index] = if written > 1 && index + 1 < written && !unchanged_variable {
            root_evaluated_call_argument(ctx, bound, args[index].span).value
        } else {
            bound.value
        };
    }
}

/// Shares the checker's XML selection classification before any argument is evaluated.
pub(super) fn is_native_selection_reference_argument(
    ctx: &LoweringContext<'_, '_>, arg: &Expr,
) -> bool {
    if let ExprKind::NamedArg { value, .. } = &arg.kind {
        return is_native_selection_reference_argument(ctx, value);
    }
    let Some(receiver) = crate::types::param_binding::native_selection_reference_receiver(arg) else {
        return false;
    };
    let source = super::array_cast_source::array_cast_source_type_for_ir(ctx, receiver);
    let checked = ctx.member_receiver_types.get(&(ctx.loop_storage_scope.clone(), arg.span))
        .and_then(Option::as_ref).unwrap_or(&source);
    crate::types::param_binding::native_selection_reference_receiver_type(checked, ctx.classes)
        || is_native_selection_reference_argument(ctx, receiver)
}

/// Includes erased receivers whose native family must be selected at the argument's runtime position.
pub(super) fn may_be_native_selection_reference_argument(ctx: &LoweringContext<'_, '_>, arg: &Expr) -> bool {
    if let ExprKind::NamedArg { value, .. } = &arg.kind {
        return may_be_native_selection_reference_argument(ctx, value);
    }
    if is_native_selection_reference_argument(ctx, arg) { return true; }
    // An element or property handed to a callable resolved only at run time may bind by
    // reference whatever its receiver is (`$bump($rows[0])` writes the element), so it asks the
    // callable's passing mode; the reference edge binds the place.
    if matches!(&arg.kind, ExprKind::ArrayAccess { .. } | ExprKind::PropertyAccess { .. }
        | ExprKind::DynamicPropertyAccess { .. } | ExprKind::StaticPropertyAccess { .. }) {
        return true;
    }
    if !ctx.classes.contains_key("SimpleXMLElement") { return false; }
    let Some(receiver) = crate::types::param_binding::native_selection_reference_receiver(arg) else { return false; };
    let ty = super::array_cast_source::array_cast_source_type_for_ir(ctx, receiver);
    // A receiver that is statically a PHP array (a bare `array` parameter included) is never a
    // SimpleXML view: its elements are plain values, so no passing-mode query is needed.
    if type_is_statically_array(&ty) { return false; }
    matches!(ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_))
        || singular_object_class(&ty).is_some_and(|(class, _)| class.is_empty() || ctx.interfaces.contains_key(class))
        || may_be_native_selection_reference_argument(ctx, receiver)
}

/// Whether `ty` can only hold PHP arrays (list or hash), allowing absent values.
///
/// A bare `array` declaration reaches lowering as a union of the two array storages, which the
/// erased-receiver test would otherwise mistake for a possible SimpleXML family.
fn type_is_statically_array(ty: &PhpType) -> bool {
    match ty {
        PhpType::Array(_) | PhpType::AssocArray { .. } => true,
        PhpType::Union(members) => members.iter().any(type_is_statically_array)
            && members.iter().all(|member| matches!(member, PhpType::Void | PhpType::Never)
                || type_is_statically_array(member)),
        _ => false,
    }
}

/// Moves the selected view into a scoped reference cell so no old-value lease spans the call.
pub(super) fn stage_native_selection_reference(
    ctx: &mut LoweringContext<'_, '_>, arg: &Expr,
) -> String {
    let mut selection = arg;
    while let ExprKind::NamedArg { value, .. } = &selection.kind { selection = value; }
    let lowered = property_access::lower_property_reference_receiver(ctx, selection);
    let alias = ctx.declare_synthetic_php_local(PhpType::Mixed);
    store_value_into_temp(ctx, &alias, PhpType::Mixed, lowered, arg.span);
    ctx.promote_local_mixed_ref_cell(&alias, Some(arg.span));
    publish_scoped_ref_receiver_alias(ctx, &alias, arg.span);
    alias
}

/// Strips planner named-argument wrappers and `@` from a by-reference argument, reporting
/// whether the original expression was error-suppressed.
fn ref_argument_place(arg: &Expr) -> (&Expr, bool) {
    let mut current = arg;
    let mut suppressed = false;
    loop {
        match &current.kind {
            ExprKind::NamedArg { value, .. } => current = value,
            ExprKind::ErrorSuppress(value) => {
                suppressed = true;
                current = value;
            }
            _ => return (current, suppressed),
        }
    }
}

/// Records a local passed to a pointer by-reference parameter for the final storage check.
fn record_pointer_reference_argument(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    arg: &Expr,
) {
    if !sig.ref_params.get(index).copied().unwrap_or(false) {
        return;
    }
    let Some((_, param_ty)) = sig.params.get(index) else {
        return;
    };
    if !matches!(param_ty.codegen_repr(), PhpType::Pointer(_)) {
        return;
    }
    // `@$x` and `p: $x` still bind `$x`'s own storage.
    let mut place = arg;
    while let ExprKind::NamedArg { value, .. } | ExprKind::ErrorSuppress(value) = &place.kind {
        place = value;
    }
    if let ExprKind::Variable(name) = &place.kind {
        retype_local_for_pointer_reference(ctx, name, param_ty);
        ctx.record_pointer_reference_binding(name, place.span, param_ty);
    }
}

/// Gives a plain frame local bound to a pointer by-reference parameter a pointer-word type.
///
/// The callee reads and writes a raw pointer word through the reference. A local that holds only
/// `null` leaves the call as the parameter's `?ptr<T>` (the callee may store an address, which
/// is also the type the checker records for it), and one that holds a packed record address
/// becomes that record's `ptr<T>`. The retype widens the frame slot to a pointer word, where a
/// `null` already stored is address 0 (`pointer_word_storage` in `crate::ir::builder`). Pointer
/// locals keep their own type, and a global, static or reference-bound name keeps its storage,
/// which `LoweringContext::refuse_pointer_reference_bindings` then refuses.
fn retype_local_for_pointer_reference(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    param_ty: &PhpType,
) {
    if !ctx.local_is_plain_frame_slot(name) {
        return;
    }
    let retyped = match ctx.local_type(name) {
        PhpType::Void | PhpType::Never if crate::types::is_nullable_pointer_type(param_ty) => {
            param_ty.clone()
        }
        PhpType::Packed(class) => PhpType::Pointer(Some(class)),
        _ => return,
    };
    ctx.set_local_type(name, retyped);
}

/// Records a by-value parameter passed by reference, so the frame owns what the callee replaces.
fn note_by_ref_argument_param_slot(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    arg: &Expr,
) {
    if !sig.ref_params.get(index).copied().unwrap_or(false) {
        return;
    }
    let ExprKind::Variable(name) = &arg.kind else {
        return;
    };
    if let Some(slot) = ctx.local_slots.get(name).copied() {
        ctx.builder.note_by_ref_argument_param_slot(slot);
    }
}

/// Captures a by-value runtime-parser argument while preserving by-reference places.
pub(super) fn lower_arg_with_signature_options(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    arg: &Expr,
    capture_values: bool,
) -> crate::ir::ValueId {
    if !capture_values {
        return lower_arg_with_signature(ctx, sig, index, arg);
    }
    if sig.ref_params.get(index).copied().unwrap_or(false) {
        promote_captured_reference_argument(ctx, arg);
        return lower_arg_with_signature(ctx, sig, index, arg);
    }
    let lowered = lower_expr(ctx, arg);
    capture_call_argument_value(ctx, lowered, index, arg.span).value
}

/// Promotes a runtime-parser output local at its source-order argument evaluation point.
/// The managed reference retains storage identity without capturing the previous PHP value.
pub(super) fn promote_captured_reference_argument(ctx: &mut LoweringContext<'_, '_>, arg: &Expr) {
    match &arg.kind {
        ExprKind::Variable(name) => {
            let was_ref_bound = ctx.is_ref_bound_local(name);
            ctx.promote_local_mixed_ref_cell(name, Some(arg.span));
            if was_ref_bound {
                // A previous branch can mark the local without promoting every incoming path.
                ctx.promote_local_ref_cell(name, Some(arg.span));
            }
        },
        ExprKind::NamedArg { value, .. } => promote_captured_reference_argument(ctx, value),
        _ => {},
    }
}

/// Prepares a write-only output in source order without changing later pre-call reads.
///
/// A local the function has not mentioned yet starts as an empty array of the output type, so
/// its frame slot holds that type from its first store, exactly as if the source had assigned
/// `[]` before the call. The checker types the output by `output_type` after the call; a boxed
/// `Mixed` cell here would hand typed array consumers (`array_unique($m)`, `array_map(..., $m)`)
/// a box where they expect the array itself. The one observable difference from PHP is a pattern
/// that fails to compile: such an output then reads as `[]` instead of staying unset.
pub(super) fn prepare_captured_output_argument(
    ctx: &mut LoweringContext<'_, '_>, arg: &Expr, output_type: &PhpType,
) -> Option<(String, PhpType)> {
    let ExprKind::Variable(name) = &arg.kind else { return None; };
    let previous = ctx.local_type(name);
    if ctx.local_slots.get(name).is_some_and(|slot| ctx.slot_is_initialized(*slot)) {
        // Existing aliases already share the final boxed frame representation.
        // Reboxing their payload here would replace that shared cell's value.
        if previous.codegen_repr() != output_type.codegen_repr() {
            ctx.set_local_type(name, PhpType::Mixed);
        }
        Some((name.clone(), previous))
    } else if matches!(output_type, PhpType::Array(_)) && ctx.is_unseen_frame_local(name) {
        let empty = ctx.emit_owned_value(
            Op::ArrayNew, Vec::new(), Some(Immediate::Capacity(0)), output_type.clone(),
            Op::ArrayNew.default_effects(), Some(arg.span),
        );
        ctx.store_local(name, empty, output_type.clone(), Some(arg.span));
        Some((name.clone(), output_type.clone()))
    } else {
        promote_captured_reference_argument(ctx, arg);
        None
    }
}

/// Detaches a mutable boxed cell or retains a heap payload until its by-value call consumes it.
pub(super) fn capture_call_argument_value(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    parameter: usize,
    span: Span,
) -> LoweredValue {
    let ty = ctx.builder.value_php_type(value.value);
    let captured = if matches!(ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_)) {
        let captured = ctx.emit_owned_value(Op::MixedClone, vec![value.value], None, ty,
            Op::MixedClone.default_effects(), Some(span));
        if ctx.value_is_owning_temporary(value) {
            crate::ir_lower::ownership::release_if_owned(ctx, value, Some(span));
        }
        captured
    } else {
        let captured = crate::ir_lower::ownership::acquire_lifetime_pin_if_refcounted(ctx, value, Some(span));
        if captured.value != value.value && ctx.value_is_owning_temporary(value) {
            crate::ir_lower::ownership::release_if_owned(ctx, value, Some(span));
        }
        captured
    };
    ctx.guard_call_argument(captured, parameter, span);
    captured
}

/// Rechecks a declared object reference when an earlier call has changed its boxed payload.
///
/// When the call defers its class checks (`DeferredObjectParamChecks`), a `mixed` local bound
/// to a class-like reference parameter, or to a union of `null`, arrays and objects, joins
/// them instead: PHP checks every parameter in
/// declaration order once all arguments were evaluated, so `f(?T &$a, ?T $b)` must report
/// `$a` first even though `$b` is checked by the caller.
///
/// Otherwise only a non-nullable class parameter is checked here: inside the callee its slot
/// reads an object pointer. A union of `null`, arrays and objects (`?A &$v`, `?array &$v`) is a
/// boxed cell in the callee and is checked on entry instead, after every argument was evaluated
/// (`crate::ir_lower::expr::guard_reference_parameter_entry`).
fn guard_boxed_object_reference_argument(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    arg: &Expr,
) {
    if !sig.ref_params.get(index).copied().unwrap_or(false) {
        return;
    }
    if defer_reference_object_param_check(ctx, sig, index, arg) {
        return;
    }
    // A plain scalar parameter (`int &$x`) given a `mixed` local, in a call that defers nothing:
    // the value is checked, and converted in place, right here.
    if let (Some(ReferenceParamCheck::Entry(declared)), ExprKind::Variable(name)) =
        (reference_param_check(ctx, sig, index), &arg.kind)
    {
        if crate::ir_lower::expr::enum_argument_guards::reference_scalar_needs_entry_guard(&declared)
            && name != "this"
            && !crate::names::is_generated_local_name(name)
            && !name.starts_with("__eir_")
            && ctx.local_type(name).codegen_repr() == PhpType::Mixed
        {
            emit_reference_object_param_guard(ctx, sig, index, name, arg.span);
            return;
        }
    }
    let declared_object = match sig.params.get(index).map(|(_, ty)| ty) {
        Some(PhpType::Object(class_name)) => Some(class_name.as_str()),
        Some(PhpType::Mixed) => match sig.param_type_exprs.get(index).and_then(Option::as_ref) {
            // Only a CLASS name: `array &$x` widened to a boxed cell
            // (`types::checker::ref_param_widening`) is still spelled `array`, and checking it
            // with `instanceof array` refused every call ("Argument must be of type array").
            Some(TypeExpr::Named(name))
                if !matches!(
                    name.as_str().to_ascii_lowercase().as_str(),
                    "mixed"
                        | "array"
                        | "iterable"
                        | "callable"
                        | "string"
                        | "int"
                        | "float"
                        | "bool"
                        | "false"
                        | "true"
                        | "null"
                        | "void"
                        | "never"
                ) =>
            {
                Some(name.as_str())
            }
            _ => None,
        },
        _ => None,
    };
    let Some(class_name) = declared_object else {
        return;
    };
    let ExprKind::Variable(name) = &arg.kind else {
        return;
    };
    if ctx.local_type(name).codegen_repr() != PhpType::Mixed {
        return;
    }
    let mut condition = if class_name.is_empty() || class_name.eq_ignore_ascii_case("object") {
        let value = lower_expr(ctx, arg);
        let condition = ctx.emit_value(
            Op::TypePredicate,
            vec![value.value],
            Some(Immediate::TypePredicate(crate::ir::PhpTypePredicate::Object)),
            PhpType::Bool,
            Op::TypePredicate.default_effects(),
            Some(arg.span),
        );
        if ctx.value_needs_release_after_use(value) {
            crate::ir_lower::ownership::release_if_owned(ctx, value, Some(arg.span));
        }
        condition
    } else {
        lower_instanceof(
            ctx,
            arg,
            &InstanceOfTarget::Name(Name::from(class_name)),
            arg,
        )
    };
    // Native reads retain a useful object hint even when a missing continuation is null.
    // Let the shared callee entry report that null with its exact PHP callable label;
    // all other invalid reference payloads still take the existing class refusal here.
    if crate::types::builtin_classes::native_object_sink_needs_null_guard(
        &PhpType::Object(class_name.to_string()), ctx.classes, ctx.interfaces,
    ) {
        let value = lower_expr(ctx, arg);
        let null = ctx.emit_value(Op::IsNull, vec![value.value], None, PhpType::Bool,
            Op::IsNull.default_effects(), Some(arg.span));
        if ctx.value_needs_release_after_use(value) {
            crate::ir_lower::ownership::release_if_owned(ctx, value, Some(arg.span));
        }
        condition = ctx.emit_value(Op::IBitOr, vec![condition.value, null.value], None,
            PhpType::Bool, Op::IBitOr.default_effects(), Some(arg.span));
    }
    let accepted = ctx.builder.create_named_block("object.ref.accepted", Vec::new());
    let rejected = ctx.builder.create_named_block("object.ref.rejected", Vec::new());
    ctx.builder.terminate(Terminator::CondBr {
        cond: condition.value,
        then_target: accepted,
        then_args: Vec::new(),
        else_target: rejected,
        else_args: Vec::new(),
    });
    ctx.builder.position_at_end(rejected);
    let message = Expr::new(
        ExprKind::StringLiteral(format!("Argument must be of type {}", class_name)),
        arg.span,
    );
    let exception = lower_expr(ctx, &Expr::new(
        ExprKind::NewObject {
            class_name: Name::unqualified("TypeError"),
            args: vec![message],
        },
        arg.span,
    ));
    ctx.builder.terminate(Terminator::Throw { value: exception.value });
    ctx.builder.position_at_end(accepted);
}

/// Whether a by-reference parameter of type `ty` takes a boxed cell a promoted local can share:
/// `mixed` (or a declared `callable`, stored the same way), an object, a union of objects only (`A|B`), or a NULLABLE union of objects, arrays
/// and floats (`?Base`, `?array`, `?float`). The checker authorizes promotion only for a whole
/// local it gave boxed storage: one that may receive `null` (or a sibling class) through such a
/// parameter, which its typed slot could not hold.
fn boxed_reference_param_type(ty: &PhpType) -> bool {
    match ty {
        PhpType::Mixed | PhpType::DeclaredCallable | PhpType::Object(_) => true,
        PhpType::Union(members) => {
            let objects_only = members.iter().any(|member| matches!(member, PhpType::Object(_)))
                && members
                    .iter()
                    .all(|member| matches!(member, PhpType::Object(_) | PhpType::Void));
            let nullable_heap_or_float = members.iter().any(|member| matches!(member, PhpType::Void))
                && members.iter().all(|member| {
                    member.is_php_array()
                        || matches!(
                            member,
                            PhpType::Void
                                | PhpType::Object(_)
                                | PhpType::Array(_)
                                | PhpType::AssocArray { .. }
                                | PhpType::Float
                        )
                });
            objects_only || nullable_heap_or_float
        }
        _ => false,
    }
}

/// Gives an eligible whole-local reference the canonical boxed payload required by the callee.
///
/// The checker permits this only for an eligible whole local. An existing object alias already
/// shares a boxed cell, so promotion never relabels a concrete cell behind another alias.
fn promote_boxed_reference_local_argument(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    arg: &Expr,
) {
    if !sig.ref_params.get(index).copied().unwrap_or(false)
        || !sig
            .params
            .get(index)
            .is_some_and(|(_, ty)| boxed_reference_param_type(ty))
    {
        return;
    }
    let ExprKind::Variable(name) = &arg.kind else {
        return;
    };
    if !ctx.boxed_reference_promotion_is_authorized(name, arg.span)
        && ctx.local_type(name) != PhpType::Mixed
        && !constructor_argument_owns_mixed_reference(ctx, index)
    {
        return;
    }
    let owner_needs_promotion = ctx.local_type(name).codegen_repr() == PhpType::Mixed
        && ctx.ref_cell_owner_slot(name).is_some_and(|owner| !ctx.slot_is_initialized(owner));
    if (!ctx.is_ref_bound_local(name) || owner_needs_promotion) && ctx.local_can_own_reference_cell(name) {

        ctx.promote_local_mixed_ref_cell(name, Some(arg.span));
    }
}

/// Applies the selected constructor's storage contract after dynamic class dispatch.
fn constructor_argument_owns_mixed_reference(ctx: &LoweringContext<'_, '_>, index: usize) -> bool {
    let Some((class, method)) = ctx.call_description.as_deref().and_then(|name| name.rsplit_once("::")) else {
        return false;
    };
    if !method.eq_ignore_ascii_case("__construct") { return false; }
    let Some((owner, info)) = crate::types::constructor_owner(ctx.classes, class) else { return false; };
    let implementation = info.method_impl_classes.get("__construct").map(String::as_str).unwrap_or(owner);
    let Some(info) = ctx.classes.get(implementation) else { return false; };
    let Some(property) = info.constructor_param_to_prop.get(index).and_then(Option::as_ref) else { return false; };
    info.visible_property_index(property).is_some_and(|slot|
        info.property_slot_owns_reference(slot) && info.properties[slot].1 == PhpType::Mixed)
}

/// Materializes a proven callable array as the descriptor required by a Callable slot.
///
/// The descriptor is normalized FROM THE ARRAY, so it keeps the array kind. A `callable`
/// parameter holding `[$object, 'method']` is still that array in PHP: `is_array()` is true, it
/// destructures and spreads into its two elements. This used to build a first-class callable
/// for the target instead, which is a Closure: Symfony's `ControllerEvent::setController(callable
/// $controller)` then took the `\ReflectionFunction` arm of its `match`, never reflected the
/// controller's class, and every request died in argument resolution. The array is lowered once,
/// so its receiver is still evaluated exactly once.
pub(super) fn lower_tracked_callable_array_param(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    arg: &Expr,
) -> Option<LoweredValue> {
    if sig.ref_params.get(index).copied().unwrap_or(false)
        || sig.params.get(index)?.1.codegen_repr() != PhpType::Callable
    {
        return None;
    }
    let target = match static_callable_binding_for_expr(ctx, arg)? {
        StaticCallableBinding::StaticMethodDescriptor { receiver, method } => {
            CallableTarget::StaticMethod { receiver, method }
        }
        StaticCallableBinding::InstanceMethod {
            object,
            method,
            direct_call: true,
            ..
        } => {
            CallableTarget::Method { object, method }
        }
        StaticCallableBinding::UserFunction(_)
        | StaticCallableBinding::ExternFunction(_)
        | StaticCallableBinding::Builtin(_)
        | StaticCallableBinding::Closure { .. }
        | StaticCallableBinding::StaticMethod { .. }
        | StaticCallableBinding::InstanceMethod {
            direct_call: false,
            ..
        } => return None,
    };
    // The descriptor built from a callable array keeps the array kind and is fresh (it retains
    // its receiver): `lower_callable_array_value` hands it back owned.
    Some(lower_callable_array_value(ctx, &target, arg))
}

/// Gives an escaping by-reference return a managed owner for a caller local.
///
/// A reference-returning callee can hand a by-reference parameter's address back to the caller.
/// A raw caller frame address has no `__rt_reference_cell_owner`, so promote the local before the
/// call and pass a fresh `LoadRefCell` marker that resolves to the managed cell pointer. Array
/// normalization runs first so the cell stores the final parameter-compatible representation.
///
/// A parameter some body binds a property to (`$this->p = &$param`) keeps the cell for the
/// object's life, so it needs the same managed cell (`bind_property_to_param_ref_cell`).
fn promote_reference_return_local_argument(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    arg: &Expr,
) {
    if !sig.ref_params.get(index).copied().unwrap_or(false) {
        return;
    }
    if !sig.by_ref_return && !ctx.property_bound_promotion_is_authorized(arg.span) {
        return;
    }
    let ExprKind::Variable(name) = &arg.kind else {
        return;
    };
    ctx.promote_local_ref_cell(name, Some(arg.span));
}

/// Protects a reference snapshot once while retaining its original addressable load operand.
fn root_reference_value_view(
    ctx: &mut LoweringContext<'_, '_>, value: crate::ir::ValueId, span: Span,
) {
    if ctx.builder.value_defining_op(value) != Some(Op::LoadRefCellValue) { return; }
    let depth = ctx.expression_depth;
    let Some(scope) = ctx.call_argument_evaluation_scopes.last_mut()
        .filter(|scope| scope.expression_depth == depth) else { return; };
    if !scope.rooted_reference_value_views.insert(value) { return; }
    let lowered = lowered_value_from_id(ctx, value);
    let _protected_view = root_evaluated_call_argument(ctx, lowered, span);
}

/// Returns whether evaluating `args` cannot run PHP code or release anything: every one is a literal.
///
/// An earlier argument is pinned in the unwind chain only so that evaluating a LATER argument cannot
/// free it or leave it unreachable when that evaluation throws. Literals evaluate to constants, so a
/// call such as `$o->set($o, "a", "12")` has nothing between its operands that could do either, and
/// the pin (a retain, a slot store, a push, a pop and a release per argument) protected nothing.
fn arguments_run_no_code(args: &[Expr]) -> bool {
    args.iter().all(|arg| {
        matches!(
            arg.kind,
            ExprKind::StringLiteral(_)
                | ExprKind::IntLiteral(_)
                | ExprKind::FloatLiteral(_)
                | ExprKind::BoolLiteral(_)
                | ExprKind::Null
        )
    })
}

/// Protects an incidental value view of an earlier reference place without replacing the place.
///
/// A local whose final frame storage widens to `Mixed` can make its narrower `LoadLocal<Str>`
/// allocate an owned detached string during codegen. The call still needs that exact load as its
/// by-reference place marker, so retain it as the operand and let the evaluation ledger treat the
/// protected value view as an intermediate owner. An exception from a later argument then retires
/// the detached view, while successful call materialization still recovers the original local slot.
fn root_prior_argument_preserving_reference_place(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    arg: &Expr,
    value: crate::ir::ValueId,
) -> crate::ir::ValueId {
    let lowered = lowered_value_from_id(ctx, value);
    if sig.ref_params.get(index).copied().unwrap_or(false) {
        if ctx.builder.value_defining_op(value) == Some(Op::LoadRefCellValue) {
            root_reference_value_view(ctx, value, arg.span);
        } else if matches!(arg.kind, ExprKind::Variable(_))
                && sig.params.get(index).is_some_and(|(_, ty)| ty.codegen_repr() == PhpType::Str)
                && ctx.builder.value_php_type(value).codegen_repr() == PhpType::Str
        {
            let _protected_view = root_evaluated_call_argument(ctx, lowered, arg.span);
        }
        return value;
    }
    root_evaluated_call_argument(ctx, lowered, arg.span).value
}

/// Guards a boxed `Class|false` / `Class|null` argument for an object parameter.
///
/// Returns `None` when the argument already carries the declared object representation or
/// when the guard cannot be safely re-read. Shared by the positional and named-argument paths
/// so both reject the non-object alternative at the call boundary.
pub(super) fn guard_object_param_argument(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    value: LoweredValue,
    arg: &Expr,
) -> Option<LoweredValue> {
    object_param_guard(ctx, sig, index, value.value, arg)?;
    if let Some(deferred) = defer_union_object_param_check(ctx, sig, index, value, arg) {
        return Some(deferred);
    }
    guard_object_param_argument_at_once(ctx, sig, index, value, arg)
}

/// [`guard_object_param_argument`] without deferring the check: a caller that runs the
/// parameter checks in order itself (the named-call precheck) checks it now.
pub(super) fn guard_object_param_argument_at_once(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    value: LoweredValue,
    arg: &Expr,
) -> Option<LoweredValue> {
    let (class_name, given) = object_param_guard(ctx, sig, index, value.value, arg)?;
    Some(guard_union_object_param(ctx, sig, index, value, &class_name, given, arg))
}

/// Decides whether [`guard_object_param_argument`] guards `value` for parameter `index`: the
/// declared class and, for a `Class|false` / `Class|null` argument, the refused alternative's
/// spelling.
pub(super) fn object_param_guard(
    ctx: &LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    value: crate::ir::ValueId,
    arg: &Expr,
) -> Option<(String, Option<&'static str>)> {
    let (_, param_ty) = sig.params.get(index)?;
    if sig.ref_params.get(index).copied().unwrap_or(false) {
        return None;
    }
    let PhpType::Object(class_name) = param_ty.codegen_repr() else {
        return None;
    };
    let source_ty = ctx.builder.value_php_type(value);
    let static_ty = argument_static_type(ctx, arg);
    let guard_ty = static_ty.as_ref().unwrap_or(&source_ty);
    if let Some(given) = union_object_guard_word(guard_ty, &class_name) {
        return Some((class_name, Some(given)));
    }
    let rerunnable = matches!(
        arg.kind,
        ExprKind::Variable(_)
            | ExprKind::This
            | ExprKind::BoolLiteral(_)
            | ExprKind::Null
            | ExprKind::IntLiteral(_)
            | ExprKind::FloatLiteral(_)
            | ExprKind::StringLiteral(_)
    );
    let already_object = matches!(guard_ty.codegen_repr(), PhpType::Object(_));
    let literal_null = matches!(arg.kind, ExprKind::Null);
    (rerunnable && !already_object && !literal_null).then_some((class_name, None))
}

/// Adds the `instanceof` check of a `Class|false`, `Class|null` or re-read source to the current
/// call's deferred class checks once an earlier parameter's check was deferred, so it runs in
/// parameter order: with `f(?T $a, T $b)`, an invalid `$a` must be reported before an invalid
/// `$b`. The boxed value is pinned until `coerce_operands_to_params_with_checks` checks and
/// unboxes it. Returns `None` when nothing was deferred before it, and the check stays at the
/// argument.
fn defer_union_object_param_check(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    value: LoweredValue,
    arg: &Expr,
) -> Option<LoweredValue> {
    if !earlier_object_param_check_deferred(ctx)
        || !defer_object_param_check(ctx, sig, index, arg.span)
    {
        return None;
    }
    let boxed = if matches!(value.ir_type, IrType::Heap(IrHeapKind::Mixed | IrHeapKind::Union)) {
        value
    } else {
        ctx.emit_owned_value(Op::MixedBox, vec![value.value], None, PhpType::Mixed,
            Op::MixedBox.default_effects(), Some(arg.span))
    };
    Some(pin_evaluated_call_argument(ctx, boxed, arg.span))
}

/// Coerces a positional argument to storage owned explicitly by EIR when required.
///
/// Integer-to-float conversion selects the callee's floating-point ABI class. Mixed-to-string
/// conversion is also explicit here because it allocates caller-owned storage whose lifetime
/// depends on the call's return/argument alias contract; leaving that conversion hidden in ABI
/// materialization would give EIR no value to transfer or release after the call.
/// Converts a weak-mode string argument to an `int` parameter the way php does when the call
/// runs, for a binding the checker recorded as `ThrowAccessKind::CallArgumentIntCoercion`: a
/// numeric string binds, anything else throws php's `TypeError` naming the call site. The probe
/// reads the string in place, so the throw path has nothing of its own to release.
fn coerce_weak_int_argument(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    arg: &Expr,
) -> Option<LoweredValue> {
    let scope = ctx.loop_storage_scope.clone();
    let (prefix, internal_callee, callee_decl) =
        match ctx.throw_access_sites.get(&(scope, arg.span)).map(|info| &info.kind) {
            Some(crate::types::ThrowAccessKind::CallArgumentIntCoercion {
                prefix,
                internal_callee,
                callee_decl,
            }) => (prefix.clone(), *internal_callee, *callee_decl),
            _ => return None,
        };
    let given = match ctx.builder.value_php_type(value.value).codegen_repr() {
        PhpType::Float => "float",
        _ => "string",
    };
    // php names no call site for a function it implements internally.
    let message = if internal_callee {
        format!("{}{} given", prefix, given)
    } else {
        let file = definite_argument_errors::call_site_file(ctx, arg.span);
        format!("{}{} given, called in {} on line {}", prefix, given, file, arg.span.line)
    };
    // A user function's binding error is raised inside the callee: probe the string first, and
    // on refusal call the callee-framed thunk. The accepting branch runs the ordinary conversion.
    if let (Some(decl), "string", Some((callee_label, _))) =
        (callee_decl, given, prefix.split_once("(): "))
    {
        let probe_data = ctx.intern_string("");
        let accepted = ctx.emit_value(
            Op::ArgumentStringToInt,
            vec![value.value],
            Some(Immediate::Data(probe_data)),
            PhpType::Bool,
            Op::ArgumentStringToInt.default_effects(),
            Some(arg.span),
        );
        let refused_block = ctx.builder.create_named_block("bind.refused", Vec::new());
        let accepted_block = ctx.builder.create_named_block("bind.accepted", Vec::new());
        ctx.builder.terminate(Terminator::CondBr {
            cond: accepted.value,
            then_target: accepted_block,
            then_args: Vec::new(),
            else_target: refused_block,
            else_args: Vec::new(),
        });
        ctx.builder.position_at_end(refused_block);
        let boxed = ctx.box_value_as_mixed(value, PhpType::Mixed, Some(arg.span));
        // The thunk only borrows the box and throws: root it as a call-operand owner so the
        // unwinder that carries the TypeError releases it and its persisted string copy.
        let operand = if ctx.value_is_owning_temporary(boxed) {
            let slot = ctx.declare_synthetic_php_local(PhpType::Mixed);
            store_value_into_temp(ctx, &slot, PhpType::Mixed, boxed, arg.span);
            register_owned_call_operand(ctx, ctx.local_slots[&slot], arg.span);
            ctx.load_local(&slot, Some(arg.span)).value
        } else {
            boxed.value
        };
        definite_argument_errors::call_binding_error_thunk(
            ctx, arg.span, callee_label, &message, decl, &[operand],
        );
        ctx.builder.terminate(Terminator::Unreachable);
        ctx.builder.position_at_end(accepted_block);
    }
    let data = ctx.intern_string(&message);
    Some(ctx.emit_value(
        Op::ArgumentStringToInt,
        vec![value.value],
        Some(Immediate::Data(data)),
        PhpType::Int,
        Op::ArgumentStringToInt.default_effects(),
        Some(arg.span),
    ))
}

pub(crate) fn coerce_scalar_arg_to_param_storage(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    value: LoweredValue,
    arg: &Expr,
) -> LoweredValue {
    let start = ctx.builder.instruction_count();
    let coerced = coerce_scalar_arg_to_param_storage_at_call(ctx, sig, index, value, arg);
    // A user function converts its scalar arguments in its own receive opcode, so a warning the
    // conversion raises names the declaration, not the call.
    if sig.decl_line != 0 {
        ctx.builder.attribute_string_conversions_to_line(start, sig.decl_line);
    }
    coerced
}

fn coerce_scalar_arg_to_param_storage_at_call(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    value: LoweredValue,
    arg: &Expr,
) -> LoweredValue {
    let Some((_, param_ty)) = sig.params.get(index) else {
        return value;
    };
    // A `mixed` or `object|null` source is checked from a rooted copy first; the re-reading
    // guard below keeps the `Class|false` / `Class|null` unions it already covered.
    let by_reference = sig.ref_params.get(index).copied().unwrap_or(false);
    // A literal null at an internal method's non-nullable scalar parameter binds as the type's
    // zero after php's 8.1 deprecation, whatever the method (`new Exception(null)`).
    if !by_reference
        && sig.declared_params.get(index).copied().unwrap_or(false)
        && matches!(arg.kind, ExprKind::Null)
        && matches!(param_ty, PhpType::Int | PhpType::Float | PhpType::Str | PhpType::Bool)
    {
        if let Some(label) = internal_method_label(ctx) {
            return bind_null_to_internal_scalar_param(ctx, sig, index, param_ty, &label, arg);
        }
    }
    // A boxed value that may hold null at the same parameter splits on the tag: null takes the
    // deprecation and the zero, every other value the ordinary conversion below.
    if !by_reference
        && sig.declared_params.get(index).copied().unwrap_or(false)
        && matches!(param_ty, PhpType::Int | PhpType::Float | PhpType::Str | PhpType::Bool)
        && matches!(
            ctx.builder.value_php_type(value.value).codegen_repr(),
            PhpType::Mixed | PhpType::Union(_) | PhpType::TaggedScalar
        )
        && !INTERNAL_NULL_SPLIT.with(std::cell::Cell::get)
    {
        if let Some(label) = internal_method_label(ctx) {
            return bind_boxed_null_to_internal_scalar_param(
                ctx, sig, index, param_ty, &label, value, arg,
            );
        }
    }
    // The bare `object` type is spelled `Object("")`: `guard_union_object_param` tests object-ness
    // for it instead of an instance of a class, and names the parameter in its TypeError.
    if !by_reference {
        if let Some(guarded) = guard_runtime_object_param(ctx, sig, index, value, arg) {
            return guarded;
        }
        if let Some(deferred) = defer_callable_param_check(ctx, sig, index, value, arg.span) {
            return deferred;
        }
    }
    if let Some(guarded) = guard_object_param_argument(ctx, sig, index, value, arg) {
        return guarded;
    }
    // A boxed `mixed`/union value bound to a declared non-nullable scalar is checked before
    // the conversion below would silently turn `null`, an array or an object into a scalar.
    // Positional calls leave it boxed here and check it once every argument was evaluated.
    let value = if by_reference {
        value
    } else {
        super::scalar_param_guards::box_recorded_array_argument(ctx, sig, index, value, arg)
    };
    if !by_reference {
        if let Some(source) = super::scalar_param_guards::deferred_guard_source(ctx, arg) {
            if super::scalar_param_guards::guarded_scalar_param(ctx, sig, index, value.value, source)
                .is_some()
            {
                // A later class parameter's check now waits for this one.
                mark_scalar_param_check_deferred(ctx);
                return value;
            }
        } else if let Some(converted) = super::scalar_param_guards::guard_scalar_param(
            ctx,
            sig,
            index,
            value,
            super::scalar_param_guards::GuardSource::Recorded(arg.span),
            arg.span,
            false,
            &[],
        ) {
            return converted;
        }
    }
    // A by-reference parameter must receive the caller's storage, not a converted temporary,
    // so declared-parameter scalar binding never applies to one. The checker keeps those on
    // the strict path for the same reason.
    let bindable = sig.declared_params.get(index).copied().unwrap_or(false)
        && !sig.ref_params.get(index).copied().unwrap_or(false);
    let declared_param_ty = param_ty;
    let param_ty = declared_param_ty.codegen_repr();
    // A nullable numeric declaration (`?int`, `?float`) binds through a dedicated split that
    // preserves null and applies PHP's numeric binding rules — including the int-to-float
    // widening `strict_types` still permits, and coercive numeric-string/bool rules in weak
    // mode. Handle it before the scalar-union guard, which only knows exact tags.
    if bindable && ctx.builder.value_php_type(value.value) != *declared_param_ty {
        if let Some((target, true)) = numeric_scalar_target(declared_param_ty) {
            let source_php_ty = ctx.builder.value_php_type(value.value).clone();
            let source_ty = source_php_ty.codegen_repr();
            let direct_int_to_float = target == PhpType::Float
                && matches!(source_php_ty, PhpType::Int)
                && !matches!(
                    ctx.builder.value_type(value.value),
                    IrType::Heap(IrHeapKind::Mixed | IrHeapKind::Union)
                );
            if direct_int_to_float {
                return apply_scalar_param_cast(
                    ctx,
                    CastType::Float,
                    value,
                    declared_param_ty,
                    Some(arg.span),
                );
            }
            let exact = (target == PhpType::Float && source_ty == PhpType::Float)
                || (target == PhpType::Int && source_ty == PhpType::Int)
                || matches!(source_php_ty, PhpType::Void);
            let boxed_source =
                matches!(source_ty, PhpType::Mixed | PhpType::Union(_) | PhpType::TaggedScalar);
            let needs_runtime_binding =
                boxed_source || (!ctx.php_strict_types && !exact && !direct_int_to_float);
            if needs_runtime_binding {
                let boxed = if boxed_source {
                    value
                } else {
                    ctx.box_value_as_mixed(value, PhpType::Mixed, Some(arg.span))
                };
                return bind_nullable_boxed_value_to_scalar_param(
                    ctx,
                    boxed,
                    declared_param_ty,
                    &target,
                    sig,
                    index,
                    arg,
                );
            }
        }
    }
    let value = guard_union_argument(ctx, sig, index, value, arg);
    if value.ir_type == IrType::I64 && param_ty == PhpType::Float {
        return coerce_to_float(ctx, value, arg);
    }
    if param_ty == PhpType::Callable
        && !sig.ref_params.get(index).copied().unwrap_or(false)
        && ctx.builder.value_php_type(value.value) == PhpType::DeclaredCallable
    {
        return super::declared_callables::normalize_declared_callable(ctx, value, arg.span);
    }
    let source_php_ty = ctx.builder.value_php_type(value.value).clone();
    let source_ty = source_php_ty.codegen_repr();
    if source_ty == PhpType::Iterable
        && matches!(
            sig.param_type_exprs.get(index).and_then(Option::as_ref),
            Some(TypeExpr::Named(name)) if name.as_str().eq_ignore_ascii_case("array")
        )
    {
        if let Some(checked) = reserved_helper_iterable_guard(ctx, value, index) {
            return checked;
        }
    }
    // The union's boxed storage (`Mixed`) is what the later boxing returns early with, so the
    // class check has to come first.
    let value = if bindable {
        guard_object_class_union_param(ctx, value, declared_param_ty, sig, index, arg)
    } else {
        value
    };
    if bindable
        && !ctx.php_strict_types
        && is_nullable_string_param(declared_param_ty)
        && matches!(source_ty, PhpType::Mixed | PhpType::Union(_))
    {
        return coerce_gradual_nullable_string_param(
            ctx,
            value,
            declared_param_ty,
            Some(arg.span),
        );
    }
    // A union of `Stringable` objects (and null) the checker bound through the declaration's
    // string arm: each object converts as php's weak mode does, and null stays null.
    if bindable && !ctx.php_strict_types {
        let static_ty = argument_static_type(ctx, arg).unwrap_or_else(|| source_php_ty.clone());
        if let Some(classes) =
            crate::types::param_binding::object_union_string_binding_classes(declared_param_ty, &static_ty)
        {
            let binds_through_string = classes.iter().all(|class_name| {
                !param_accepts_object_without_string_coercion(
                    ctx,
                    declared_param_ty,
                    &PhpType::Object((*class_name).to_string()),
                )
            });
            if binds_through_string {
                return apply_scalar_param_cast(
                    ctx,
                    CastType::String,
                    value,
                    declared_param_ty,
                    Some(arg.span),
                );
            }
        }
    }
    if param_ty == PhpType::Callable
        && !sig.ref_params.get(index).copied().unwrap_or(false)
        && matches!(source_ty, PhpType::Mixed | PhpType::Union(_))
    {
        // Only a parameter written `callable` refuses null: an untyped one the checker merely
        // specialized to `callable` from another call site keeps php's untouched null.
        let diagnostic = matches!(
            sig.param_type_exprs.get(index).and_then(Option::as_ref),
            Some(TypeExpr::Named(name)) if name.as_str().eq_ignore_ascii_case("callable")
        )
        .then(|| callable_param_type_error(ctx, sig, index, arg));
        return unbox_callable_param_storage_with(ctx, value, Some(arg.span), diagnostic);
    }
    if param_ty == PhpType::Iterable
        && !sig.ref_params.get(index).copied().unwrap_or(false)
        && matches!(source_ty, PhpType::Mixed | PhpType::Union(_))
    {
        let diagnostic = iterable_param_type_error(ctx, sig, index, arg);
        return unbox_iterable_param_storage_with(ctx, value, Some(arg.span), Some(diagnostic));
    }
    let simple_xml_object = match &source_ty {
        PhpType::Object(class_name) => crate::ir_lower::expr::class_extends_class(
            ctx,
            class_name.trim_start_matches('\\'),
            "SimpleXMLElement",
        ),
        _ => false,
    };
    if param_ty == PhpType::Str
        && (matches!(source_ty, PhpType::Mixed | PhpType::Union(_)) || simple_xml_object)
    {
        // The native SimpleXML views reach a string parameter through their prelude
        // `__toString`; userland Stringable objects stay on the backend's explicit
        // refusal path, which the inet/explode diagnostics assert.
        return coerce_to_string(ctx, value, arg);
    }
    // A `callable` parameter's storage is a DESCRIPTOR, and an `[$object, 'method']` pair is a
    // hash pointer: handing one straight over type-checks and then faults on the first call
    // through it. `Op::NormalizeCallable` is the conversion the callable-array path already uses,
    // and it owns its result, which the ordinary argument-ownership rules then release.
    if param_ty == PhpType::Callable
        && matches!(
            &source_ty,
            PhpType::Array(element)
                if matches!(element.codegen_repr(), PhpType::Mixed | PhpType::Str)
        )
    {
        return ctx.emit_value(
            Op::NormalizeCallable,
            vec![value.value],
            None,
            PhpType::Callable,
            Op::NormalizeCallable.default_effects(),
            Some(arg.span),
        );
    }
    // An INVOKABLE OBJECT is no descriptor either: handing it over as the callable's storage made
    // the first call through the parameter jump into the object's first word.
    if param_ty == PhpType::Callable
        && !sig.ref_params.get(index).copied().unwrap_or(false)
        && matches!(&source_ty, PhpType::Object(_))
        && !source_ty.is_closure_object()
    {
        // A receiver typed by an interface, an abstract class, `object` or any class that does
        // not itself declare `__invoke` has no single `__invoke` to bind: the callable is
        // whatever the runtime class provides (an invokable implementer, a Closure) or nothing,
        // which is php's `TypeError`. Boxing it hands it to the run-time resolver that already
        // answers that for every boxed value, with the declared parameter's diagnostic.
        // Doctrine's `new $filterClass($this->em)` reaches this through a candidate constructor
        // that takes a `callable`.
        if let PhpType::Object(class_name) = &source_ty {
            if !object_class_declares_invoke(ctx, class_name) {
                let diagnostic = matches!(
                    sig.param_type_exprs.get(index).and_then(Option::as_ref),
                    Some(TypeExpr::Named(name)) if name.as_str().eq_ignore_ascii_case("callable")
                )
                .then(|| callable_param_type_error(ctx, sig, index, arg));
                // The BOX is a Mixed cell, whatever it wraps: typed with the receiver's class it
                // reached the backend as an object operand, which resolves `__invoke` by the
                // class record (an interface has none) instead of by the runtime class.
                let boxed = ctx.box_value_as_mixed(value, PhpType::Mixed, Some(arg.span));
                return unbox_callable_param_storage_with(ctx, boxed, Some(arg.span), diagnostic);
            }
        }
        return ctx.emit_owned_value(
            Op::NormalizeCallable,
            vec![value.value],
            None,
            PhpType::Callable,
            Op::NormalizeCallable.default_effects(),
            Some(arg.span),
        );
    }
    // A null reaching a non-nullable `int` parameter is php's `TypeError` in weak mode too.
    if bindable
        && *declared_param_ty == PhpType::Int
        && !sig.ref_params.get(index).copied().unwrap_or(false)
        && matches!(
            source_ty,
            PhpType::TaggedScalar | PhpType::Mixed | PhpType::Union(_) | PhpType::Void
        )
    {
        guard_null_for_int_param(ctx, value, sig, index, arg);
    }
    // A boxed value (a `mixed` or union local, a compact nullable) bound to a declared `int` or
    // `float` parameter in coercive mode binds the way php does when the call runs: the runtime
    // tag decides, and a non-numeric string, an array, an object or a null is the callee's
    // `TypeError` instead of the silent cast the boxed value would otherwise get.
    if bindable
        && !ctx.php_strict_types
        && numeric_scalar_target(declared_param_ty).is_some()
        && matches!(
            source_ty,
            PhpType::Mixed | PhpType::Union(_) | PhpType::TaggedScalar
        )
        // A value the checker proved to be an int (a loop counter kept in a boxed slot) or a
        // bool, or an int/float at a `float` parameter, needs no runtime verdict: it keeps the
        // plain cast the optimizer passes see through.
        && !matches!(
            argument_static_type(ctx, arg).map(|ty| ty.codegen_repr()),
            Some(PhpType::Int | PhpType::Bool)
        )
        && !(numeric_scalar_target(declared_param_ty).is_some_and(|(target, _)| target == PhpType::Float)
            && matches!(argument_static_type(ctx, arg).map(|ty| ty.codegen_repr()), Some(PhpType::Float)))
    {
        let (target, nullable) = numeric_scalar_target(declared_param_ty)
            .expect("the guard above selected a numeric scalar target");
        if nullable {
            return bind_nullable_boxed_value_to_scalar_param(
                ctx, value, declared_param_ty, &target, sig, index, arg,
            );
        }
        return bind_boxed_value_to_scalar_param(ctx, value, &target, declared_param_ty, sig, index, arg);
    }
    // A boxed value bound to a declared `bool` or scalar-union parameter (`int|string`,
    // `float|string`, `int|float`, `int|bool`) in coercive mode binds the way php does when the
    // call runs: the runtime tag picks the member, and a value no member takes is the callee's
    // `TypeError` instead of the plain cast (or the tag-only check) the boxed value would get.
    if bindable
        && !ctx.php_strict_types
        && matches!(source_ty, PhpType::Mixed | PhpType::Union(_) | PhpType::TaggedScalar)
        && *declared_param_ty != source_php_ty
    {
        if let Some(target) = weak_union_param_target(declared_param_ty) {
            return bind_boxed_value_to_weak_union_param(
                ctx, value, target, declared_param_ty, sig, index, arg,
            );
        }
    }
    // An object that only the weak `string` arm of the declaration accepts (`Stringable` passed
    // to `string|iterable`) must convert before boxing; boxing it first hands the callee the
    // object under a union whose string member PHP would have selected.
    let weak_string_object = matches!(source_ty, PhpType::Object(_))
        && !param_accepts_object_without_string_coercion(ctx, declared_param_ty, &source_ty)
        && crate::types::param_binding::scalar_param_cast(declared_param_ty, &source_php_ty)
            .is_some();
    // A weak-mode scalar the union only accepts through a scalar arm (`42` or `false` passed to
    // `string|array|null`) converts the same way: php selects the union's sole string arm, so the
    // callee must see `"42"` / `""`, not a boxed int or bool.
    let scalar_param_cast =
        crate::types::param_binding::scalar_param_cast(declared_param_ty, &source_php_ty);
    let weak_scalar_cast = matches!(
        source_ty,
        PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::False
    ) && scalar_param_cast.is_some()
        && (!ctx.php_strict_types
            || (matches!(source_php_ty, PhpType::Int)
                && scalar_param_cast == Some(crate::parser::ast::CastType::Float)));
    // A `?int`-shaped value is only known at run time to be an int or a null. When the union
    // takes the int only through its string arm (`string|array|null`), the null/scalar split
    // converts the int arm to `"7"`, as php's weak mode does.
    let weak_tagged_scalar = !ctx.php_strict_types
        && source_ty == PhpType::TaggedScalar
        && crate::types::param_binding::scalar_param_cast(declared_param_ty, &PhpType::Int)
            == Some(crate::parser::ast::CastType::String);
    if bindable && weak_tagged_scalar && !declared_type_admits_null(declared_param_ty) {
        let param_name = sig.params.get(index).map(|(name, _)| name.as_str()).unwrap_or("");
        return coerce_nullable_int_to_string_param(
            ctx,
            value,
            &format!(
                "Argument #{} (${}) must be of type {}, null given",
                index + 1,
                param_name,
                declared_param_ty
            ),
            arg.span,
        );
    }
    if bindable && weak_tagged_scalar {
        return coerce_gradual_nullable_string_param(
            ctx,
            value,
            declared_param_ty,
            Some(arg.span),
        );
    }
    if bindable
        && param_ty == PhpType::Mixed
        && source_ty != PhpType::Mixed
        && !weak_string_object
        && !weak_scalar_cast
        && !weak_tagged_scalar
    {
        return ctx.box_value_as_mixed(value, PhpType::Mixed, Some(arg.span));
    }
    if param_ty == PhpType::Str
        && matches!(source_ty, PhpType::Mixed | PhpType::TaggedScalar | PhpType::Union(_))
    {
        return coerce_to_string(ctx, value, arg);
    }
    if bindable && param_ty == PhpType::Int && source_ty == PhpType::Str {
        if let Some(coerced) = coerce_weak_int_argument(ctx, value, arg) {
            return coerced;
        }
    }
    // A float bound to `int` or `?int` (`new TooManyLoginAttemptsAuthenticationException(
    // ceil(...))` in Symfony's `LoginThrottlingListener`): converted like a string, then bound
    // as the int it became.
    if bindable
        && source_ty == PhpType::Float
        && (param_ty == PhpType::Int
            || crate::types::param_binding::is_nullable_int(declared_param_ty))
    {
        if let Some(coerced) = coerce_weak_int_argument(ctx, value, arg) {
            if param_ty == PhpType::Int {
                return coerced;
            }
            return coerce_scalar_arg_to_param_storage(ctx, sig, index, coerced, arg);
        }
    }
    if (bindable || matches!(source_ty, PhpType::Object(_)))
        && !param_accepts_object_without_string_coercion(ctx, declared_param_ty, &source_ty)
    {
        if let Some(cast) =
            crate::types::param_binding::scalar_param_cast(declared_param_ty, &source_php_ty)
        {
            return apply_scalar_param_cast(
                ctx,
                cast,
                value,
                declared_param_ty,
                Some(arg.span),
            );
        }
    }
    if sig.ref_params.get(index).copied().unwrap_or(false) {
        return value;
    }
    let value = if bindable {
        guard_nominal_object_param(
            ctx,
            value,
            declared_param_ty,
            Some(arg.span),
            Some((sig, index, arg)),
        )
    } else {
        value
    };
    let value = if bindable {
        guard_nullable_int_param(ctx, value, declared_param_ty, Some(arg.span))
    } else {
        value
    };
    let value = if bindable {
        guard_gradual_union_param(ctx, value, declared_param_ty, Some(arg.span))
    } else {
        value
    };
    let source_ty = ctx.builder.value_php_type(value.value).codegen_repr();
    // An UNDECLARED parameter whose inferred type is a container is still a boxed `mixed` cell in
    // the callee's EIR contract (`eir_signature_with_php_param_contracts`), so a boxed argument is
    // already in the shape the callee reads. Narrowing it to the inferred container type would
    // demand an array of something php lets the function receive as anything: the recursive
    // `dumpv($item)` of a walker over `preg_match_all()`'s matches threw "Value must be of type
    // array, string given" for the first string element.
    if !sig.declared_params.get(index).copied().unwrap_or(false)
        && matches!(param_ty, PhpType::Array(_) | PhpType::AssocArray { .. })
        && matches!(source_ty, PhpType::Mixed | PhpType::Union(_))
    {
        return value;
    }
    // A `false` parameter accepts only the exact false bool: the boxed argument crosses as is so
    // the backend's false-parameter guard raises php's `TypeError`. The bool cast below would
    // fold `0`, `""` and `[]` into `false` first.
    if *declared_param_ty == PhpType::False && matches!(source_ty, PhpType::Mixed) {
        return value;
    }
    // A builtin's `float` parameter reads a checked int|float arithmetic result natively and
    // nothing in that result can raise a TypeError, so the boundary cast would only hide the
    // operand shape the builtin-specific passes match (the boxed `sqrt($i + c)` range reducer).
    let builtin_argument = ctx.builtin_arg_sig == Some(sig as *const FunctionSig as usize)
        && !sig.declared_params.get(index).copied().unwrap_or(false);
    // The PCNTL/POSIX lowerings run php's `int` parameter check on the boxed operand itself.
    if builtin_argument && ctx.builtin_guards_raw_operands && param_ty == PhpType::Int {
        return value;
    }
    if builtin_argument
        && param_ty == PhpType::Float
        && super::integer_destinations::checked_integer_tree(ctx, value.value)
    {
        return value;
    }
    // A builtin reads a typed scalar array natively: widening it to `array<mixed>` here would
    // allocate a boxed copy per call and keep the array operand from being hoisted out of loops.
    if builtin_argument
        && matches!(&param_ty, PhpType::Array(element) if element.codegen_repr() == PhpType::Mixed)
        && matches!(&source_ty, PhpType::Array(element)
            if matches!(element.codegen_repr(), PhpType::Int | PhpType::Float))
    {
        return value;
    }
    let value = crate::ir_lower::expr::coerce_container_to_mixed_payload(
        ctx,
        value,
        &source_ty,
        &param_ty,
        Some(arg.span),
    );
    crate::ir_lower::gradual_coercions::coerce_gradual_value_to_boundary(
        ctx,
        value,
        &param_ty,
        Some(arg.span),
    )
}

/// Throws php's `TypeError` for an object that is none of the classes a declared union of
/// several classes (`ConfigurationInterface|ConfigurationExtensionInterface`) names.
///
/// The checker admits an object whose static class could still be one of them
/// (`object_argument_may_narrow_to`), and the single-class guard below cannot test two targets, so
/// the call would otherwise run into the callee with an object it cannot use. Members the
/// argument's own class already satisfies return before any probe is emitted, so the
/// `instanceof` chain below can only be answered by the object itself (or proven false).
///
/// The message names the argument's STATIC class; php names the runtime one, which differs only
/// when the static type is an interface or a base class.
fn guard_object_class_union_param(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    expected: &PhpType,
    sig: &FunctionSig,
    index: usize,
    arg: &Expr,
) -> LoweredValue {
    // A value of unknown class (`mixed`, plain `object`, a boxed union) is probed too: php decides
    // when the call runs, and the runtime class names the failure.
    let (source_class, boxed_source) = match ctx.builder.value_php_type(value.value).codegen_repr() {
        PhpType::Object(source_class) => (source_class.trim_start_matches('\\').to_string(), false),
        PhpType::Mixed | PhpType::Union(_) => (String::new(), true),
        _ => return value,
    };
    let PhpType::Union(members) = expected else {
        return value;
    };
    if !members
            .iter()
            .all(|member| matches!(member, PhpType::Object(name) if !name.is_empty()) || *member == PhpType::Void)
    {
        return value;
    }
    let classes: Vec<String> = members
        .iter()
        .filter_map(|member| match member {
            PhpType::Object(name) => Some(name.trim_start_matches('\\').to_string()),
            _ => None,
        })
        .collect();
    // A member the source's own class satisfies needs no probe; a single class is the nominal
    // guard's.
    if classes.len() < 2
        || (!source_class.is_empty()
            && classes.iter().any(|class| {
                class.eq_ignore_ascii_case(&source_class)
                    || nominal_class_implements_or_extends(ctx, &source_class, class)
            }))
    {
        return value;
    }
    let span = Some(arg.span);
    let nullable = members.contains(&PhpType::Void);
    let initialized = ctx.initialized_slots_snapshot();
    let accepted = ctx.builder.create_named_block("object.union.accepted", Vec::new());
    let rejected = ctx.builder.create_named_block("object.union.rejected", Vec::new());
    if nullable && boxed_source {
        let is_null = ctx.emit_value(
            Op::IsNull,
            vec![value.value],
            None,
            PhpType::Bool,
            Op::IsNull.default_effects(),
            span,
        );
        let probe = ctx.builder.create_named_block("object.union.probe", Vec::new());
        ctx.builder.terminate(Terminator::CondBr {
            cond: is_null.value,
            then_target: accepted,
            then_args: Vec::new(),
            else_target: probe,
            else_args: Vec::new(),
        });
        ctx.builder.position_at_end(probe);
    }
    let answers: Vec<LoweredValue> = classes
        .iter()
        .map(|class| {
            let data = ctx.intern_class_name(class);
            ctx.emit_value(
                Op::InstanceOf,
                vec![value.value],
                Some(Immediate::Data(data)),
                PhpType::Bool,
                Op::InstanceOf.default_effects(),
                span,
            )
        })
        .collect();
    for (position, answer) in answers.iter().enumerate() {
        let next = if position + 1 == answers.len() {
            rejected
        } else {
            ctx.builder.create_named_block("object.union.next", Vec::new())
        };
        ctx.builder.terminate(Terminator::CondBr {
            cond: answer.value,
            then_target: accepted,
            then_args: Vec::new(),
            else_target: next,
            else_args: Vec::new(),
        });
        if next != rejected {
            ctx.builder.position_at_end(next);
        }
    }
    ctx.builder.position_at_end(rejected);
    ctx.restore_initialized_slots(initialized.clone());
    if let (Some(decl), Some(callable)) = (argument_declaration_span(ctx, arg), ctx.call_description.clone()) {
        if !call_description_is_internal_method(ctx) {
            throw_runtime_class_binding_error(ctx, value, expected, &callable, sig, index, arg, decl);
            ctx.builder.position_at_end(accepted);
            ctx.restore_initialized_slots(initialized);
            return value;
        }
    }
    if ctx.value_needs_release_after_use(value) {
        crate::ir_lower::ownership::release_if_owned(ctx, value, span);
    }
    let param_name = sig.params.get(index).map(|(name, _)| name.as_str()).unwrap_or("arg");
    let callable = ctx.call_description.as_deref().unwrap_or("call");
    let message = format!(
        "{}(): Argument #{} (${}) must be of type {}, {} given{}",
        callable,
        index + 1,
        param_name,
        crate::types::diagnostic_names::php_type_name(expected),
        source_class,
        called_in_clause(ctx, arg.span.line),
    );
    let exception = lower_expr(
        ctx,
        &Expr::new(
            ExprKind::NewObject {
                class_name: Name::unqualified("TypeError"),
                args: vec![Expr::new(ExprKind::StringLiteral(message), arg.span)],
            },
            arg.span,
        ),
    );
    ctx.builder.terminate(Terminator::Throw { value: exception.value });
    ctx.builder.position_at_end(accepted);
    ctx.restore_initialized_slots(initialized);
    value
}

/// Whether the call being lowered is a method of a class php implements internally, whose
/// argument errors carry no `, called in FILE on line N` clause.
fn call_description_is_internal_method(ctx: &LoweringContext<'_, '_>) -> bool {
    let Some(callable) = ctx.call_description.as_deref() else {
        return false;
    };
    match callable.split_once("::") {
        Some((class, _)) => ctx
            .classes
            .get(class.trim_start_matches('\\'))
            .is_some_and(|info| info.is_internal),
        // An internal function supplied as injected PHP (`curl_exec()`) is no user callee either.
        None => super::scalar_param_guards::is_prelude_function(callable),
    }
}

/// The `, called in FILE on line N` clause of a runtime binding `TypeError`, or nothing when the
/// callee is one php implements internally (an internal method, or a prelude-provided function
/// such as `curl_exec()`): php names no call site for those.
fn called_in_clause(ctx: &LoweringContext<'_, '_>, line: u32) -> String {
    if call_description_is_internal_method(ctx) {
        return String::new();
    }
    format!(", called in {} on line {}", ctx.source_path().unwrap_or("unknown"), line)
}

/// Whether class or interface `source` is `target`, extends it or implements it.
pub(super) fn nominal_class_implements_or_extends(
    ctx: &LoweringContext<'_, '_>,
    source: &str,
    target: &str,
) -> bool {
    fn interface_extends(
        ctx: &LoweringContext<'_, '_>,
        interface: &str,
        target: &str,
        depth: usize,
    ) -> bool {
        if interface.eq_ignore_ascii_case(target) {
            return true;
        }
        depth < 32
            && ctx.interfaces.get(interface).is_some_and(|info| {
                info.parents.iter().any(|parent| interface_extends(ctx, parent, target, depth + 1))
            })
    }
    let mut current = Some(source.to_string());
    while let Some(name) = current {
        if name.eq_ignore_ascii_case(target) {
            return true;
        }
        let Some(info) = ctx.classes.get(name.as_str()) else {
            return interface_extends(ctx, &name, target, 0);
        };
        if info
            .interfaces
            .iter()
            .any(|interface| interface_extends(ctx, interface, target, 0))
        {
            return true;
        }
        current = info.parent.clone();
    }
    false
}

/// Checks the active tag of a boxed gradual value against a declared scalar/array union.
fn guard_gradual_union_param(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    expected: &PhpType,
    span: Option<crate::span::Span>,
) -> LoweredValue {
    let source_type = ctx.builder.value_php_type(value.value).clone();
    if !crate::types::param_binding::gradual_union_requires_runtime_param_guard(
        expected,
        &source_type,
    ) {
        return value;
    }
    let type_name = ctx.intern_string(&expected.to_string());
    ctx.emit_value(
        Op::RuntimeCall,
        vec![value.value],
        Some(Immediate::ParameterType {
            name: type_name,
            strict_types: ctx.php_strict_types,
        }),
        expected.clone(),
        effects_lookup::runtime_effects(),
        span,
    )
}

/// Returns whether a declared union is exactly PHP's nullable-string parameter type.
fn is_nullable_string_param(ty: &PhpType) -> bool {
    let PhpType::Union(members) = ty else {
        return false;
    };
    members.len() == 2
        && members.iter().any(|member| matches!(member, PhpType::Str))
        && members.iter().any(|member| matches!(member, PhpType::Void))
}

/// Applies weak scalar string conversion to a boxed nullable-string argument after a runtime
/// guard has rejected values PHP cannot bind to this declaration.
fn coerce_gradual_nullable_string_param(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    declared_param_ty: &PhpType,
    span: Option<crate::span::Span>,
) -> LoweredValue {
    let guarded = guard_gradual_union_param(ctx, value, declared_param_ty, span);
    apply_nullable_string_param_cast(ctx, guarded, declared_param_ty, span)
}

/// Returns whether a declared parameter type takes PHP null.
fn declared_type_admits_null(ty: &PhpType) -> bool {
    match ty {
        PhpType::Void | PhpType::Mixed => true,
        PhpType::Union(members) => members.iter().any(declared_type_admits_null),
        _ => false,
    }
}

/// Binds a compact `?int` to a parameter that takes it only through a non-nullable `string` arm.
///
/// php's weak mode converts the int and throws a `TypeError` for the null, so the split has one
/// continuing edge: the null edge releases an owning source and throws, the other converts.
fn coerce_nullable_int_to_string_param(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    null_message: &str,
    span: crate::span::Span,
) -> LoweredValue {
    let is_null = ctx.emit_value(
        Op::IsNull,
        vec![value.value],
        None,
        PhpType::Bool,
        Op::IsNull.default_effects(),
        Some(span),
    );
    let split_initialized = ctx.initialized_slots_snapshot();
    let null_block = ctx.builder.create_named_block("param_cast.null", Vec::new());
    let scalar_block = ctx.builder.create_named_block("param_cast.scalar", Vec::new());
    ctx.builder.terminate(Terminator::CondBr {
        cond: is_null.value,
        then_target: null_block,
        then_args: Vec::new(),
        else_target: scalar_block,
        else_args: Vec::new(),
    });

    ctx.builder.position_at_end(null_block);
    ctx.restore_initialized_slots(split_initialized.clone());
    if ctx.value_is_owning_temporary(value) {
        crate::ir_lower::ownership::release_if_owned(ctx, value, Some(span));
    }
    let error = lower_expr(
        ctx,
        &Expr::new(
            ExprKind::NewObject {
                class_name: crate::names::Name::unqualified("TypeError"),
                args: vec![Expr::new(ExprKind::StringLiteral(null_message.to_string()), span)],
            },
            span,
        ),
    );
    ctx.builder.terminate(Terminator::Throw { value: error.value });

    ctx.builder.position_at_end(scalar_block);
    ctx.restore_initialized_slots(split_initialized);
    coerce_to_string_at_span(ctx, value, Some(span))
}

/// The builtin a reserved `__elephc_<builtin>[_<suffix>]` helper stands in for, with the name php
/// gives its parameter at `index`: the longest underscore prefix of the helper's name that is a
/// builtin in the shared contract.
fn reserved_helper_builtin(callable: &str, index: usize) -> Option<(String, Option<String>)> {
    let rest = callable.strip_prefix("__elephc_")?;
    let mut end = rest.len();
    loop {
        let candidate = &rest[..end];
        if let Some(contract) = elephc_builtin_contract::lookup(candidate) {
            let param = contract.params.get(index).map(|param| param.name.to_string());
            return Some((contract.name.to_string(), param));
        }
        end = rest[..end].rfind('_')?;
    }
}

/// Binds an `iterable` value to a reserved helper's `array` parameter the way php binds it to the
/// builtin the helper stands in for: an array converts, a Traversable raises php's `TypeError`
/// with the builtin's own message. `None` when the callee is not such a helper.
fn reserved_helper_iterable_guard(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    index: usize,
) -> Option<LoweredValue> {
    let (builtin, param) = ctx
        .call_description
        .as_deref()
        .and_then(|callable| reserved_helper_builtin(callable, index))?;
    let context = match param {
        Some(param) => format!("{builtin}(): Argument #{} (${param})", index + 1),
        None => format!("{builtin}(): Argument #{}", index + 1),
    };
    let context_data = ctx.intern_string(&context);
    let boxed = ctx.box_value_as_mixed(value, PhpType::Mixed, None);
    let checked = ctx.emit_value(
        Op::MixedToHash,
        vec![boxed.value],
        Some(Immediate::Data(context_data)),
        PhpType::AssocArray { key: Box::new(PhpType::Mixed), value: Box::new(PhpType::Mixed) },
        Op::MixedToHash.default_effects(),
        None,
    );
    crate::ir_lower::ownership::release_if_owned(ctx, boxed, None);
    Some(checked)
}

/// The message immediate of an argument binding op: `<prefix>\u{1}<tail>`, plus the callee's
/// declaration file and line when the checker recorded one for this argument.
fn argument_binding_message(
    ctx: &mut LoweringContext<'_, '_>,
    declared_param_ty: &PhpType,
    sig: &FunctionSig,
    index: usize,
    arg: &Expr,
) -> String {
    let mut param_name = sig.params.get(index).map(|(name, _)| name.as_str()).unwrap_or("arg");
    let mut callable = ctx.call_description.clone().unwrap_or_else(|| "call".to_string());
    // A reserved `__elephc_*` helper stands in for a builtin (`__elephc_array_reverse_gradual`
    // for `array_reverse()`): php's error names the builtin and its parameter, and there is no
    // userland call site to report.
    let helper_builtin = reserved_helper_builtin(&callable, index)
        .and_then(|(builtin, param)| param.map(|param| (builtin, param)));
    if let Some((builtin, param)) = &helper_builtin {
        callable = builtin.clone();
        param_name = param.as_str();
    }
    let tail = if helper_builtin.is_some() {
        String::new()
    } else {
        called_in_clause(ctx, arg.span.line)
    };
    let type_word = crate::types::diagnostic_names::php_type_name(declared_param_ty);
    let message = format!(
        "{}(): Argument #{} (${}) must be of type {}, \u{1}{}",
        callable,
        index + 1,
        param_name,
        type_word,
        tail
    );
    // php binds the argument inside the callee, so a deprecation the binding prints names the
    // callee's declaration line: the op publishes that site around its arms.
    let declaration = argument_declaration_span(ctx, arg);
    let mut message = message;
    if let Some(decl) = declaration {
        let file = definite_argument_errors::call_site_file(ctx, decl);
        message.push('\u{1}');
        message.push_str(&file);
        message.push('\u{1}');
        message.push_str(&decl.line.to_string());
    }
    message
}

/// The declared type a boxed argument binds through `Op::ArgumentMixedToUnion`, spelled as the
/// union of its members (`bool` is the one-member union), or `None` when the declaration is not a
/// bool or a union of scalars, `null` and arrays.
fn weak_union_param_target(declared: &PhpType) -> Option<PhpType> {
    match declared {
        PhpType::Bool => Some(PhpType::Union(vec![PhpType::Bool])),
        PhpType::Union(members)
            if declared.codegen_repr() == PhpType::Mixed
                && !members.is_empty()
                && members.iter().all(|member| {
                    matches!(
                        member,
                        PhpType::Int
                            | PhpType::Float
                            | PhpType::Str
                            | PhpType::Bool
                            | PhpType::False
                            | PhpType::Void
                            | PhpType::Array(_)
                            | PhpType::AssocArray { .. }
                    )
                }) =>
        {
            Some(declared.clone())
        }
        _ => None,
    }
}

/// Binds a boxed value to a declared `bool` or scalar-union parameter with php's coercive-mode
/// rules (`Op::ArgumentMixedToUnion`): the runtime tag picks the union member the way php does, and
/// a value no member takes is the callee's `TypeError`, naming the callee, the parameter and the
/// call site. The op hands back a fresh owned box; a `bool` parameter unboxes it.
fn bind_boxed_value_to_weak_union_param(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    target: PhpType,
    declared_param_ty: &PhpType,
    sig: &FunctionSig,
    index: usize,
    arg: &Expr,
) -> LoweredValue {
    let span = Some(arg.span);
    let boxed = if matches!(
        ctx.builder.value_php_type(value.value).codegen_repr(),
        PhpType::TaggedScalar
    ) {
        ctx.box_value_as_mixed(value, PhpType::Mixed, span)
    } else {
        value
    };
    let mut message = argument_binding_message(ctx, declared_param_ty, sig, index, arg);
    let trace_operands = attach_callee_frame_thunk(ctx, &mut message, arg);
    let data = ctx.intern_string(&message);
    let mut op_operands = vec![boxed.value];
    op_operands.extend(trace_operands);
    let bound = ctx.emit_owned_value(
        Op::ArgumentMixedToUnion,
        op_operands,
        Some(Immediate::Data(data)),
        target,
        Op::ArgumentMixedToUnion.default_effects(),
        span,
    );
    // The op only reads the box: a fresh box (a call result, a boxed compact nullable) is the
    // call's temporary and retires here.
    if ctx.value_is_owning_temporary(boxed) {
        crate::ir_lower::ownership::release_if_owned(ctx, boxed, span);
    }
    if boxed.value != value.value && ctx.value_is_owning_temporary(value) {
        crate::ir_lower::ownership::release_if_owned(ctx, value, span);
    }
    if *declared_param_ty != PhpType::Bool {
        return bound;
    }
    // The narrowing retires the owned box itself.
    crate::ir_lower::gradual_coercions::coerce_gradual_value_to_boundary(
        ctx,
        bound,
        &PhpType::Bool,
        span,
    )
}

/// php binds the argument inside the callee, so a refusal raises from the callee's frame: names
/// the callee-framed thunk (and, for a deferred binding, the failing index) at the end of an
/// argument-binding op's message immediate, and returns the call's other arguments, boxed, for
/// the op to carry after the failing operand so the frame lists them all.
fn attach_callee_frame_thunk(
    ctx: &mut LoweringContext<'_, '_>,
    message: &mut String,
    arg: &Expr,
) -> Vec<crate::ir::ValueId> {
    let mut trace_operands: Vec<crate::ir::ValueId> = Vec::new();
    let Some(decl) = argument_declaration_span(ctx, arg) else {
        return trace_operands;
    };
    let mut parts = message.split('\u{1}');
    let prefix = parts.next().unwrap_or("").to_string();
    let tail = parts.next().unwrap_or("").to_string();
    let Some((callee_label, _)) = prefix.split_once("(): ") else {
        return trace_operands;
    };
    let thunk = definite_argument_errors::register_runtime_type_binding_thunk(
        ctx, callee_label, &prefix, &tail, decl,
    );
    message.push('\u{1}');
    message.push_str(&thunk);
    if let Some((all, failing)) = ctx.binding_trace.clone() {
        message.push('\u{1}');
        message.push_str(&failing.to_string());
        for (position, other) in all.iter().enumerate() {
            if position == failing {
                continue;
            }
            // Carried as they are: codegen boxes them on the refusal path only, so a call whose
            // arguments bind pays nothing for the trace (no box, no owner record, no release).
            trace_operands.push(*other);
        }
    }
    trace_operands
}

/// Binds a boxed value to a declared `int` or `float` parameter with php's coercive-mode rules
/// (`Op::ArgumentMixedToInt` / `Op::ArgumentMixedToFloat`), naming the callee, the parameter and
/// the call site in the `TypeError` the way the null guard does.
fn bind_boxed_value_to_scalar_param(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    target: &PhpType,
    declared_param_ty: &PhpType,
    sig: &FunctionSig,
    index: usize,
    arg: &Expr,
) -> LoweredValue {
    let span = Some(arg.span);
    // A compact nullable scalar is not a heap box, and the op unboxes what it is given.
    let boxed = if matches!(
        ctx.builder.value_php_type(value.value).codegen_repr(),
        PhpType::TaggedScalar
    ) {
        ctx.box_value_as_mixed(value, PhpType::Mixed, span)
    } else {
        value
    };
    if crate::source::current_strict_types() {
        let callable = ctx
            .call_description
            .clone()
            .map(|label| super::scalar_param_guards::guard_callee_label(ctx, &label))
            .unwrap_or_else(|| "call".to_string());
        let param_name = sig.params.get(index).map(|(name, _)| name.as_str()).unwrap_or("arg");
        let prefix = format!(
            "{}(): Argument #{} (${}) must be of type {}, ",
            callable,
            index + 1,
            param_name,
            crate::types::diagnostic_names::php_type_name(declared_param_ty),
        );
        let suffix = format!(" given{}", called_in_clause(ctx, arg.span.line));
        let converted = super::scalar_param_guards::emit_scalar_guard(
            ctx,
            boxed,
            target,
            &prefix,
            &suffix,
            arg.span,
            super::scalar_param_guards::ScalarGuardEmit {
                release_on_refusal: true,
                also_release: Vec::new(),
                diagnostic_span: arg.span,
                complete: false,
                framed: None,
            },
        )
        .expect("a numeric scalar guard returns the converted scalar");
        if boxed.value != value.value && ctx.value_is_owning_temporary(value) {
            crate::ir_lower::ownership::release_if_owned(ctx, value, span);
        }
        return converted;
    }
    let mut message = argument_binding_message(ctx, declared_param_ty, sig, index, arg);
    let trace_operands = attach_callee_frame_thunk(ctx, &mut message, arg);
    let data = ctx.intern_string(&message);
    let (op, result_type) = if *target == PhpType::Int {
        (Op::ArgumentMixedToInt, PhpType::Int)
    } else {
        (Op::ArgumentMixedToFloat, PhpType::Float)
    };
    let mut op_operands = vec![boxed.value];
    op_operands.extend(trace_operands);
    let bound = ctx.emit_value(
        op,
        op_operands,
        Some(Immediate::Data(data)),
        result_type,
        op.default_effects(),
        span,
    );
    // The op only reads the box: a fresh box (a call result, a boxed compact nullable) is the
    // call's temporary and retires here, as the plain cast it replaces consumed it.
    if ctx.value_is_owning_temporary(boxed) {
        crate::ir_lower::ownership::release_if_owned(ctx, boxed, span);
    }
    if boxed.value != value.value && ctx.value_is_owning_temporary(value) {
        crate::ir_lower::ownership::release_if_owned(ctx, value, span);
    }
    bound
}

/// The `int` or `float` a declared parameter type binds, and whether it also admits null
/// (`?int`, `?float`, `int|null`). `None` for every other declared type.
fn numeric_scalar_target(declared: &PhpType) -> Option<(PhpType, bool)> {
    match declared {
        PhpType::Int | PhpType::Float => Some((declared.clone(), false)),
        PhpType::Union(members) if members.len() == 2 && members.contains(&PhpType::Void) => {
            members
                .iter()
                .find(|member| matches!(member, PhpType::Int | PhpType::Float))
                .map(|member| (member.clone(), true))
        }
        _ => None,
    }
}

/// Binds a boxed value to a nullable `int`/`float` parameter: null stays null, every other value
/// binds through the same run-time verdict as the non-nullable parameter, and the merge hands the
/// callee its compact nullable storage (never the box, which the callee would read as a number).
fn bind_nullable_boxed_value_to_scalar_param(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    declared_param_ty: &PhpType,
    target: &PhpType,
    sig: &FunctionSig,
    index: usize,
    arg: &Expr,
) -> LoweredValue {
    let span = Some(arg.span);
    let source_span = arg.span;
    let is_null = ctx.emit_value(
        Op::IsNull,
        vec![value.value],
        None,
        PhpType::Bool,
        Op::IsNull.default_effects(),
        span,
    );
    let temp_name = ctx.declare_owned_hidden_temp(declared_param_ty.clone());
    let split_initialized = ctx.initialized_slots_snapshot();
    let null_block = ctx.builder.create_named_block("nullable_param.null", Vec::new());
    let scalar_block = ctx.builder.create_named_block("nullable_param.scalar", Vec::new());
    let merge_block = ctx.builder.create_named_block("nullable_param.merge", Vec::new());
    ctx.builder.terminate(Terminator::CondBr {
        cond: is_null.value,
        then_target: null_block,
        then_args: Vec::new(),
        else_target: scalar_block,
        else_args: Vec::new(),
    });

    ctx.builder.position_at_end(null_block);
    ctx.restore_initialized_slots(split_initialized.clone());
    let null_value = ctx.emit_value(
        Op::ConstNull,
        Vec::new(),
        None,
        PhpType::Void,
        Op::ConstNull.default_effects(),
        span,
    );
    store_value_into_temp(ctx, &temp_name, declared_param_ty.clone(), null_value, source_span);
    if ctx.value_is_owning_temporary(value) {
        crate::ir_lower::ownership::release_if_owned(ctx, value, span);
    }
    let null_initialized = ctx.initialized_slots_snapshot();
    branch_to(ctx, merge_block);

    ctx.builder.position_at_end(scalar_block);
    ctx.restore_initialized_slots(split_initialized.clone());
    let bound = bind_boxed_value_to_scalar_param(ctx, value, target, declared_param_ty, sig, index, arg);
    store_value_into_temp(ctx, &temp_name, declared_param_ty.clone(), bound, source_span);
    let scalar_initialized = ctx.initialized_slots_snapshot();
    branch_to(ctx, merge_block);

    ctx.builder.position_at_end(merge_block);
    ctx.restore_initialized_slots(merge_initialized_slots_for_expr(
        &split_initialized,
        null_initialized,
        true,
        scalar_initialized,
        true,
    ));
    take_owned_temp(ctx, &temp_name, source_span)
}

/// php's `Class::method` label of the internal method being called (the declaring class, as php
/// names it in a binding diagnostic), or `None` when the call is not to an internal method.
fn internal_method_label(ctx: &LoweringContext<'_, '_>) -> Option<String> {
    let description = ctx.call_description.as_deref()?;
    let (class, method) = description.split_once("::")?;
    let class = class.trim_start_matches('\\');
    let info = ctx.classes.get(class)?;
    let key = crate::names::php_symbol_key(method);
    let declaring = info
        .method_declaring_classes
        .get(&key)
        .map(|name| name.trim_start_matches('\\').to_string())
        .unwrap_or_else(|| class.to_string());
    ctx.classes
        .get(declaring.as_str())
        .is_some_and(|declaring_info| declaring_info.is_internal)
        .then(|| format!("{}::{}", declaring, method))
}

thread_local! {
    /// Set while the non-null arm of [`bind_boxed_null_to_internal_scalar_param`] re-enters the
    /// ordinary parameter coercion, so that arm does not split on null a second time.
    static INTERNAL_NULL_SPLIT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Binds a boxed value to an internal method's non-nullable scalar parameter: a null takes php's
/// 8.1 deprecation and the type's zero (as a literal null does), any other value the ordinary
/// coercion of that parameter.
fn bind_boxed_null_to_internal_scalar_param(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    param_ty: &PhpType,
    label: &str,
    value: LoweredValue,
    arg: &Expr,
) -> LoweredValue {
    let span = Some(arg.span);
    let source_span = arg.span;
    let is_null = ctx.emit_value(
        Op::IsNull,
        vec![value.value],
        None,
        PhpType::Bool,
        Op::IsNull.default_effects(),
        span,
    );
    let temp_name = ctx.declare_owned_hidden_temp(param_ty.clone());
    let split_initialized = ctx.initialized_slots_snapshot();
    let null_block = ctx.builder.create_named_block("internal_param.null", Vec::new());
    let scalar_block = ctx.builder.create_named_block("internal_param.scalar", Vec::new());
    let merge_block = ctx.builder.create_named_block("internal_param.merge", Vec::new());
    ctx.builder.terminate(Terminator::CondBr {
        cond: is_null.value,
        then_target: null_block,
        then_args: Vec::new(),
        else_target: scalar_block,
        else_args: Vec::new(),
    });

    ctx.builder.position_at_end(null_block);
    ctx.restore_initialized_slots(split_initialized.clone());
    let zero = bind_null_to_internal_scalar_param(ctx, sig, index, param_ty, label, arg);
    store_value_into_temp(ctx, &temp_name, param_ty.clone(), zero, source_span);
    if ctx.value_is_owning_temporary(value) {
        crate::ir_lower::ownership::release_if_owned(ctx, value, span);
    }
    let null_initialized = ctx.initialized_slots_snapshot();
    branch_to(ctx, merge_block);

    ctx.builder.position_at_end(scalar_block);
    ctx.restore_initialized_slots(split_initialized.clone());
    INTERNAL_NULL_SPLIT.with(|flag| flag.set(true));
    let bound = coerce_scalar_arg_to_param_storage(ctx, sig, index, value, arg);
    INTERNAL_NULL_SPLIT.with(|flag| flag.set(false));
    store_value_into_temp(ctx, &temp_name, param_ty.clone(), bound, source_span);
    let scalar_initialized = ctx.initialized_slots_snapshot();
    branch_to(ctx, merge_block);

    ctx.builder.position_at_end(merge_block);
    ctx.restore_initialized_slots(merge_initialized_slots_for_expr(
        &split_initialized,
        null_initialized,
        true,
        scalar_initialized,
        true,
    ));
    take_owned_temp(ctx, &temp_name, source_span)
}

/// Binds a literal null to an internal method's non-nullable scalar parameter: php's
/// `Passing null to parameter #N ($x) of type T is deprecated`, then the type's zero value.
fn bind_null_to_internal_scalar_param(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    param_ty: &PhpType,
    label: &str,
    arg: &Expr,
) -> LoweredValue {
    let span = Some(arg.span);
    let param_name = sig.params.get(index).map(|(name, _)| name.as_str()).unwrap_or("arg");
    let message = format!(
        "Deprecated: {}(): Passing null to parameter #{} (${}) of type {} is deprecated\n",
        label,
        index + 1,
        param_name,
        crate::types::diagnostic_names::php_type_name(param_ty)
    );
    let data = ctx.intern_string(&message);
    ctx.emit_void(
        Op::Warn,
        Vec::new(),
        Some(Immediate::Data(data)),
        Op::Warn.default_effects(),
        span,
    );
    match param_ty {
        PhpType::Int => ctx.emit_value(
            Op::ConstI64, Vec::new(), Some(Immediate::I64(0)), PhpType::Int,
            Op::ConstI64.default_effects(), span,
        ),
        PhpType::Float => ctx.emit_value(
            Op::ConstF64, Vec::new(), Some(Immediate::F64(0.0)), PhpType::Float,
            Op::ConstF64.default_effects(), span,
        ),
        PhpType::Bool => ctx.emit_value(
            Op::ConstBool, Vec::new(), Some(Immediate::Bool(false)), PhpType::Bool,
            Op::ConstBool.default_effects(), span,
        ),
        _ => {
            let empty = ctx.intern_string("");
            ctx.emit_value(
                Op::ConstStr, Vec::new(), Some(Immediate::Data(empty)), PhpType::Str,
                Op::ConstStr.default_effects(), span,
            )
        }
    }
}

/// Checks a compact nullable integer before passing it to a declared `int` parameter.
fn guard_nullable_int_param(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    expected: &PhpType,
    span: Option<crate::span::Span>,
) -> LoweredValue {
    let source_type = ctx.builder.value_php_type(value.value).codegen_repr();
    if !crate::types::param_binding::nullable_int_requires_runtime_param_guard(
        expected,
        &source_type,
    ) {
        return value;
    }
    ctx.emit_value(
        Op::RuntimeCall,
        vec![value.value],
        None,
        PhpType::Int,
        effects_lookup::runtime_effects(),
        span,
    )
}

/// Throws php's `TypeError` for a null reaching a non-nullable `int` parameter, naming the
/// function, the parameter and the call site (`f(): Argument #1 ($x) must be of type int, null
/// given, called in /app.php on line 4`), and continues in the block where the value is not null.
fn guard_null_for_int_param(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    sig: &FunctionSig,
    index: usize,
    arg: &Expr,
) {
    let span = Some(arg.span);
    let is_null = ctx.emit_value(
        Op::IsNull,
        vec![value.value],
        None,
        PhpType::Bool,
        Op::IsNull.default_effects(),
        span,
    );
    let rejected = ctx.builder.create_named_block("int.arg.null", Vec::new());
    let accepted = ctx.builder.create_named_block("int.arg.accepted", Vec::new());
    ctx.builder.terminate(Terminator::CondBr {
        cond: is_null.value,
        then_target: rejected,
        then_args: Vec::new(),
        else_target: accepted,
        else_args: Vec::new(),
    });
    ctx.builder.position_at_end(rejected);
    let param_name = sig.params.get(index).map(|(name, _)| name.as_str()).unwrap_or("arg");
    let callable = ctx.call_description.as_deref().unwrap_or("call");
    let message = format!(
        "{}(): Argument #{} (${}) must be of type int, null given{}",
        callable,
        index + 1,
        param_name,
        called_in_clause(ctx, arg.span.line),
    );
    // php binds inside the callee: a user function's refusal is raised from its own frame.
    if let (Some(decl), Some((callee_label, _))) =
        (argument_declaration_span(ctx, arg), message.split_once("(): "))
    {
        let callee_label = callee_label.to_string();
        let boxed = ctx.box_value_as_mixed(value, PhpType::Mixed, span);
        definite_argument_errors::call_binding_error_thunk(
            ctx, arg.span, &callee_label, &message, decl, &[boxed.value],
        );
        ctx.builder.terminate(Terminator::Unreachable);
        ctx.builder.position_at_end(accepted);
        return;
    }
    let exception = lower_expr(
        ctx,
        &Expr::new(
            ExprKind::NewObject {
                class_name: Name::unqualified("TypeError"),
                args: vec![Expr::new(ExprKind::StringLiteral(message), arg.span)],
            },
            arg.span,
        ),
    );
    ctx.builder.terminate(Terminator::Throw { value: exception.value });
    ctx.builder.position_at_end(accepted);
}

/// Whether `value` is, through ownership-only forwarding, a `Mixed` cell this lowering boxed
/// around a statically typed value.
///
/// The positional argument step already boxes a typed source for a union parameter (the checker
/// proved its type, and php's weak mode converts a float or bool bound to `string|int`), so the
/// runtime tag guard of the reordered pass must only see values whose tag is not known statically.
fn value_is_box_of_static_value(
    ctx: &LoweringContext<'_, '_>,
    mut value: crate::ir::ValueId,
) -> bool {
    while let Some(producer) = ctx.builder.value_defining_instruction(value) {
        match producer.op {
            Op::MixedBox => return true,
            Op::Acquire | Op::Borrow | Op::Move => match producer.operands.first() {
                Some(&source) => value = source,
                None => return false,
            },
            _ => return false,
        }
    }
    false
}

/// Whether `value` is a Mixed cell that boxes a literal `null` (a defaulted `= null` argument).
fn value_is_boxed_literal_null(ctx: &LoweringContext<'_, '_>, value: crate::ir::ValueId) -> bool {
    let Some(boxed) = ctx.builder.value_defining_instruction(value) else {
        return false;
    };
    boxed.op == Op::MixedBox
        && boxed.operands.first().is_some_and(|&inner| {
            ctx.builder
                .value_defining_instruction(inner)
                .is_some_and(|inner| inner.op == Op::ConstNull)
        })
}

/// What `guard_nominal_object_param` emits for one operand: the class the runtime check names and
/// whether the operand is a gradual (boxed) value whose box the guard narrows.
struct NominalGuardPlan {
    /// Class the emitted `NominalObject` check compares against.
    target_name: String,
    /// True when the operand is a boxed `Mixed`/union value rather than a statically typed object.
    gradual_source: bool,
}

/// Decides whether a declared object parameter gets a runtime nominal guard for `value`.
///
/// Both the guard itself and `operand_needs_param_coercion` ask this one question, so an operand the
/// guard lets through unchanged (an object whose class the checker already knows is accepted, a
/// literal `null` for a nullable parameter) is never published in the unwind chain for a guard that
/// will not be emitted.
fn plan_nominal_object_guard(
    ctx: &LoweringContext<'_, '_>,
    value: crate::ir::ValueId,
    expected: &PhpType,
) -> Option<NominalGuardPlan> {
    let source_php_type = ctx.builder.value_php_type(value).clone();
    let source_type = source_php_type.codegen_repr();
    // A literal `null` (a defaulted `?Throwable $previous = null`) is admitted by a nullable
    // object parameter by construction: no class check, and no box to carry one.
    if matches!(expected, PhpType::Union(members) if members.contains(&PhpType::Void))
        && (source_php_type == PhpType::Void || value_is_boxed_literal_null(ctx, value))
    {
        return None;
    }
    // A union naming several classes still has ONE that a value of this argument's own class
    // could be; see `nominal_object_boundary_target_for_source`. That target is resolved BEFORE
    // the `needs_nominal_guard` test, because the two `*_requires_runtime_nominal_guard`
    // predicates both ask `nominal_object_boundary_target`, which turns such a union away — the
    // guard would have been skipped entirely and a class PHP rejects would have crossed silently.
    let narrowed_target = crate::types::param_binding::nominal_object_boundary_target_for_source(
        expected,
        &source_php_type,
        &|candidate, source| nominal_boundary_classes_are_related(ctx, candidate, source),
    );
    let gradual_source =
        crate::types::param_binding::gradual_object_requires_runtime_nominal_guard(
            expected,
            &source_type,
        )
        || (narrowed_target.is_some()
            && matches!(source_type, PhpType::Mixed | PhpType::Union(_)));
    let needs_nominal_guard = gradual_source
        || narrowed_target.is_some()
        || crate::types::param_binding::object_requires_runtime_nominal_guard(
            expected,
            &source_type,
        );
    if !needs_nominal_guard
        || param_accepts_object_without_string_coercion(ctx, expected, &source_type)
        || (!gradual_source && instantiation_widening_already_admitted(ctx, expected, &source_type))
    {
        return None;
    }
    let target_name = crate::types::param_binding::nominal_object_boundary_target(expected)
        .or(narrowed_target)?;
    Some(NominalGuardPlan { target_name, gradual_source })
}

/// Probes a user function's class-typed argument and raises php's binding `TypeError` from the
/// callee's frame when it is refused (`f(): Argument #1 ($x) must be of type B, C given, called
/// in F on line L`). Does nothing without the callee's declaration, for an internal method, or
/// for a statically known class (the guard op alone answers those).
fn precheck_nominal_object_param(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    expected: &PhpType,
    target_name: &str,
    sig: &FunctionSig,
    index: usize,
    arg: &Expr,
) {
    let Some(decl) = argument_declaration_span(ctx, arg) else {
        return;
    };
    // Only a single class (nullable or not): a union of classes answers through its own guard.
    let single_class = match expected {
        PhpType::Object(_) => true,
        PhpType::Union(members) => {
            members.len() == 2
                && members.iter().filter(|member| matches!(member, PhpType::Object(_))).count() == 1
                && members.contains(&PhpType::Void)
        }
        _ => false,
    };
    if !single_class
        || call_description_is_internal_method(ctx)
        || !matches!(
            ctx.builder.value_type(value.value),
            IrType::Heap(IrHeapKind::Mixed | IrHeapKind::Union | IrHeapKind::Object)
        )
    {
        return;
    }
    let Some(callable) = ctx.call_description.clone() else {
        return;
    };
    let span = Some(arg.span);
    let nullable = matches!(expected, PhpType::Union(members) if members.contains(&PhpType::Void));
    let boxed_source = !matches!(ctx.builder.value_type(value.value), IrType::Heap(IrHeapKind::Object));
    let class_data = ctx.intern_class_name(target_name);
    let initialized = ctx.initialized_slots_snapshot();
    let accepted = ctx.builder.create_named_block("object.param.accepted", Vec::new());
    let rejected = ctx.builder.create_named_block("object.param.rejected", Vec::new());
    if nullable && boxed_source {
        let is_null = ctx.emit_value(
            Op::IsNull,
            vec![value.value],
            None,
            PhpType::Bool,
            Op::IsNull.default_effects(),
            span,
        );
        let probe = ctx.builder.create_named_block("object.param.probe", Vec::new());
        ctx.builder.terminate(Terminator::CondBr {
            cond: is_null.value,
            then_target: accepted,
            then_args: Vec::new(),
            else_target: probe,
            else_args: Vec::new(),
        });
        ctx.builder.position_at_end(probe);
    }
    let is_instance = ctx.emit_value(
        Op::InstanceOf,
        vec![value.value],
        Some(Immediate::Data(class_data)),
        PhpType::Bool,
        Op::InstanceOf.default_effects(),
        span,
    );
    ctx.builder.terminate(Terminator::CondBr {
        cond: is_instance.value,
        then_target: accepted,
        then_args: Vec::new(),
        else_target: rejected,
        else_args: Vec::new(),
    });
    ctx.builder.position_at_end(rejected);
    ctx.restore_initialized_slots(initialized.clone());
    throw_runtime_class_binding_error(ctx, value, expected, &callable, sig, index, arg, decl);
    ctx.builder.position_at_end(accepted);
    ctx.restore_initialized_slots(initialized);
}

/// Raises, from the callee's frame, php's binding `TypeError` for a class-typed parameter whose
/// argument failed its run-time class probe (`f(): Argument #1 ($x) must be of type B, C given,
/// called in F on line L`); the runtime type word names the value that was refused.
fn throw_runtime_class_binding_error(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    expected: &PhpType,
    callable: &str,
    sig: &FunctionSig,
    index: usize,
    arg: &Expr,
    decl: Span,
) {
    let span = Some(arg.span);
    let param_name = sig.params.get(index).map(|(name, _)| name.as_str()).unwrap_or("arg");
    let source = ctx.source_path().unwrap_or("unknown").to_string();
    let prefix = format!(
        "{}(): Argument #{} (${}) must be of type {}, ",
        callable,
        index + 1,
        param_name,
        crate::types::diagnostic_names::php_type_name(expected)
    );
    let tail = format!(", called in {} on line {}", source, arg.span.line);
    let boxed = ctx.box_value_as_mixed(value, PhpType::Mixed, span);
    if boxed.value != value.value && ctx.value_is_owning_temporary(value) {
        crate::ir_lower::ownership::release_if_owned(ctx, value, span);
    }
    let operand = definite_argument_errors::root_thunk_operand(ctx, boxed, arg.span);
    let thunk = definite_argument_errors::register_runtime_type_binding_thunk(
        ctx, callable, &prefix, &tail, decl,
    );
    definite_argument_errors::call_registered_binding_error_thunk(ctx, arg.span, &thunk, &[operand]);
    ctx.builder.terminate(Terminator::Unreachable);
}

/// Inserts the runtime class guard required by a declared object parameter.
///
/// The checker only admits this path for by-value source declarations. Nullable target storage
/// is boxed again after the object check so the callee still receives its declared union ABI.
fn guard_nominal_object_param(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    expected: &PhpType,
    span: Option<crate::span::Span>,
    binding: Option<(&FunctionSig, usize, &Expr)>,
) -> LoweredValue {
    let Some(plan) = plan_nominal_object_guard(ctx, value.value, expected) else {
        return value;
    };
    let NominalGuardPlan { target_name, gradual_source } = plan;
    // php raises the refusal inside the callee, naming the function and the parameter: a user
    // function's argument is probed first, and a rejected one reaches the callee-framed thunk.
    if let Some((sig, index, arg)) = binding {
        precheck_nominal_object_param(ctx, value, expected, &target_name, sig, index, arg);
    }
    let target_data = ctx.intern_class_name(&target_name);
    let guarded_type = if gradual_source {
        expected.clone()
    } else {
        PhpType::Object(target_name.clone())
    };
    let guarded = ctx.emit_value(
        Op::RuntimeCall,
        vec![value.value],
        Some(Immediate::NominalObject {
            target: target_data,
            boundary: crate::ir::NominalObjectBoundary::Parameter,
        }),
        guarded_type,
        effects_lookup::runtime_effects(),
        span,
    );
    // A guard that narrows an owned Mixed argument (a property read, a call result) to a concrete
    // object hands back an independently retained payload, so the argument's own box has no
    // consumer left and is retired here; a guard that FORWARDS the cell keeps it live.
    if gradual_source
        && !matches!(
            ctx.builder.value_php_type(guarded.value).codegen_repr(),
            PhpType::Mixed | PhpType::Union(_)
        )
        && ctx.value_is_owning_temporary(value)
    {
        crate::ir_lower::ownership::release_if_owned(ctx, value, span);
    }
    if !gradual_source && expected.codegen_repr() == PhpType::Mixed {
        ctx.box_value_as_mixed(guarded, expected.clone(), span)
    } else {
        guarded
    }
}

/// Returns whether a statically typed instantiation (`Box<Dog>`) reaches a parameter naming
/// another instantiation of the same template (`Box<Animal>`) because the checker admitted the
/// widening under a `+T` / `-T` variance marker.
///
/// The checker already refused every pairing its variance rule rejects, and monomorphised
/// instantiations are distinct, unrelated classes at runtime, so the nominal guard would throw
/// on exactly the programs the checker accepted. The source's ancestors are walked too, so a
/// `class DogBox extends Box<Dog>` argument is covered.
fn instantiation_widening_already_admitted(
    ctx: &LoweringContext<'_, '_>,
    expected: &PhpType,
    actual: &PhpType,
) -> bool {
    let Some(target) = crate::types::param_binding::nominal_object_boundary_target(expected) else {
        return false;
    };
    let target = target.trim_start_matches('\\');
    let Some((target_base, _)) = target.split_once('<') else {
        return false;
    };
    let PhpType::Object(actual_name) = actual else {
        return false;
    };
    let mut current = Some(actual_name.trim_start_matches('\\').to_string());
    while let Some(name) = current {
        if let Some((base, _)) = name.split_once('<') {
            if base.eq_ignore_ascii_case(target_base) {
                return true;
            }
        }
        current = ctx
            .classes
            .get(name.as_str())
            .and_then(|class_info| class_info.parent.clone());
    }
    false
}

/// Returns whether an object argument already satisfies a declared parameter without selecting
/// a weakly coercive `string` arm.
///
/// PHP resolves a union by identity before coercion: an object implementing `IteratorAggregate`
/// remains an object for `string|iterable`, even when it also implements `Stringable`. This
/// mirrors the checker's object/iterable/callable acceptance so lowering only consumes the
/// checker's weak-string proof when no non-string member already accepts the object.
pub(in crate::ir_lower) fn param_accepts_object_without_string_coercion(
    ctx: &LoweringContext<'_, '_>,
    expected: &PhpType,
    actual: &PhpType,
) -> bool {
    let PhpType::Object(actual_name) = actual else {
        return false;
    };
    match expected {
        PhpType::Mixed => true,
        // An object that is not `Stringable` can never take the union's `string` arm, so php binds
        // it to a class-like member -- one its static type need not name: a value typed by one
        // interface is routinely an instance of another. Symfony narrows `$user` to
        // `UserInterface` and passes it to `getPasswordHasher(string|PasswordAuthenticatedUser
        // Interface|...)`; the `string` arm cast the entity, and every demo login died on "Object
        // of class App\Entity\User could not be converted to string".
        PhpType::Union(members)
            if members.iter().any(|member| matches!(member, PhpType::Object(_)))
                && !object_name_satisfies_interface_for_ir(ctx, actual_name, "Stringable") =>
        {
            true
        }
        PhpType::Union(members) => members
            .iter()
            .any(|member| param_accepts_object_without_string_coercion(ctx, member, actual)),
        PhpType::Object(expected_name) => {
            expected_name.is_empty()
                || class_extends_class(ctx, actual_name, expected_name)
                || object_name_satisfies_interface_for_ir(ctx, actual_name, expected_name)
        }
        PhpType::Iterable => {
            object_name_satisfies_interface_for_ir(ctx, actual_name, "Traversable")
                || object_name_satisfies_interface_for_ir(ctx, actual_name, "Iterator")
                || object_name_satisfies_interface_for_ir(ctx, actual_name, "IteratorAggregate")
        }
        PhpType::Callable => actual.is_closure_object(),
        _ => false,
    }
}

/// Checks a `mixed` or `object|null` argument against a class-like parameter it reaches
/// through `ParamBinding::ObjectGuard`, when the instance guard below cannot.
///
/// That guard re-reads its argument to name the runtime type, so it only covers side-effect
/// free sources bound to one class. This one names the type from a rooted copy, which covers
/// every source and the nullable and union declarations whose storage stays boxed. A raw object
/// declaration receives the unboxed payload.
///
/// When the call deferred its parameter checks (`DeferredObjectParamChecks`), the decision is
/// recorded and the boxed value returned unchanged: `coerce_operands_to_params_with_checks`
/// runs the check after every argument was evaluated, as PHP does.
fn guard_runtime_object_param(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    value: LoweredValue,
    arg: &Expr,
) -> Option<LoweredValue> {
    let (_, param_ty) = sig.params.get(index)?;
    // A parameter without a declaration has no type for PHP to refuse: its class-like type is
    // only what the program was inferred to pass, so no site builds a TypeError for it.
    if !sig.declared_params.get(index).copied().unwrap_or(false) { return None; }
    let boundary = runtime_object_param_boundary(ctx, param_ty, value.value, arg)?;
    // The re-reading guard tests `instanceof`, which a closure passes for a bare `object`
    // parameter; this one keeps closures out of that raw object storage.
    let bare_object = matches!(param_ty, PhpType::Object(class)
        if class.is_empty() || class.eq_ignore_ascii_case("object"));
    if let (PhpType::Object(class_name), true) = (param_ty, !bare_object) {
        let source_ty = argument_static_type(ctx, arg)
            .unwrap_or_else(|| ctx.builder.value_php_type(value.value));
        let guarded_by_rereading = union_object_guard_word(&source_ty, class_name).is_some()
            || (matches!(arg.kind, ExprKind::Variable(_) | ExprKind::This)
                && source_ty.codegen_repr() == PhpType::Mixed);
        // Once an earlier parameter's check was deferred, this one is deferred too, so the
        // parameters are checked in declaration order.
        if guarded_by_rereading && !earlier_object_param_check_deferred(ctx) {
            return None;
        }
    }
    if defer_object_param_check(ctx, sig, index, arg.span) {
        return Some(pin_evaluated_call_argument(ctx, value, arg.span));
    }
    Some(emit_object_param_guard(ctx, sig, index, value, &boundary, arg.span))
}

/// Emits the runtime class check of regular parameter `index` and, for raw object storage,
/// unboxes the accepted value.
fn emit_object_param_guard(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    value: LoweredValue,
    boundary: &crate::types::object_boundary::ObjectBoundary,
    span: Span,
) -> LoweredValue {
    let param_ty = &sig.params[index].1;
    let (prefix, suffix) = object_param_error_parts(ctx, sig, index, param_ty, span);
    let release = ctx.value_needs_release_after_use(value);
    // php binds the argument inside the callee: a user function's refusal is raised from a
    // callee-framed thunk (its frame lists the call's arguments), as the other binding
    // refusals are; an internal callee has no such frame.
    let callee_decl = (!call_description_is_internal_method(ctx))
        .then(|| argument_declaration_span_at(ctx, span))
        .flatten();
    let value = if let Some(decl) = callee_decl {
        let (text, text_suffix) = param_error_text(ctx, sig, index, param_ty, span);
        let callee_label = text.split_once("(): ").map(|(label, _)| label.to_string());
        match callee_label {
            Some(callee_label) => crate::ir_lower::object_boundary_checks::guard_runtime_object_value_with(
                ctx, value, boundary, span, |ctx, rejected| {
                    let operand = definite_argument_errors::root_thunk_operand(ctx, rejected, span);
                    let thunk = definite_argument_errors::register_runtime_type_binding_thunk(
                        ctx, &callee_label, &text,
                        text_suffix.strip_prefix(" given").unwrap_or(&text_suffix), decl,
                    );
                    definite_argument_errors::call_registered_binding_error_thunk(
                        ctx, span, &thunk, &[operand],
                    );
                    ctx.builder.terminate(Terminator::Unreachable);
                },
            ),
            None => crate::ir_lower::object_boundary_checks::guard_runtime_object_value(
                ctx, value, boundary, prefix, &suffix, release, span,
            ),
        }
    } else {
        crate::ir_lower::object_boundary_checks::guard_runtime_object_value(
            ctx, value, boundary, prefix, &suffix, release, span,
        )
    };
    if !matches!(param_ty, PhpType::Object(_)) || callee_reflects_boxed_object(ctx) {
        return value;
    }
    let result = ctx.emit_owned_value(Op::MixedUnbox, vec![value.value], None, param_ty.clone(),
        Op::mixed_unbox_effects(param_ty), Some(span));
    release_coerced_source_if_owned(ctx, value, Some(span));
    result
}

/// Builds the `TypeError` text around the runtime type for argument `index` declared as
/// `declared`: `f(): Argument #N ($p) must be of type T, ` and ` given, called in F on line L`.
fn object_param_error_parts(
    ctx: &LoweringContext<'_, '_>, sig: &FunctionSig, index: usize, declared: &PhpType, span: Span,
) -> (Expr, String) {
    let (prefix, suffix) = param_error_text(ctx, sig, index, declared, span);
    (Expr::string_lit(prefix), suffix)
}

/// The text of `object_param_error_parts`.
fn param_error_text(
    ctx: &LoweringContext<'_, '_>, sig: &FunctionSig, index: usize, declared: &PhpType, span: Span,
) -> (String, String) {
    let param_name = &sig.params[index].0;
    let callable = ctx.call_description.as_deref().unwrap_or("call").to_string();
    let prefix = format!(
        "{callable}(): Argument #{} (${param_name}) must be of type {}, ",
        index + 1,
        crate::types::diagnostic_names::php_type_name(declared),
    );
    // PHP names the calling file and line only for a callee declared in PHP source; the
    // TypeError of an internal method (`Exception::__construct()`) ends at "given".
    if super::scalar_param_guards::is_internal_class_callee(ctx, &callable) {
        return (prefix, " given".to_string());
    }
    // PHP's "called in" names the line where the call starts, not the argument's line.
    let line = ctx.call_site_span.map_or(span.line, |call| call.line);
    (prefix, format!(" given{}", called_in_clause(ctx, line)))
}

/// The check a caller runs for a `mixed` local bound to a by-reference parameter.
enum ReferenceParamCheck {
    /// A class-like declaration (`T`, `?T`, `A|B|null`, `object`).
    Object(PhpType, crate::types::object_boundary::ObjectBoundary),
    /// Another union of `null`, arrays and objects (`?array`, `array|A`), which the callee
    /// entry checks as well (`reference_parameter_needs_entry_guard`).
    Entry(PhpType),
}

/// Returns the check by-reference parameter `index` needs for a `mixed` local, if any.
///
/// A by-reference parameter whose declaration the signature widened to `mixed` storage keeps
/// its hint in `param_type_exprs`. Relative names (`self`, `static`, `parent`) name the
/// callee's class, which only its entry check can resolve, so they answer `None`.
fn reference_param_check(
    ctx: &LoweringContext<'_, '_>, sig: &FunctionSig, index: usize,
) -> Option<ReferenceParamCheck> {
    if !sig.declared_params.get(index).copied().unwrap_or(false) {
        return None;
    }
    let (_, ty) = sig.params.get(index)?;
    let declared = if *ty == PhpType::Mixed {
        ctx.type_expr_to_php_type_for_value(sig.param_type_exprs.get(index)?.as_ref()?)
    } else {
        ty.clone()
    };
    let relative = |class: &str| {
        let class = class.trim_start_matches('\\');
        ["self", "static", "parent"].iter().any(|word| class.eq_ignore_ascii_case(word))
    };
    let names_relative_class = match &declared {
        PhpType::Object(class) => relative(class),
        PhpType::Union(members) => members.iter()
            .any(|member| matches!(member, PhpType::Object(class) if relative(class))),
        _ => false,
    };
    if names_relative_class {
        return None;
    }
    if let Some(boundary) = crate::types::object_boundary::declared_object_boundary(&declared) {
        return Some(ReferenceParamCheck::Object(declared, boundary));
    }
    (crate::ir_lower::expr::reference_parameter_needs_entry_guard(&declared)
        // A builtin's by-reference scalar is an output (`similar_text(.., float &$percent)`):
        // php checks only a parameter whose source declaration spells a type.
        || (crate::ir_lower::expr::enum_argument_guards::reference_scalar_needs_entry_guard(&declared)
            && sig.param_type_exprs.get(index).is_some_and(Option::is_some)))
        .then_some(ReferenceParamCheck::Entry(declared))
}

/// Records the check of a `mixed` local passed to a typed by-reference parameter in the
/// current call's frame, so it runs in parameter order with the deferred value checks.
///
/// The check re-reads the local when it runs: a later argument may assign it, and PHP checks
/// the value the reference holds at the boundary. Returns false when nothing was recorded.
fn defer_reference_object_param_check(
    ctx: &mut LoweringContext<'_, '_>, sig: &FunctionSig, index: usize, arg: &Expr,
) -> bool {
    let ExprKind::Variable(name) = &arg.kind else { return false; };
    // Lowering temporaries (property and receiver aliases) keep their own boundary checks.
    if name == "this" || crate::names::is_generated_local_name(name) || name.starts_with("__eir_") {
        return false;
    }
    let source = ctx.local_type(name);
    let recorded = match reference_param_check(ctx, sig, index) {
        Some(ReferenceParamCheck::Object(..)) =>
            crate::types::object_boundary::runtime_checked_object_source(&source),
        Some(ReferenceParamCheck::Entry(_)) => source.codegen_repr() == PhpType::Mixed,
        None => false,
    };
    recorded && defer_param_check(ctx, sig, DeferredObjectParamCheck {
        index,
        span: arg.span,
        reference_local: Some(name.clone()),
        callable: false,
    })
}

/// Checks a `mixed` variable bound to a plain scalar by-reference parameter that the caller
/// converts through a typed temporary: php's `TypeError` for a value the declaration refuses,
/// with the `, called in` suffix. The temporary's own cast performs the conversion.
pub(super) fn check_scalar_reference_local(
    ctx: &mut LoweringContext<'_, '_>, sig: &FunctionSig, index: usize, local: &str, span: Span,
) {
    if crate::names::is_generated_local_name(local) || local.starts_with("__eir_") || local == "this" {
        return;
    }
    if ctx.local_type(local).codegen_repr() != PhpType::Mixed {
        return;
    }
    let Some(ReferenceParamCheck::Entry(declared)) = reference_param_check(ctx, sig, index) else {
        return;
    };
    if !crate::ir_lower::expr::enum_argument_guards::reference_scalar_needs_entry_guard(&declared) {
        return;
    }
    super::scalar_param_guards::guard_reference_scalar_local(ctx, sig, index, &declared, local, span);
}

/// Checks the current value of `local`, bound to by-reference parameter `index`, against the
/// parameter's declaration. The callee entry keeps its own check for other callers.
fn emit_reference_object_param_guard(
    ctx: &mut LoweringContext<'_, '_>, sig: &FunctionSig, index: usize, local: &str, span: Span,
) {
    let (declared, boundary) = match reference_param_check(ctx, sig, index) {
        Some(ReferenceParamCheck::Object(declared, boundary)) => (declared, boundary),
        Some(ReferenceParamCheck::Entry(declared)) => {
            if crate::ir_lower::expr::enum_argument_guards::reference_scalar_needs_entry_guard(&declared) {
                super::scalar_param_guards::guard_reference_scalar_local(
                    ctx, sig, index, &declared, local, span,
                );
                crate::ir_lower::expr::enum_argument_guards::coerce_reference_scalar_in_place(
                    ctx, &declared, local, Span::synthetic(),
                );
            } else {
                let callable = ctx.call_description.as_deref().unwrap_or("call").to_string();
                let source = ctx.source_path().unwrap_or("unknown").to_string();
                crate::ir_lower::expr::guard_reference_argument_value(
                    ctx, &callable, index + 1, &sig.params[index].0, local, &declared,
                    &format!(", called in {source} on line {}", span.line),
                );
            }
            return;
        }
        None => return,
    };
    let (prefix, suffix) = object_param_error_parts(ctx, sig, index, &declared, span);
    let value = ctx.load_local(local, Some(span));
    let release = ctx.value_needs_release_after_use(value);
    let value = crate::ir_lower::object_boundary_checks::guard_runtime_object_value(
        ctx, value, &boundary, prefix, &suffix, release, span,
    );
    if release {
        crate::ir_lower::ownership::release_if_owned(ctx, value, Some(span));
    }
}

/// Returns whether the call being lowered is the builtin `ReflectionObject`/`ReflectionClass`
/// constructor, which the backend lowers itself.
///
/// It reads a boxed operand through static metadata, as before this check existed, while an
/// unboxed bare `object` outside a method names no class to dispatch on.
fn callee_reflects_boxed_object(ctx: &LoweringContext<'_, '_>) -> bool {
    let Some(class) = ctx.call_description.as_deref()
        .and_then(|description| description.strip_suffix("::__construct"))
    else {
        return false;
    };
    let class = class.trim_start_matches('\\');
    (class.eq_ignore_ascii_case("ReflectionObject") || class.eq_ignore_ascii_case("ReflectionClass"))
        && ctx.classes.iter().any(|(name, info)| name.eq_ignore_ascii_case(class) && info.is_internal)
}

/// Opens a frame that defers the class-like parameter checks of the call being lowered at the
/// current expression depth. Nested calls lower their arguments deeper and keep their own frame.
pub(super) fn begin_deferred_object_param_checks(ctx: &mut LoweringContext<'_, '_>) {
    let expression_depth = ctx.expression_depth;
    ctx.deferred_object_param_checks.push(crate::ir_lower::context::DeferredObjectParamChecks {
        expression_depth,
        checks: Vec::new(),
        scalar_deferred: false,
    });
}

/// Closes the frame opened by `begin_deferred_object_param_checks` and returns its checks.
pub(super) fn finish_deferred_object_param_checks(
    ctx: &mut LoweringContext<'_, '_>,
) -> Vec<DeferredObjectParamCheck> {
    ctx.deferred_object_param_checks.pop().map(|frame| frame.checks).unwrap_or_default()
}

/// Records that regular parameter `index` needs its class check once the call's arguments
/// are complete. Returns false when no frame of the current call is open.
fn defer_object_param_check(
    ctx: &mut LoweringContext<'_, '_>, sig: &FunctionSig, index: usize, span: Span,
) -> bool {
    let check = DeferredObjectParamCheck { index, span, reference_local: None, callable: false };
    defer_param_check(ctx, sig, check)
}

/// Removes and returns the check the current call's frame deferred for regular parameter
/// `index`, for a caller that runs it at the parameter's turn itself.
pub(super) fn take_deferred_param_check(
    ctx: &mut LoweringContext<'_, '_>, index: usize,
) -> Option<DeferredObjectParamCheck> {
    let depth = ctx.expression_depth;
    let frame = ctx.deferred_object_param_checks.last_mut()
        .filter(|frame| frame.expression_depth == depth)?;
    let position = frame.checks.iter().position(|check| check.index == index)?;
    Some(frame.checks.remove(position))
}

/// Runs one deferred parameter check (by-reference, `callable` or class-like) on `value`, the
/// operand bound to its parameter, and returns the operand to bind: a raw object declaration
/// receives the checked, unboxed and rooted object.
pub(super) fn run_deferred_param_check(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    check: &DeferredObjectParamCheck,
    value: crate::ir::ValueId,
) -> crate::ir::ValueId {
    let index = check.index;
    emit_property_type_guards_before(ctx, index);
    if sig.ref_params.get(index).copied().unwrap_or(false) {
        if let Some(local) = &check.reference_local {
            emit_reference_object_param_guard(ctx, sig, index, local, check.span);
        }
        return value;
    }
    let param_ty = sig.params[index].1.clone();
    let lowered = lowered_value_from_id(ctx, value);
    if check.callable {
        let (prefix, suffix) = param_error_text(ctx, sig, index, &param_ty, check.span);
        super::guard_declared_callable_value(ctx, lowered, &param_ty, prefix, &suffix, check.span);
        return value;
    }
    let boundary = crate::types::object_boundary::declared_param_boundary(&param_ty)
        .expect("deferred object parameter check names a class-like or array parameter");
    let guarded = emit_object_param_guard(ctx, sig, index, lowered, &boundary, check.span);
    root_evaluated_call_argument(ctx, guarded, Span::dummy()).value
}

/// Returns whether the call being lowered at the current depth already deferred a parameter
/// check (a class check, or a scalar check `mark_scalar_param_check_deferred` noted).
///
/// A check its argument can run at once keeps PHP's parameter order only while no earlier
/// parameter's check waits for the end of the argument list.
fn earlier_object_param_check_deferred(ctx: &LoweringContext<'_, '_>) -> bool {
    ctx.deferred_object_param_checks.last().is_some_and(|frame| {
        frame.expression_depth == ctx.expression_depth
            && (!frame.checks.is_empty() || frame.scalar_deferred)
    })
}

/// Notes in the current call's frame that a parameter's scalar check waits for the ordered
/// parameter pass, so a later class check waits with it (`earlier_object_param_check_deferred`).
pub(super) fn mark_scalar_param_check_deferred(ctx: &mut LoweringContext<'_, '_>) {
    let depth = ctx.expression_depth;
    if let Some(frame) = ctx.deferred_object_param_checks.last_mut()
        .filter(|frame| frame.expression_depth == depth)
    {
        frame.scalar_deferred = true;
    }
}

/// Records `check` in the current call's frame. Returns false when no frame of the current
/// call is open.
fn defer_param_check(
    ctx: &mut LoweringContext<'_, '_>, sig: &FunctionSig, check: DeferredObjectParamCheck,
) -> bool {
    let index = check.index;
    let depth = ctx.expression_depth;
    if index >= crate::types::call_args::regular_param_count(sig) {
        return false;
    }
    let Some(frame) = ctx.deferred_object_param_checks.last_mut()
        .filter(|frame| frame.expression_depth == depth)
    else {
        return false;
    };
    if !frame.checks.iter().any(|recorded| recorded.index == index) {
        frame.checks.push(check);
    }
    true
}

/// Records the binding check of a `mixed` value passed to a non-reference declared `callable`
/// parameter in the current call's frame, and pins the value it will read.
///
/// The callee checks that parameter on entry, after the caller ran its own parameter checks,
/// so with `f(callable $c, ?T $b)` an invalid `$b` would be reported before an invalid `$c`.
/// Recording it lets `coerce_operands_to_params_with_checks` check it in parameter order
/// whenever another parameter of the call is checked at the call site. Returns `None` when
/// nothing was recorded and the value is unchanged.
fn defer_callable_param_check(
    ctx: &mut LoweringContext<'_, '_>, sig: &FunctionSig, index: usize, value: LoweredValue, span: Span,
) -> Option<LoweredValue> {
    if !matches!(sig.params.get(index), Some((_, PhpType::DeclaredCallable)))
        || !matches!(ctx.builder.value_php_type(value.value), PhpType::Mixed | PhpType::Union(_))
        || ctx.deferred_object_param_checks.last().is_some_and(|frame|
            frame.expression_depth == ctx.expression_depth
                && frame.checks.iter().any(|check| check.index == index))
    {
        return None;
    }
    let check = DeferredObjectParamCheck { index, span, reference_local: None, callable: true };
    defer_param_check(ctx, sig, check).then(|| pin_evaluated_call_argument(ctx, value, span))
}

/// Records the class check a named or unpacked source bound to parameter `index` needs.
///
/// Called right after the source was evaluated, so a later argument that writes the same local
/// cannot change the type the decision reads. Returns the operand to use: a deferred check pins
/// a borrowed local load, so that write cannot free the value the check reads either.
pub(super) fn record_object_param_source(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    value: crate::ir::ValueId,
    source: &Expr,
) -> crate::ir::ValueId {
    if sig.ref_params.get(index).copied().unwrap_or(false) {
        return value;
    }
    let Some((_, param_ty)) = sig.params.get(index) else {
        return value;
    };
    if runtime_object_param_boundary(ctx, param_ty, value, source).is_some()
        && defer_object_param_check(ctx, sig, index, source.span)
    {
        let lowered = lowered_value_from_id(ctx, value);
        return pin_evaluated_call_argument(ctx, lowered, source.span).value;
    }
    let lowered = lowered_value_from_id(ctx, value);
    defer_callable_param_check(ctx, sig, index, lowered, source.span)
        .map_or(value, |deferred| deferred.value)
}

/// Returns the runtime class or array check a `mixed` or `object|null` argument needs at
/// `param_ty`.
fn runtime_object_param_boundary(
    ctx: &LoweringContext<'_, '_>, param_ty: &PhpType, value: crate::ir::ValueId, arg: &Expr,
) -> Option<crate::types::object_boundary::ObjectBoundary> {
    let source_ty = argument_static_type(ctx, arg)
        .unwrap_or_else(|| ctx.builder.value_php_type(value));
    crate::types::object_boundary::runtime_param_boundary(param_ty, &source_ty)
}

/// Returns the checker-facing type of one argument expression when lowering still knows it.
///
/// Locals retain their flow-sensitive PHP type even when their storage widened to a boxed
/// Mixed cell; property and element places retain the declared property/element type.
fn argument_static_type(
    ctx: &LoweringContext<'_, '_>,
    arg: &Expr,
) -> Option<PhpType> {
    match &arg.kind {
        ExprKind::Variable(name) => {
            let ty = ctx.local_type(name);
            (!matches!(ty.codegen_repr(), PhpType::Mixed)).then_some(ty)
        }
        _ => super::ref_place_args::static_place_type(ctx, arg),
    }
}

/// Applies a declared-parameter scalar cast and restores the storage shape the callee expects.
///
/// A union parameter lowers to a boxed `Mixed` slot, so the casted scalar must be boxed again
/// before it crosses the ABI boundary.
fn apply_declared_scalar_cast(
    ctx: &mut LoweringContext<'_, '_>,
    declared: &PhpType,
    value: LoweredValue,
    span: Option<crate::span::Span>,
) -> Option<LoweredValue> {
    // Preserve the logical type: `False` and `Bool` share `codegen_repr`, but a `false`
    // literal is already an exact member of a `string|false` union and must not be cast.
    let source = ctx.builder.value_php_type(value.value);
    let cast = crate::types::param_binding::scalar_param_cast(declared, &source)?;
    // `apply_scalar_param_cast` boxes the converted scalar back into a `Mixed` union slot.
    Some(apply_scalar_param_cast(ctx, cast, value, declared, span))
}

/// Checks a boxed argument that is not proven to be an array before it is unboxed into a raw
/// array parameter, throwing PHP's `TypeError` for anything else.
///
/// A declared `array` operand (a union of array layouts only) passes through: that is the
/// storage disagreement `unbox_array_param_storage` exists for. A `mixed` operand reaches this
/// boundary when the checker accepted it at the generic `array` parameter of a
/// compiler-injected class (`new ArrayIterator($mixed)`), and its box can hold a scalar, an
/// object or `null`, whose payload must never be read as an array header.
fn guard_unproven_array_argument(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    value: LoweredValue,
    operand_ty: &PhpType,
    span: Span,
) -> LoweredValue {
    let proven_array = matches!(operand_ty, PhpType::Union(members)
        if members.iter().all(|member| matches!(member, PhpType::Array(_) | PhpType::AssocArray { .. })));
    // An undeclared parameter has no `array` contract to report: its type was inferred from
    // other call sites, and PHP accepts any value there.
    let declared = sig.declared_params.get(index).copied().unwrap_or(false);
    if proven_array || !declared || ctx.call_description.is_none() {
        return value;
    }
    let Some((_, param_ty)) = sig.params.get(index) else {
        return value;
    };
    let boundary = crate::types::object_boundary::ObjectBoundary {
        classes: Vec::new(),
        nullable: false,
        array: true,
    };
    let (prefix, suffix) = object_param_error_parts(ctx, sig, index, param_ty, span);
    crate::ir_lower::object_boundary_checks::guard_runtime_object_value(
        ctx, value, &boundary, prefix, &suffix, false, span,
    )
}

/// Extracts a statically checked array whose source storage is a boxed Mixed cell.
///
/// A parameter compiled for RAW array storage — `array: Heap(Array)`, which is what the SPL and
/// prelude classes declare — receives a cell POINTER when the argument came out of a property,
/// because `prop_get` on a declared `array` yields `Heap(Mixed)`. Nothing converted between the
/// two, so the callee read the cell's header words as the array's:
///
/// ```text
/// class Holder { public array $items = [3, 4]; }
/// $ai = new ArrayIterator((new Holder())->items);
/// echo $ai->count();                        // php: 2, elephc: 4 — and foreach yielded nothing
/// ```
///
/// The checker admits the call because a declared `array` is
/// `array<mixed>|array<mixed, mixed>` and every member is assignable to `array<mixed>`; the
/// disagreement is purely one of STORAGE, which is why only the lowering can answer it. A user
/// function is unaffected and always was: its parameter slot is `Heap(Mixed)` too, so both sides
/// already agreed.
///
/// The unbox is a plain `Op::MixedUnbox`, the instruction the `Callable` case below uses, and it
/// has to stay one: it is the only conversion here that does not care which LAYOUT the payload
/// has. A declared `array` property holds a packed array or a hash depending on what was stored,
/// while the SPL parameter says `array<mixed>` either way. The shared container conversion
/// merge temps and `??` use (`coerce_container_to_mixed_payload`) looks tempting — it also
/// canonicalizes slots and carries the boxed-element-slot guard — but it trusts the STATIC layout:
/// routed through it, `new ArrayObject($h->pairs)` ran the indexed-array conversion over a hash
/// and died with SIGBUS, where this unbox prints `a1b2`. That conversion is right where the static
/// type came from a real array; at this boundary it came from a declaration.
///
/// Whether the box holds an array at all is `guard_unproven_array_argument`'s question, asked
/// first. No LAYOUT guard is needed, because only a `mixed`-element contract can reach this arm.
/// The checker
/// admits a declared `array` at `array<mixed>` (each member of `array<mixed>|array<mixed, mixed>`
/// is assignable to it) but refuses it at `array<int>`: the `array<mixed, mixed>` member is not an
/// `array<int>`. Under a `mixed`-element contract the callee reads the payload through its own
/// value_type tag, so raw and boxed slots are both read correctly. If a typed contract ever becomes
/// reachable here, the guard has to come with it — and so does a layout check.
pub(super) fn unbox_array_param_storage(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    param_ty: PhpType,
    span: Option<crate::span::Span>,
) -> LoweredValue {
    let effects = Op::mixed_unbox_effects(&param_ty);
    let result = ctx.emit_owned_value(Op::MixedUnbox, vec![value.value], None, param_ty, effects, span);
    release_coerced_source_if_owned(ctx, value, span);
    result
}

/// Extracts a boxed array for a declared `array<K, V>` parameter, as the hash it is compiled for.
///
/// This is the typed contract `unbox_array_param_storage` says needs a layout check: a declared
/// PHP `array` (or any boxed array value) holds a packed list or a hash depending on what was
/// stored, and a list is a valid keyed array, but the callee reads hash storage. The payload is
/// unboxed as a list VIEW and handed to `Op::ArrayToHash`, which reads the runtime heap kind:
/// a hash is passed through as it is, a list is rebuilt. Either way the result owns one
/// reference, taken over from the unbox.
fn unbox_hash_param_storage(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    param_ty: PhpType,
    span: Option<crate::span::Span>,
) -> LoweredValue {
    let PhpType::AssocArray { value: entry_ty, .. } = param_ty.codegen_repr() else {
        return unbox_array_param_storage(ctx, value, param_ty, span);
    };
    let list_view_ty = PhpType::Array(entry_ty);
    let effects = Op::mixed_unbox_effects(&list_view_ty);
    let list_view =
        ctx.emit_owned_value(Op::MixedUnbox, vec![value.value], None, list_view_ty, effects, span);
    release_coerced_source_if_owned(ctx, value, span);
    ctx.emit_value(
        Op::ArrayToHash,
        vec![list_view.value],
        None,
        param_ty,
        Op::ArrayToHash.default_effects(),
        span,
    )
}

/// Extracts a statically checked callable whose merge storage became a Mixed cell.
/// The backend retains the descriptor, so the extracted EIR value must own that lease.
pub(super) fn unbox_callable_param_storage(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    span: Option<crate::span::Span>,
) -> LoweredValue {
    unbox_callable_param_storage_with(ctx, value, span, None)
}

/// [`unbox_callable_param_storage`] for a parameter DECLARED `callable`: `diagnostic` is php's
/// whole `TypeError` text around the runtime type word (`prefix\0suffix`), so null, a scalar or
/// an unresolvable name or pair throws it instead of passing through or faulting.
pub(super) fn unbox_callable_param_storage_with(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    span: Option<crate::span::Span>,
    diagnostic: Option<String>,
) -> LoweredValue {
    // NORMALIZED, not merely unboxed: a boxed value may hold any callable spelling (`"strlen"`,
    // `[$o, 'm']`, a closure) or no callable at all. A bare unbox read `null` or `42` as a
    // descriptor pointer and the callee's first call through it segfaulted;
    // `NormalizeCallable` resolves the spellings and refuses the rest.
    let immediate = diagnostic.map(|text| Immediate::Data(ctx.intern_string(&text)));
    let result = ctx.emit_owned_value(
        Op::NormalizeCallable,
        vec![value.value],
        immediate,
        PhpType::Callable,
        Op::NormalizeCallable.default_effects(),
        span,
    );
    release_coerced_source_if_owned(ctx, value, span);
    result
}

/// [`unbox_iterable_param_storage`] carrying php's `TypeError` text for a wrong runtime type.
///
/// `diagnostic` is the `prefix\0suffix` the codegen guard wraps around the runtime type word;
/// without it the guard raises its generic `Value must be of type iterable` text.
fn unbox_iterable_param_storage_with(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    span: Option<crate::span::Span>,
    diagnostic: Option<String>,
) -> LoweredValue {
    let immediate = diagnostic.map(|text| Immediate::Data(ctx.intern_string(&text)));
    let result = ctx.emit_owned_value(
        Op::MixedUnbox, vec![value.value], immediate, PhpType::Iterable,
        Op::mixed_unbox_effects(&PhpType::Iterable), span,
    );
    release_coerced_source_if_owned(ctx, value, span);
    result
}

/// Builds php's `TypeError` text for a non-iterable value reaching a declared `iterable`
/// parameter, as `prefix\0suffix` around the runtime type word: php 8.2+ spells the type
/// `Traversable|array` and names the function, the parameter and the call site
/// (`total(): Argument #1 ($values) must be of type Traversable|array, int given, called in
/// /app.php on line 9`).
fn iterable_param_type_error(
    ctx: &LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    arg: &Expr,
) -> String {
    let param_name = sig
        .params
        .get(index)
        .map(|(name, _)| name.as_str())
        .unwrap_or("arg");
    let callable = ctx.call_description.as_deref().unwrap_or("call");
    let source = ctx.source_path().unwrap_or("unknown");
    format!(
        "{}(): Argument #{} (${}) must be of type Traversable|array, \0 given, called in {} on line {}",
        callable,
        index + 1,
        param_name,
        source,
        arg.span.line
    )
}

/// Builds php's `TypeError` text for a non-iterable value reaching the `iterable` parameter of a
/// BUILTIN (`iterator_to_array(): Argument #1 ($iterator) must be of type Traversable|array, int
/// given`): an internal function names no call site. A user function keeps the generic guard.
fn builtin_iterable_param_type_error(
    ctx: &LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
) -> Option<String> {
    let callable = ctx.call_description.as_deref()?;
    let key = crate::names::php_symbol_key(callable.trim_start_matches('\\'));
    if ctx.functions.contains_key(callable) || crate::builtins::registry::lookup(&key).is_none() {
        return None;
    }
    let param_name = sig.params.get(index).map(|(name, _)| name.as_str())?;
    Some(format!(
        "{}(): Argument #{} (${}) must be of type Traversable|array, \0 given",
        key,
        index + 1,
        param_name
    ))
}

/// Returns whether a class named by a value's static type declares (or inherits) `__invoke`.
///
/// Only then does the receiver have ONE invoke target the backend can bind at compile time. An
/// interface has no class record at all, and an abstract base or `object` may hold any subclass.
fn object_class_declares_invoke(ctx: &LoweringContext<'_, '_>, class_name: &str) -> bool {
    ctx.classes
        .get(class_name.trim_start_matches('\\'))
        .is_some_and(|info| info.methods.contains_key("__invoke"))
}

/// Builds php's `TypeError` text for a value no `callable` parameter accepts, as
/// `prefix\0suffix` around the runtime type word (`apply(): Argument #1 ($f) must be of type
/// callable, null given, called in /app.php on line 9`).
fn callable_param_type_error(
    ctx: &LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    arg: &Expr,
) -> String {
    let param_name = sig
        .params
        .get(index)
        .map(|(name, _)| name.as_str())
        .unwrap_or("arg");
    let callable = ctx.call_description.as_deref().unwrap_or("call");
    let source = ctx.source_path().unwrap_or("unknown");
    format!(
        "{}(): Argument #{} (${}) must be of type callable, \0 given, called in {} on line {}",
        callable,
        index + 1,
        param_name,
        source,
        arg.span.line
    )
}

/// Returns the rejected alternative's PHP spelling when a union is exactly
/// `Object(class)|false` or `Object(class)|null`, or `None` for every other shape.
fn union_object_guard_word(actual: &PhpType, class_name: &str) -> Option<&'static str> {
    let PhpType::Union(members) = actual else {
        return None;
    };
    let expected = PhpType::Object(class_name.to_string());
    if members.len() != 2 || members.iter().filter(|member| **member == expected).count() != 1 {
        return None;
    }
    if members.iter().any(|member| matches!(member, PhpType::False)) {
        Some("false")
    } else if members.iter().any(|member| matches!(member, PhpType::Void)) {
        Some("null")
    } else {
        None
    }
}

/// Guards a `Object(class)|false` / `Object(class)|null` argument and unboxes the object.
///
/// The rejected branch throws a catchable `TypeError` naming the supplied alternative; the
/// accepted branch extracts the raw object payload the declared parameter ABI expects.
fn guard_union_object_param(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    value: LoweredValue,
    class_name: &str,
    given: Option<&str>,
    arg: &Expr,
) -> LoweredValue {
    let span = Some(arg.span);
    let value = emit_object_param_check(ctx, sig, index, value, class_name, given, arg, true);
    let object_ty = PhpType::Object(class_name.to_string());
    let result = ctx.emit_owned_value(
        Op::MixedUnbox,
        vec![value.value],
        None,
        object_ty.clone(),
        Op::mixed_unbox_effects(&object_ty),
        span,
    );
    release_coerced_source_if_owned(ctx, value, span);
    result
}

/// Checks the boxed unpack slot bound to class-like parameter `index` without unboxing it, so
/// a runtime spread checks it at its turn among the in-order scalar checks
/// (`dynamic_spreads::lower_boxed_spread_args`); [`coerce_boxed_operands_to_params`] then only
/// unboxes it. The slot keeps owning the value, also when the check throws.
pub(super) fn check_boxed_slot_object_param(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    value: LoweredValue,
    span: Span,
) {
    if !boxed_slot_object_param(sig, index) {
        return;
    }
    let param_ty = &sig.params[index].1;
    let Some(boundary) = crate::types::object_boundary::declared_param_boundary(param_ty) else {
        return;
    };
    let (prefix, suffix) = object_param_error_parts(ctx, sig, index, param_ty, span);
    crate::ir_lower::object_boundary_checks::guard_runtime_object_value(
        ctx, value, &boundary, prefix, &suffix, false, span,
    );
}

/// Emits the `instanceof` test of [`guard_union_object_param`] and its refusal, leaving the
/// builder in the accepting block; returns the (boxed) value tested. With `release`, an owned
/// value is released before the refusal throws.
#[allow(clippy::too_many_arguments)]
fn emit_object_param_check(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    value: LoweredValue,
    class_name: &str,
    given: Option<&str>,
    arg: &Expr,
    release: bool,
) -> LoweredValue {
    let span = Some(arg.span);
    // `InstanceOf` and the accepted branch's unbox both expect boxed storage. A
    // statically-known object (a subclass or a literal optimized from a union) keeps its
    // raw representation, so box it first instead of feeding Object where Mixed is required.
    let value = if matches!(
        value.ir_type,
        IrType::Heap(IrHeapKind::Mixed | IrHeapKind::Union)
    ) {
        value
    } else {
        ctx.emit_owned_value(
            Op::MixedBox,
            vec![value.value],
            None,
            PhpType::Mixed,
            Op::MixedBox.default_effects(),
            span,
        )
    };
    let bare_object = class_name.is_empty() || class_name.eq_ignore_ascii_case("object");
    let condition = if bare_object {
        ctx.emit_value(Op::TypePredicate, vec![value.value],
            Some(Immediate::TypePredicate(crate::ir::PhpTypePredicate::Object)),
            PhpType::Bool, Op::TypePredicate.default_effects(), span)
    } else {
        let class_data = ctx.intern_class_name(class_name);
        ctx.emit_value(Op::InstanceOf, vec![value.value], Some(Immediate::Data(class_data)),
            PhpType::Bool, Op::InstanceOf.default_effects(), span)
    };
    let accepted = ctx.builder.create_named_block("object.arg.accepted", Vec::new());
    let rejected = ctx.builder.create_named_block("object.arg.rejected", Vec::new());
    ctx.builder.terminate(Terminator::CondBr {
        cond: condition.value,
        then_target: accepted,
        then_args: Vec::new(),
        else_target: rejected,
        else_args: Vec::new(),
    });
    ctx.builder.position_at_end(rejected);
    if release && ctx.value_needs_release_after_use(value) {
        crate::ir_lower::ownership::release_if_owned(ctx, value, span);
    }
    let param_name = sig
        .params
        .get(index)
        .map(|(name, _)| name.as_str())
        .unwrap_or("arg");
    let callable = ctx
        .call_description
        .as_deref()
        .unwrap_or("call");
    let source = ctx.source_path().unwrap_or("unknown");
    let prefix = format!(
        "{}(): Argument #{} (${}) must be of type {}, ",
        callable,
        index + 1,
        param_name,
        if bare_object { "object" } else { class_name }
    );
    // php names no call site for a method it implements internally
    // (`ReflectionClass::isInstance(5)`).
    let internal_callee = call_description_is_internal_method(ctx);
    let suffix = if internal_callee {
        " given".to_string()
    } else {
        format!(" given, called in {} on line {}", source, arg.span.line)
    };
    // php binds inside the callee: a user function's refusal is raised from its own frame, over
    // the rejected value (rooted so the unwinder releases it).
    if let (false, Some(decl), Some((callee_label, _))) = (
        internal_callee,
        argument_declaration_span(ctx, arg),
        prefix.split_once("(): "),
    ) {
        let callee_label = callee_label.to_string();
        let operand = definite_argument_errors::root_thunk_operand(ctx, value, arg.span);
        match given {
            Some(word) => {
                let message = format!("{prefix}{word}{suffix}");
                definite_argument_errors::call_binding_error_thunk(
                    ctx, arg.span, &callee_label, &message, decl, &[operand],
                );
            }
            None => {
                let thunk = definite_argument_errors::register_runtime_type_binding_thunk(
                    ctx, &callee_label, &prefix, suffix.strip_prefix(" given").unwrap_or(&suffix), decl,
                );
                definite_argument_errors::call_registered_binding_error_thunk(
                    ctx, arg.span, &thunk, &[operand],
                );
            }
        }
        ctx.builder.terminate(Terminator::Unreachable);
    } else {
    if ctx.value_needs_release_after_use(value) {
        crate::ir_lower::ownership::release_if_owned(ctx, value, span);
    }
    let given = match given {
        Some(text) => Expr::new(ExprKind::StringLiteral(text.to_string()), arg.span),
        None => super::enum_argument_guards::runtime_debug_type(arg, arg.span),
    };
    let message = [
        Expr::new(ExprKind::StringLiteral(prefix), arg.span),
        given,
        Expr::new(ExprKind::StringLiteral(suffix), arg.span),
    ]
    .into_iter()
    .reduce(|left, right| {
        Expr::new(
            ExprKind::BinaryOp {
                left: Box::new(left),
                op: crate::parser::ast::BinOp::Concat,
                right: Box::new(right),
            },
            arg.span,
        )
    })
    .expect("the diagnostic always has a prefix and a suffix");
    let exception = lower_expr(
        ctx,
        &Expr::new(
            ExprKind::NewObject {
                class_name: Name::unqualified("TypeError"),
                args: vec![message],
            },
            arg.span,
        ),
    );
    ctx.builder.terminate(Terminator::Throw {
        value: exception.value,
    });
    }
    ctx.builder.position_at_end(accepted);
    value
}

/// Reports whether the callee owns PHP's internal argument coercion, including the weak-mode
/// `null` deprecation, so the caller-side union guard must not preempt it.
///
/// Compiler-injected classes implement that coercion in their bodies; an `extern` function has
/// its own nullable-string rejection path in the FFI lowering.
fn internal_callee_handles_coercion(ctx: &LoweringContext<'_, '_>) -> bool {
    let Some(description) = ctx.call_description.as_deref() else {
        return false;
    };
    if crate::ir_lower::module_index::is_extern_function(ctx, description.trim_start_matches('\\')) {
        return true;
    }
    description
        .rsplit_once("::")
        .is_some_and(|(class, _)| {
            ctx.classes
                .get(class.trim_start_matches('\\'))
                .is_some_and(|info| info.is_internal)
        })
}

/// Guards a union-typed argument bound to a scalar parameter.
///
/// PHP accepts the call when a union member can satisfy the declaration and raises `TypeError`
/// only if the runtime value is one of the rejected members. The checker therefore accepts a
/// partially-compatible union; this guard is the runtime half, throwing before the weak-mode
/// cast below would silently turn the rejected member into a scalar.
///
/// Under `strict_types` only an exact member passes. In coercive mode every scalar is accepted
/// (its conversion remains a documented divergence), while a container or a `null` no member
/// accepts is still rejected, as PHP does.
fn guard_union_argument(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    value: LoweredValue,
    arg: &Expr,
) -> LoweredValue {
    let strict = crate::source::current_strict_types();
    if !sig.declared_params.get(index).copied().unwrap_or(false)
        || sig.ref_params.get(index).copied().unwrap_or(false)
    {
        return value;
    }
    // Compiler-injected classes implement PHP's internal argument coercion (including the
    // weak-mode `null` deprecation) in their own bodies; the caller-side union guard would
    // otherwise reject a value PHP accepts. Strict mode still checks them exactly.
    if !strict && internal_callee_handles_coercion(ctx) {
        return value;
    }
    let Some((param_name, runtime_declared)) = sig.params.get(index) else {
        return value;
    };
    // A prelude function widens a declared scalar to `Mixed` so its body can raise PHP's own
    // TypeError. The declaration is still authoritative for the caller-side strict guard, and
    // it survives in `param_type_exprs`.
    let widened = *runtime_declared == PhpType::Mixed;
    let declared = if widened {
        let Some(annotation) = sig.param_type_exprs.get(index).and_then(|expr| expr.as_ref()) else {
            return value;
        };
        let Some(declared) = declared_scalar_from_type_expr(annotation) else {
            return value;
        };
        declared
    } else {
        runtime_declared.clone()
    };
    // An ordinary single scalar declaration keeps the scalar guard (which also implements
    // strict mode's int-to-float widening). A widened prelude slot and a declared union use
    // this multi-member guard instead.
    if (!widened && !matches!(declared, PhpType::Union(_)))
        || !crate::types::param_binding::strict_scalar_declaration(&declared)
    {
        return value;
    }
    // Coercive mode delegates a plain scalar to the single-scalar guard above, which converts;
    // only a union reaches this multi-member path.
    if !strict && !matches!(declared, PhpType::Union(_)) {
        return value;
    }
    let source = ctx.builder.value_php_type(value.value);
    let accepted = match source {
        PhpType::Union(members) => {
            let accepted: Vec<PhpType> = members
                .iter()
                .filter(|member| {
                    if strict {
                        crate::types::param_binding::strict_member_accepts(&declared, member)
                    } else {
                        weak_source_member_accepts(&declared, member)
                    }
                })
                .cloned()
                .collect();
            // A fully accepted union needs no guard, and one with no accepted member is a
            // definite compile-time error the checker already reported before lowering.
            if accepted.is_empty() || accepted.len() == members.len() {
                return value;
            }
            accepted
        }
        // A `mixed` source fixes no runtime shape: the declaration still decides which
        // values the call accepts, so the guard must run for every scalar union, not only a
        // widened prelude slot.
        PhpType::Mixed => {
            let mut accepted = strict_accepted_scalar_members(&declared);
            if !strict {
                // Coercive mode accepts every scalar; only a container or a disallowed `null`
                // reaches the rejected block.
                for scalar in [PhpType::Int, PhpType::Float, PhpType::Str, PhpType::Bool] {
                    if !accepted.contains(&scalar) {
                        accepted.push(scalar);
                    }
                }
            }
            if accepted.is_empty() {
                return value;
            }
            accepted
        }
        _ => return value,
    };
    let accepted_block = ctx.builder.create_named_block("union.arg.accepted", Vec::new());
    let rejected_block = ctx.builder.create_named_block("union.arg.rejected", Vec::new());
    let mut predicates: Vec<crate::ir::ValueId> = accepted
        .iter()
        .map(|member| strict_member_predicate(ctx, value.value, member, arg.span))
        .collect();
    // PHP's coercive `string` members also accept a `Stringable` object through
    // `__toString()`. The object itself stays boxed (the documented conversion gap), but a
    // string context such as concatenation consumes it exactly as PHP does.
    if !strict && declared_has_string_member(&declared) {
        predicates.push(stringable_object_predicate(ctx, value.value, arg.span));
    }
    let predicate_count = predicates.len();
    for (position, test) in predicates.into_iter().enumerate() {
        let next = if position + 1 == predicate_count {
            rejected_block
        } else {
            ctx.builder.create_named_block("union.arg.next", Vec::new())
        };
        ctx.builder.terminate(Terminator::CondBr {
            cond: test,
            then_target: accepted_block,
            then_args: Vec::new(),
            else_target: next,
            else_args: Vec::new(),
        });
        if position + 1 < predicate_count {
            ctx.builder.position_at_end(next);
        }
    }
    ctx.builder.position_at_end(rejected_block);
    let callable = ctx.call_description.as_deref().unwrap_or("call");
    let expected_name = crate::types::diagnostic_names::php_type_name(&declared);
    let prefix = Expr::new(
        ExprKind::StringLiteral(format!(
            "{}(): Argument #{} (${}) must be of type {}, ",
            callable,
            index + 1,
            param_name,
            expected_name,
        )),
        arg.span,
    );
    let suffix = format!(
        " given, called in {} on line {}",
        ctx.source_path().unwrap_or("unknown"),
        arg.span.line
    );
    // php binds the argument inside the callee: a user function's refusal is raised from a
    // callee-framed thunk whose frame lists the call's arguments; an internal callee has no
    // such frame, so the caller throws.
    let callee_decl = (!call_description_is_internal_method(ctx))
        .then(|| argument_declaration_span_at(ctx, arg.span))
        .flatten();
    if let Some(decl) = callee_decl {
        let callable = callable.to_string();
        throw_runtime_class_binding_error(ctx, value, &declared, &callable, sig, index, arg, decl);
    } else {
        // The message names the value's runtime type, not a statically guessed union member.
        crate::ir_lower::object_boundary_checks::throw_object_boundary_error(
            ctx,
            value,
            prefix,
            &suffix,
            true,
            arg.span,
        );
    }
    // The boundary helper emits the catchable `ThrowException` op; the rejected path still
    // needs a block terminator after it so the EIR verifier accepts the unreachable tail.
    if !ctx.builder.insertion_block_is_terminated() {
        ctx.builder.terminate(Terminator::Unreachable);
    }
    ctx.builder.position_at_end(accepted_block);
    value
}

/// Reports whether one member of a coercive-mode source union can bind to `declared`.
///
/// Every scalar is accepted because PHP's coercive mode can convert it to some scalar member;
/// the conversion itself stays the documented divergence. A container or `null` binds only when
/// the declaration names the same type.
fn weak_source_member_accepts(declared: &PhpType, member: &PhpType) -> bool {
    match member {
        PhpType::Int | PhpType::Float | PhpType::Str | PhpType::Bool | PhpType::False => true,
        _ => crate::types::param_binding::strict_member_accepts(declared, member),
    }
}

/// Flattens a scalar declaration into the runtime members its guard accepts.
fn strict_accepted_scalar_members(declared: &PhpType) -> Vec<PhpType> {
    match declared {
        PhpType::Union(members) => members
            .iter()
            .flat_map(strict_accepted_scalar_members)
            .fold(Vec::new(), |mut unique, member| {
                if !unique.contains(&member) {
                    unique.push(member);
                }
                unique
            }),
        other => vec![other.clone()],
    }
}

/// Recovers a scalar declaration from a prelude parameter's preserved type annotation.
///
/// Only the shapes PHP uses for scalar parameters are accepted; `mixed`, classes, arrays, and
/// callables answer `None` so their ordinary runtime guards stay in charge.
fn declared_scalar_from_type_expr(annotation: &crate::parser::ast::TypeExpr) -> Option<PhpType> {
    use crate::parser::ast::TypeExpr;
    Some(match annotation {
        TypeExpr::Int => PhpType::Int,
        TypeExpr::Float => PhpType::Float,
        TypeExpr::Str => PhpType::Str,
        TypeExpr::Bool => PhpType::Bool,
        TypeExpr::False => PhpType::False,
        TypeExpr::Void => PhpType::Void,
        TypeExpr::Nullable(inner) => {
            PhpType::Union(vec![declared_scalar_from_type_expr(inner)?, PhpType::Void])
        }
        TypeExpr::Union(members) => PhpType::Union(
            members
                .iter()
                .map(declared_scalar_from_type_expr)
                .collect::<Option<Vec<_>>>()?,
        ),
        TypeExpr::Named(name)
            if matches!(
                name.as_str().trim_start_matches('\\').to_ascii_lowercase().as_str(),
                "int" | "float" | "string" | "bool" | "false" | "null"
            ) =>
        {
            match name.as_str().trim_start_matches('\\').to_ascii_lowercase().as_str() {
                "int" => PhpType::Int,
                "float" => PhpType::Float,
                "string" => PhpType::Str,
                "bool" => PhpType::Bool,
                "false" => PhpType::False,
                _ => PhpType::Void,
            }
        }
        _ => return None,
    })
}

/// Reports whether a scalar declaration contains a `string` member.
fn declared_has_string_member(declared: &PhpType) -> bool {
    match declared {
        PhpType::Str => true,
        PhpType::Union(members) => members.iter().any(declared_has_string_member),
        _ => false,
    }
}

/// Builds the coercive-mode `instanceof Stringable` predicate for a `string` member.
fn stringable_object_predicate(
    ctx: &mut LoweringContext<'_, '_>,
    value: crate::ir::ValueId,
    span: Span,
) -> crate::ir::ValueId {
    let class = ctx.intern_class_name("Stringable");
    ctx.emit_value(
        Op::InstanceOf,
        vec![value],
        Some(Immediate::Data(class)),
        PhpType::Bool,
        Op::InstanceOf.default_effects(),
        Some(span),
    )
    .value
}

/// Builds the runtime predicate for one accepted scalar union member.
///
/// `false` needs an identity test because `TypePredicate::Bool` would also accept `true`.
fn strict_member_predicate(
    ctx: &mut LoweringContext<'_, '_>,
    value: crate::ir::ValueId,
    member: &PhpType,
    span: Span,
) -> crate::ir::ValueId {
    let predicate = match member {
        PhpType::Int => Some(crate::ir::PhpTypePredicate::Int),
        PhpType::Float => Some(crate::ir::PhpTypePredicate::Float),
        PhpType::Str => Some(crate::ir::PhpTypePredicate::String),
        PhpType::Bool => Some(crate::ir::PhpTypePredicate::Bool),
        _ => None,
    };
    if let Some(predicate) = predicate {
        return ctx
            .emit_value(
                Op::TypePredicate,
                vec![value],
                Some(Immediate::TypePredicate(predicate)),
                PhpType::Bool,
                Op::TypePredicate.default_effects(),
                Some(span),
            )
            .value;
    }
    if matches!(member, PhpType::Void | PhpType::Never) {
        return ctx
            .emit_value(
                Op::IsNull,
                vec![value],
                None,
                PhpType::Bool,
                Op::IsNull.default_effects(),
                Some(span),
            )
            .value;
    }
    // The remaining scalar identity is the literal `false`; strict equality distinguishes it
    // from `true` without a dedicated predicate.
    let false_value = ctx.emit_value(
        Op::ConstBool,
        Vec::new(),
        Some(Immediate::Bool(false)),
        PhpType::Bool,
        Op::ConstBool.default_effects(),
        Some(span),
    );
    ctx.emit_value(
        Op::StrictEq,
        vec![value, false_value.value],
        None,
        PhpType::Bool,
        Op::StrictEq.default_effects(),
        Some(span),
    )
    .value
}

/// Applies a declared-parameter scalar binding to an already-lowered argument value.
///
/// The conversion is the one elephc emits for the equivalent explicit cast, which is why the
/// binding is expressed as a `CastType`: scalar inputs use the same total `(string)` / `(bool)`
/// conversions, while objects reach `(string)` only after checker proof of `Stringable`.
/// When PHP selects a scalar member of a union, the converted value is boxed back into the
/// union's `Mixed` ABI storage before the callee receives it.
pub(crate) fn apply_scalar_param_cast(
    ctx: &mut LoweringContext<'_, '_>,
    cast: CastType,
    value: LoweredValue,
    declared_param_ty: &PhpType,
    span: Option<crate::span::Span>,
) -> LoweredValue {
    if cast == CastType::String
        && value_is_nullable(ctx, value.value)
        && php_type_accepts_null(declared_param_ty)
    {
        return apply_nullable_string_param_cast(ctx, value, declared_param_ty, span);
    }
    let converted = match cast {
        CastType::String => coerce_to_string_at_span(ctx, value, span),
        CastType::Bool => lower_truthy_bool(ctx, value, span),
        CastType::Int => coerce_to_int_at_span(ctx, value, span),
        CastType::Float => coerce_to_float_at_span(ctx, value, span),
        // Array/object casts are never reported by the parameter-binding classifier.
        CastType::Array | CastType::Object => value,
    };
    if declared_param_ty.codegen_repr() == PhpType::Mixed
        && ctx
            .builder
            .value_php_type(converted.value)
            .codegen_repr()
            != PhpType::Mixed
    {
        ctx.box_value_as_mixed(converted, declared_param_ty.clone(), span)
    } else {
        converted
    }
}

/// Preserves PHP null while coercing every non-null scalar member to a string union arm.
///
/// The source has already been evaluated once. Each control-flow edge consumes that same value:
/// the null edge stores a boxed null and releases an owning source cell, while the non-null edge
/// uses the ordinary string coercer and its existing ownership cleanup.
fn apply_nullable_string_param_cast(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    declared_param_ty: &PhpType,
    span: Option<crate::span::Span>,
) -> LoweredValue {
    let source_span = span.unwrap_or_else(crate::span::Span::dummy);
    let is_null = ctx.emit_value(
        Op::IsNull,
        vec![value.value],
        None,
        PhpType::Bool,
        Op::IsNull.default_effects(),
        span,
    );
    let temp_name = ctx.declare_owned_hidden_temp(declared_param_ty.clone());
    let split_initialized = ctx.initialized_slots_snapshot();
    let null_block = ctx
        .builder
        .create_named_block("param_cast.null", Vec::new());
    let scalar_block = ctx
        .builder
        .create_named_block("param_cast.scalar", Vec::new());
    let merge_block = ctx
        .builder
        .create_named_block("param_cast.merge", Vec::new());
    ctx.builder.terminate(Terminator::CondBr {
        cond: is_null.value,
        then_target: null_block,
        then_args: Vec::new(),
        else_target: scalar_block,
        else_args: Vec::new(),
    });

    ctx.builder.position_at_end(null_block);
    ctx.restore_initialized_slots(split_initialized.clone());
    let null_value = ctx.emit_value(
        Op::ConstNull,
        Vec::new(),
        None,
        PhpType::Void,
        Op::ConstNull.default_effects(),
        span,
    );
    store_value_into_temp(
        ctx,
        &temp_name,
        declared_param_ty.clone(),
        null_value,
        source_span,
    );
    if ctx.value_is_owning_temporary(value) {
        crate::ir_lower::ownership::release_if_owned(ctx, value, span);
    }
    let null_initialized = ctx.initialized_slots_snapshot();
    branch_to(ctx, merge_block);

    ctx.builder.position_at_end(scalar_block);
    ctx.restore_initialized_slots(split_initialized.clone());
    let converted = coerce_to_string_at_span(ctx, value, span);
    store_value_into_temp(
        ctx,
        &temp_name,
        declared_param_ty.clone(),
        converted,
        source_span,
    );
    let scalar_initialized = ctx.initialized_slots_snapshot();
    branch_to(ctx, merge_block);

    ctx.builder.position_at_end(merge_block);
    ctx.restore_initialized_slots(merge_initialized_slots_for_expr(
        &split_initialized,
        null_initialized,
        true,
        scalar_initialized,
        true,
    ));
    take_owned_temp(ctx, &temp_name, source_span)
}

/// Returns whether a declared parameter union admits PHP null without coercion.
fn php_type_accepts_null(ty: &PhpType) -> bool {
    match ty {
        PhpType::Mixed | PhpType::Void => true,
        PhpType::Union(members) => members.iter().any(php_type_accepts_null),
        _ => false,
    }
}

/// Normalizes reordered call operands to their declared parameter storage.
///
/// Named and spread arguments are evaluated in source order and then reordered, so their
/// int-to-float, boxed-scalar, and checked heap narrowing happen here in parameter order.
/// By-reference parameters and the variadic tail remain untouched. Allocating conversions become
/// owned EIR values so normal alias-aware call cleanup can transfer or release them safely.
pub(super) fn coerce_operands_to_params(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    operands: Vec<crate::ir::ValueId>,
) -> Vec<crate::ir::ValueId> {
    coerce_operands_to_params_guarded(ctx, sig, operands, None, false)
}

/// Normalizes reordered operands and first checks each runtime-typed operand bound to a
/// declared scalar parameter, in parameter order and after every argument was evaluated.
///
/// `sources` says, per parameter, how to decide whether its operand needs the check; `None`
/// keeps the previous behaviour of callers that never guard.
pub(super) fn coerce_operands_to_params_guarded(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    operands: Vec<crate::ir::ValueId>,
    sources: Option<&[super::scalar_param_guards::GuardSource]>,
    positional: bool,
) -> Vec<crate::ir::ValueId> {
    coerce_operands_to_params_with_checks(ctx, sig, operands, sources, positional, &[])
}

/// Normalizes operands bound from boxed unpack slots (`lower_boxed_spread_args`).
///
/// Every slot holds a `mixed` box whatever its source was, so each declared class-like
/// parameter gets the runtime class check the other call paths defer for `mixed` sources.
/// `sources` decides the scalar checks as in [`coerce_operands_to_params_guarded`].
///
/// A parameter in `prechecked` was already checked at its turn
/// (`check_boxed_slot_object_param`): it is only unboxed here, so nothing is checked twice.
pub(super) fn coerce_boxed_operands_to_params(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    operands: Vec<crate::ir::ValueId>,
    span: Span,
    sources: &[super::scalar_param_guards::GuardSource],
    prechecked: &[bool],
) -> Vec<crate::ir::ValueId> {
    let regular_param_count = crate::types::call_args::regular_param_count(sig);
    let limit = operands.len().min(regular_param_count);
    let checked = |index: usize| prechecked.get(index).copied().unwrap_or(false);
    let object_checks = (0..limit)
        .filter(|index| boxed_slot_object_param(sig, *index) && !checked(*index))
        .map(|index| DeferredObjectParamCheck { index, span, reference_local: None, callable: false })
        .collect::<Vec<_>>();
    let mut operands =
        coerce_operands_to_params_with_checks(ctx, sig, operands, Some(sources), false, &object_checks);
    for index in (0..limit).filter(|index| boxed_slot_object_param(sig, *index) && checked(*index)) {
        let param_ty = sig.params[index].1.clone();
        if !matches!(param_ty, PhpType::Object(_)) || callee_reflects_boxed_object(ctx) {
            continue;
        }
        let value = lowered_value_from_id(ctx, operands[index]);
        // The ordered pass may already have converted the operand to the declared class (a
        // statically known object keeps its raw representation): only a box needs unboxing.
        if !matches!(value.ir_type, IrType::Heap(IrHeapKind::Mixed | IrHeapKind::Union)) {
            continue;
        }
        let unboxed = ctx.emit_owned_value(Op::MixedUnbox, vec![value.value], None, param_ty.clone(),
            Op::mixed_unbox_effects(&param_ty), Some(span));
        release_coerced_source_if_owned(ctx, value, Some(span));
        operands[index] = root_evaluated_call_argument(ctx, unboxed, Span::dummy()).value;
    }
    operands
}

/// Whether a boxed unpack slot bound to regular parameter `index` needs the runtime class check.
pub(super) fn boxed_slot_object_param(sig: &FunctionSig, index: usize) -> bool {
    !sig.ref_params.get(index).copied().unwrap_or(false)
        && sig.declared_params.get(index).copied().unwrap_or(false)
        && sig.params.get(index).is_some_and(|(_, ty)|
            crate::types::object_boundary::declared_param_boundary(ty).is_some())
}

/// Normalizes a call's operands and runs, in parameter order after every argument was
/// evaluated, both the scalar checks `sources` selects and the class-like (and by-reference
/// and `callable`) parameter checks its argument evaluation deferred
/// (`DeferredObjectParamChecks`): the first invalid parameter in declaration order throws, as
/// in PHP.
pub(super) fn coerce_operands_to_params_with_checks(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    mut operands: Vec<crate::ir::ValueId>,
    sources: Option<&[super::scalar_param_guards::GuardSource]>,
    positional: bool,
    object_checks: &[DeferredObjectParamCheck],
) -> Vec<crate::ir::ValueId> {
    use super::scalar_param_guards::GuardSource;
    let object_check = |index: usize| object_checks.iter()
        .find(|check| check.index == index && !check.callable).map(|check| check.span);
    let callable_check = |index: usize| object_checks.iter()
        .find(|check| check.index == index && check.callable).map(|check| check.span);
    // A declared `callable` is checked on callee entry; the caller checks it here only to keep
    // parameter order with another parameter it checks itself.
    let regular_param_count = crate::types::call_args::regular_param_count(sig);
    let limit = operands.len().min(regular_param_count);
    let guard_span = ctx.call_site_span.unwrap_or_else(Span::dummy);
    let needs_guard = (0..limit)
        .map(|index| {
            let source = sources.map_or(GuardSource::Skip, |sources| {
                sources.get(index).copied().unwrap_or(GuardSource::Skip)
            });
            super::scalar_param_guards::guarded_scalar_param(ctx, sig, index, operands[index], source)
                .map(|_| source)
        })
        .collect::<Vec<_>>();
    let check_callables = object_checks.iter().any(|check| !check.callable)
        || needs_guard.iter().any(Option::is_some);
    let reference_check = |index: usize| object_checks.iter()
        .find(|check| check.index == index)
        .and_then(|check| check.reference_local.clone().map(|local| (local, check.span)));
    // A positional operand whose check was deferred here is converted inside the check loop,
    // right after its own check, as when it was converted while its argument was lowered.
    let deferred_positional = (0..limit)
        .map(|index| positional && needs_guard[index].is_some())
        .collect::<Vec<_>>();
    let needs_coercion = (0..limit)
        .map(|index| (!deferred_positional[index]
            && (needs_guard[index].is_some() || operand_needs_param_coercion(ctx, sig, &operands, index)))
            || object_check(index).is_some() || callable_check(index).is_some())
        .collect::<Vec<_>>();
    // A check can throw (a refusal, a precision deprecation's handler, a `Stringable`'s
    // `__toString()`), so every owned operand is published first, the checked ones included:
    // the unwinder then releases them after the exception exists, so a destructor they run
    // throws with it as its previous exception, and a check that converts its operand (an
    // `int`/`float` binding, a string conversion) reads a borrowed value and never releases a
    // box an owner still points at.
    let publish = needs_coercion.iter().any(|needs| *needs)
        || deferred_positional.iter().any(|deferred| *deferred);
    if publish {
        // Source evaluation has completed, but any parameter conversion below can throw.
        // Publish the one last source value that did not need protection during source
        // evaluation, plus synthesized owned operands, before the first conversion runs.
        for index in 0..limit {
            if sig.ref_params.get(index).copied().unwrap_or(false) {
                continue;
            }
            let lowered = lowered_value_from_id(ctx, operands[index]);
            // A deferred check's box is never the call's operand (the check passes a scalar):
            // its slot can own it outright, with no retain/release pair on the accepting path.
            operands[index] = if deferred_positional[index] {
                super::call_operand_owners::move_evaluated_call_argument_into_root(
                    ctx, lowered, Span::dummy(),
                ).value
            } else {
                root_evaluated_call_argument(ctx, lowered, Span::dummy()).value
            };
        }
        // The operands after the regular parameters (a variadic's collected array, built from
        // extra named arguments after every source was evaluated) are owned too, so a check's
        // `TypeError` releases them while unwinding.
        if !variadic_param_is_by_ref(sig) {
            for index in limit..operands.len() {
                let lowered = lowered_value_from_id(ctx, operands[index]);
                operands[index] =
                    root_evaluated_call_argument(ctx, lowered, Span::dummy()).value;
            }
        }
    }
    // The last operand whose check or conversion can throw. A string converted for it (or after
    // it) has nothing left to survive before the call, which roots it like any owned operand.
    let last_throwing_operand = (0..limit).rev().find(|index| {
        needs_guard[*index].is_some() || needs_coercion[*index]
            || (sig.ref_params.get(*index).copied().unwrap_or(false) && reference_check(*index).is_some())
    });
    for index in 0..limit {
        if sig.ref_params.get(index).copied().unwrap_or(false) {
            if let Some(check) = object_checks.iter()
                .find(|check| check.index == index && check.reference_local.is_some())
            {
                run_deferred_param_check(ctx, sig, check, operands[index]);
            }
            continue;
        }
        let Some((_, declared_param_ty)) = sig.params.get(index) else {
            continue;
        };
        let value = operands[index];
        // A refusal raised from the callee's frame lists every argument the call passed.
        let outer_trace = ctx.binding_trace.take();
        if limit >= 1 {
            ctx.binding_trace = Some((operands[..limit].to_vec(), index));
        }
        // Nullable numeric declarations reached through named or reordered arguments bypass the
        // positional call-time path; bind them through the same null-preserving conversion before
        // the exact-tag union guard, so int widens to float under strict_types and weak
        // coercions still happen.
        if sig.declared_params.get(index).copied().unwrap_or(false)
            && ctx.builder.value_php_type(value) != *declared_param_ty
        {
            if let Some((target, true)) = numeric_scalar_target(declared_param_ty) {
                let source_php_ty = ctx.builder.value_php_type(value).clone();
                let source_ty = source_php_ty.codegen_repr();
                let boxed_source = matches!(
                    source_ty,
                    PhpType::Mixed | PhpType::Union(_) | PhpType::TaggedScalar
                );
                let direct_int_to_float = target == PhpType::Float
                    && matches!(source_php_ty, PhpType::Int)
                    && !matches!(
                        ctx.builder.value_type(value),
                        IrType::Heap(IrHeapKind::Mixed | IrHeapKind::Union)
                    );
                if direct_int_to_float {
                    let converted = apply_scalar_param_cast(
                        ctx,
                        CastType::Float,
                        LoweredValue { value, ir_type: ctx.builder.value_type(value) },
                        declared_param_ty,
                        None,
                    );
                    operands[index] =
                        root_evaluated_call_argument(ctx, converted, Span::dummy()).value;
                    ctx.binding_trace = outer_trace;
                    continue;
                }
                let exact = (target == PhpType::Float && source_ty == PhpType::Float)
                    || (target == PhpType::Int && source_ty == PhpType::Int)
                    || matches!(source_php_ty, PhpType::Void);
                if boxed_source || (!ctx.php_strict_types && !exact) {
                    let lowered = LoweredValue { value, ir_type: ctx.builder.value_type(value) };
                    let boxed = if boxed_source {
                        lowered
                    } else {
                        ctx.box_value_as_mixed(lowered, PhpType::Mixed, None)
                    };
                    let converted = bind_nullable_boxed_value_to_scalar_param(
                        ctx,
                        boxed,
                        declared_param_ty,
                        &target,
                        sig,
                        index,
                        &Expr::new(ExprKind::Null, guard_span),
                    );
                    operands[index] =
                        root_evaluated_call_argument(ctx, converted, Span::dummy()).value;
                    ctx.binding_trace = outer_trace;
                    continue;
                }
            }
        }
        let guarded = guard_union_argument(
            ctx,
            sig,
            index,
            LoweredValue {
                value,
                ir_type: ctx.builder.value_type(value),
            },
            &Expr::new(ExprKind::Null, guard_span),
        );
        ctx.binding_trace = outer_trace;
        operands[index] = guarded.value;
        let value = guarded.value;
        if let Some(check) = object_checks.iter().find(|check| check.index == index
            && (!check.callable || check_callables))
        {
            // A refusal raised from the callee's frame lists every argument the call passed.
            let outer_trace = ctx.binding_trace.take();
            if limit > 1 && !check.callable {
                ctx.binding_trace = Some((operands[..limit].to_vec(), index));
            }
            operands[index] = run_deferred_param_check(ctx, sig, check, value);
            ctx.binding_trace = outer_trace;
            if !check.callable {
                continue;
            }
        }
        if let Some(source) = needs_guard[index] {
            emit_property_type_guards_before(ctx, index);
            let lowered = lowered_value_from_id(ctx, value);
            // A refusal raised from the callee's frame lists every argument the call passed.
            let outer_trace = ctx.binding_trace.take();
            if limit >= 1 {
                ctx.binding_trace = Some((operands[..limit].to_vec(), index));
            }
            let guarded_scalar = super::scalar_param_guards::guard_scalar_param(
                ctx, sig, index, lowered, source, guard_span, false, &[],
            );
            ctx.binding_trace = outer_trace;
            if let Some(converted) = guarded_scalar {
                // The guard already produced the `int`/`float` PHP binds; the published box
                // retires with the call's operands.
                operands[index] = converted.value;
                continue;
            }
            if deferred_positional[index] && declared_param_ty.codegen_repr() == PhpType::Str {
                // The same conversion argument lowering would have made, from the published
                // (borrowed) box, so it releases nothing. It carries the call's span: a
                // conversion that can warn publishes its span as the current line, and a
                // span-less one would publish line 0 over the caller's site (a
                // compiler-generated span is not published at all). The string it makes is
                // published too when a later check (or a pending property check) can still
                // throw. Otherwise it stays the owned operand the call roots: publishing it
                // here made the call persist a second copy of it.
                let source = lowered_value_from_id(ctx, operands[index]);
                let string = coerce_to_string_at_span(ctx, source, Some(guard_span));
                let later_check_can_throw = last_throwing_operand != Some(index)
                    || ctx.call_argument_evaluation_scopes.last().is_some_and(|scope| {
                        scope.expression_depth == ctx.expression_depth
                            && !scope.pending_property_type_guards.is_empty()
                    });
                operands[index] = if later_check_can_throw {
                    root_evaluated_call_argument(ctx, string, Span::dummy()).value
                } else {
                    string.value
                };
                continue;
            }
        }
        let value = if sig.declared_params.get(index).copied().unwrap_or(false) {
            guard_nominal_object_param(ctx, LoweredValue {
                value,
                ir_type: ctx.builder.value_type(value),
            }, declared_param_ty, None, None)
        } else {
            LoweredValue {
                value,
                ir_type: ctx.builder.value_type(value),
            }
        };
        let value = if sig.declared_params.get(index).copied().unwrap_or(false) {
            guard_nullable_int_param(ctx, value, declared_param_ty, None)
        } else {
            value
        };
        let value = if sig.declared_params.get(index).copied().unwrap_or(false)
            && !value_is_box_of_static_value(ctx, value.value)
        {
            guard_gradual_union_param(ctx, value, declared_param_ty, None)
        } else {
            value
        };
        if sig.declared_params.get(index).copied().unwrap_or(false)
            && !ctx.php_strict_types
            && is_nullable_string_param(declared_param_ty)
            && ctx.builder.value_php_type(value.value) != *declared_param_ty
            && matches!(
                ctx.builder.value_php_type(value.value).codegen_repr(),
                PhpType::Mixed | PhpType::Union(_)
            )
        {
            operands[index] = coerce_gradual_nullable_string_param(
                ctx,
                value,
                declared_param_ty,
                None,
            )
            .value;
            continue;
        }
        operands[index] = value.value;
        let value = value.value;
        let operand_php_ty = ctx.builder.value_php_type(value).clone();
        let operand_ty = operand_php_ty.codegen_repr();
        let param_ty = declared_param_ty.codegen_repr();
        // Same ordering rule as the positional path: a `Stringable` object bound to the weak
        // `string` arm converts first (the final else-if arm), instead of being boxed as itself.
        let scalar_param_cast =
            crate::types::param_binding::scalar_param_cast(declared_param_ty, &operand_php_ty);
        let weak_string_object = matches!(operand_ty, PhpType::Object(_))
            && !param_accepts_object_without_string_coercion(ctx, declared_param_ty, &operand_ty)
            && scalar_param_cast.is_some();
        // A scalar the declaration converts (weak-mode scalar binding, or the int-to-float
        // widening `strict_types` keeps) must reach the conversion arm below instead of being
        // boxed as its source type first.
        let scalar_cast_selected = scalar_param_cast.is_some()
            && (!ctx.php_strict_types
                || (matches!(operand_php_ty, PhpType::Int)
                    && scalar_param_cast == Some(crate::parser::ast::CastType::Float)));
        if sig.declared_params.get(index).copied().unwrap_or(false)
            && param_ty == PhpType::Mixed
            && operand_ty != PhpType::Mixed
            && !weak_string_object
            && !scalar_cast_selected
        {
            let lowered = LoweredValue {
                value,
                ir_type: ctx.builder.value_type(value),
            };
            operands[index] = ctx
                .box_value_as_mixed(lowered, PhpType::Mixed, None)
                .value;
        } else if matches!(param_ty, PhpType::Array(_) | PhpType::AssocArray { .. })
            && operand_ty == PhpType::Iterable
        {
            // `iterable` is `array|Traversable` and carries a representation the array helpers
            // cannot walk. Materialising it here is what makes the binding SOUND: re-typing the
            // value instead -- which is what a narrowing rule would do -- hands the callee
            // something it reads as fixed-size slots, and it segfaults. Keys are preserved, which
            // is both `iterator_to_array()`'s default and what php does when the value is already
            // an array.
            //
            // A reserved helper stands in for a builtin, whose array parameter php does NOT
            // widen: a Traversable raises php's `TypeError`. The checked conversion is the same
            // boundary a boxed operand takes, with the builtin's own message.
            let iterable = LoweredValue { value, ir_type: crate::ir_lower::context::value_ir_type(&PhpType::Iterable) };
            if let Some(checked) = reserved_helper_iterable_guard(ctx, iterable, index) {
                operands[index] = checked.value;
            } else {
            operands[index] = ctx
                .emit_value(
                    Op::RuntimeCall,
                    vec![value],
                    Some(Immediate::RuntimeCall(
                        crate::ir::RuntimeCallTarget::Function(
                            crate::ir::RuntimeFnId::IteratorToArray,
                        ),
                    )),
                    PhpType::AssocArray {
                        key: Box::new(PhpType::Mixed),
                        value: Box::new(PhpType::Mixed),
                    },
                    crate::ir::RuntimeFnId::IteratorToArray.effects(),
                    None,
                )
                .value;
            }
        } else if param_ty == PhpType::Float
            && matches!(operand_ty, PhpType::Int | PhpType::Bool)
        {
            let lowered = LoweredValue {
                value,
                ir_type: IrType::I64,
            };
            let coerced = coerce_to_float_at_span(ctx, lowered, None);
            operands[index] =
                root_evaluated_call_argument(ctx, coerced, Span::dummy()).value;
        } else if param_ty == PhpType::Str
            && matches!(
                operand_ty,
                PhpType::Mixed | PhpType::TaggedScalar | PhpType::Union(_)
            )
        {
            let lowered = LoweredValue {
                value,
                ir_type: ctx.builder.value_type(value),
            };
            let coerced = coerce_to_string_at_span(ctx, lowered, None);
            operands[index] =
                root_evaluated_call_argument(ctx, coerced, Span::dummy()).value;
        } else if param_ty == PhpType::Callable
            && matches!(operand_ty, PhpType::Mixed | PhpType::Union(_))
        {
            let lowered = LoweredValue { value, ir_type: ctx.builder.value_type(value) };
            let coerced = if ctx.builder.value_php_type(value) == PhpType::DeclaredCallable {
                super::declared_callables::normalize_declared_callable(ctx, lowered, Span::dummy())
            } else {
                unbox_callable_param_storage(ctx, lowered, None)
            };
            operands[index] =
                root_evaluated_call_argument(ctx, coerced, Span::dummy()).value;
        } else if param_ty == PhpType::Iterable
            && matches!(operand_ty, PhpType::Mixed | PhpType::Union(_))
        {
            let lowered = LoweredValue { value, ir_type: ctx.builder.value_type(value) };
            let diagnostic = builtin_iterable_param_type_error(ctx, sig, index);
            let coerced = unbox_iterable_param_storage_with(ctx, lowered, None, diagnostic);
            operands[index] =
                root_evaluated_call_argument(ctx, coerced, Span::dummy()).value;
        } else if matches!(param_ty, PhpType::Array(_) | PhpType::AssocArray { .. })
            && matches!(operand_ty, PhpType::Mixed | PhpType::Union(_))
        {
            let lowered = LoweredValue { value, ir_type: ctx.builder.value_type(value) };
            let declared_hash = sig.declared_params.get(index).copied().unwrap_or(false)
                && matches!(param_ty, PhpType::AssocArray { .. });
            let coerced = if declared_hash {
                unbox_hash_param_storage(ctx, lowered, param_ty.clone(), None)
            } else {
                let source_ty = ctx.builder.value_php_type(value);
                let lowered = guard_unproven_array_argument(
                    ctx, sig, index, lowered, &source_ty, guard_span,
                );
                unbox_array_param_storage(ctx, lowered, param_ty.clone(), None)
            };
            operands[index] =
                root_evaluated_call_argument(ctx, coerced, Span::dummy()).value;
        } else if let Some(hash_ty) = packed_argument_param_storage(ctx, sig, index, value) {
            // `ArrayToHash` consumes one owner of its operand, so the argument (a borrowed
            // local, or a temporary the pass above already rooted) lends it a reference of its
            // own. The caller's list is untouched and the callee receives an independent hash.
            let lowered = lowered_value_from_id(ctx, value);
            let source =
                crate::ir_lower::ownership::acquire_if_refcounted(ctx, lowered, None);
            let converted = ctx.emit_value(
                Op::ArrayToHash,
                vec![source.value],
                None,
                hash_ty,
                Op::ArrayToHash.default_effects(),
                None,
            );
            operands[index] =
                root_evaluated_call_argument(ctx, converted, Span::dummy()).value;
        } else if (sig.declared_params.get(index).copied().unwrap_or(false)
            || matches!(operand_ty, PhpType::Object(_)))
            && !param_accepts_object_without_string_coercion(
                ctx,
                declared_param_ty,
                &operand_ty,
            )
        {
            // Same declared-parameter scalar binding the positional path applies, run here in
            // parameter order because named and spread arguments are lowered in source order
            // and only reordered afterwards.
            let lowered = LoweredValue {
                value,
                ir_type: ctx.builder.value_type(value),
            };
            if let Some(coerced) = apply_declared_scalar_cast(ctx, declared_param_ty, lowered, None) {
                operands[index] =
                    root_evaluated_call_argument(ctx, coerced, Span::dummy()).value;
            }
        }
        let lowered = LoweredValue {
            value: operands[index],
            ir_type: ctx.builder.value_type(operands[index]),
        };
        let source_ty = ctx.builder.value_php_type(lowered.value).codegen_repr();
        // An UNDECLARED parameter whose inferred type is a container is still a boxed `mixed`
        // cell in the callee's EIR contract (`eir_signature_with_php_param_contracts`), so a
        // boxed argument is already in the shape the callee reads. Narrowing it to the inferred
        // container type would demand an array of something php lets the function receive as
        // anything: the recursive `dumpv($item)` of a walker over `preg_match_all()`'s matches
        // threw "Value must be of type array, string given" for the first string element.
        if !sig.declared_params.get(index).copied().unwrap_or(false)
            && matches!(param_ty, PhpType::Array(_) | PhpType::AssocArray { .. })
            && matches!(source_ty, PhpType::Mixed | PhpType::Union(_))
        {
            continue;
        }
        // A `false` parameter keeps a boxed argument boxed so the backend's false-parameter
        // guard throws php's `TypeError`; the bool cast would fold `0`, `""` and `[]` to false.
        if *declared_param_ty == PhpType::False && matches!(source_ty, PhpType::Mixed) {
            continue;
        }
        let lowered = crate::ir_lower::expr::coerce_container_to_mixed_payload(
            ctx,
            lowered,
            &source_ty,
            &param_ty,
            None,
        );
        operands[index] = crate::ir_lower::gradual_coercions::coerce_gradual_value_to_boundary(
            ctx,
            lowered,
            &param_ty,
            None,
        )
        .value;
    }
    operands
}

/// Raises the current call's deferred property by-reference checks for parameters before
/// `index`, ahead of the runtime scalar check on `index`.
///
/// Both kinds of check run after every argument was evaluated, and PHP raises the first
/// failing parameter's `TypeError`: `f($box->text, $null)` for `f(int &$a, int $b)` must
/// report argument #1. The remaining property checks stay with the scope and still run in
/// `finish_call_argument_evaluation`.
pub(super) fn emit_property_type_guards_before(ctx: &mut LoweringContext<'_, '_>, index: usize) {
    let depth = ctx.expression_depth;
    let Some(scope) = ctx.call_argument_evaluation_scopes.last_mut() else {
        return;
    };
    if scope.expression_depth != depth {
        return;
    }
    let (earlier, later): (Vec<_>, Vec<_>) = std::mem::take(&mut scope.pending_property_type_guards)
        .into_iter()
        .partition(|guard| guard.param_index < index);
    scope.pending_property_type_guards = later;
    for guard in &earlier {
        emit_property_type_guard(ctx, guard);
    }
}

/// Returns whether parameter-order normalization will emit a conversion for one operand.
fn operand_needs_param_coercion(
    ctx: &LoweringContext<'_, '_>,
    sig: &FunctionSig,
    operands: &[crate::ir::ValueId],
    index: usize,
) -> bool {
    if sig.ref_params.get(index).copied().unwrap_or(false) {
        return false;
    }
    let Some((_, declared_param_ty)) = sig.params.get(index) else {
        return false;
    };
    let declared = sig.declared_params.get(index).copied().unwrap_or(false);
    let operand_ty = ctx.builder.value_php_type(operands[index]).codegen_repr();
    let param_ty = declared_param_ty.codegen_repr();
    // The declared-parameter guards of the loop above can throw too: the nominal class check of
    // an object parameter, exactly when `guard_nominal_object_param` will emit one (an operand of a
    // class the checker already knows is accepted needs no protection), the nullable-int check, and the
    // nullable-string coercion of a gradual operand.
    if declared
        && (plan_nominal_object_guard(ctx, operands[index], declared_param_ty).is_some()
            || crate::types::param_binding::nullable_int_requires_runtime_param_guard(
                declared_param_ty,
                &operand_ty,
            )
            || (is_nullable_string_param(declared_param_ty)
                && matches!(operand_ty, PhpType::Mixed | PhpType::Union(_))))
    {
        return true;
    }
    (param_ty == PhpType::Float && matches!(operand_ty, PhpType::Int | PhpType::Bool))
        || (matches!(param_ty, PhpType::Array(_) | PhpType::AssocArray { .. })
            && operand_ty == PhpType::Iterable)
        || (param_ty == PhpType::Str
            && matches!(operand_ty, PhpType::Mixed | PhpType::Union(_)))
        || (param_ty == PhpType::Callable
            && matches!(operand_ty, PhpType::Mixed | PhpType::Union(_)))
        || (param_ty == PhpType::Iterable
            && matches!(operand_ty, PhpType::Mixed | PhpType::Union(_)))
        || (matches!(param_ty, PhpType::Array(_) | PhpType::AssocArray { .. })
            && matches!(operand_ty, PhpType::Mixed | PhpType::Union(_)))
        || packed_argument_param_storage(ctx, sig, index, operands[index]).is_some()
        || (declared
            && crate::types::param_binding::scalar_param_cast(
                declared_param_ty,
                &ctx.builder.value_php_type(operands[index]),
            )
            .is_some())
}

/// Passes a program-global variable to a by-reference `mixed` parameter as its shared cell.
///
/// A top-level variable that some function declares `global` lives in program-global storage,
/// not in a frame slot, so the ordinary by-reference path had no address to hand over: the
/// callee received a copy and its writes were lost. `sort($a)` lowered through the
/// `__elephc_sort_mixed(&$array)` prelude left `$a` unsorted with no diagnostic. A hidden local
/// bound to the global's shared reference cell (as `global $a` binds one in a function) gives
/// the call that address. Superglobals keep their own path.
fn lower_global_storage_ref_arg(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    arg: &Expr,
) -> Option<crate::ir::ValueId> {
    if !sig.ref_params.get(index).copied().unwrap_or(false) {
        return None;
    }
    let (_, param_ty) = sig.params.get(index)?;
    if param_ty.codegen_repr() != PhpType::Mixed {
        return None;
    }
    let ExprKind::Variable(name) = &arg.kind else {
        return None;
    };
    if crate::superglobals::is_superglobal(name) {
        if ctx.web {
            // A `--web` superglobal's cell holds the bare hash, not the box a `mixed &$x`
            // parameter reads: `lower_by_ref_call_through_temps` passes it through a temporary.
            return None;
        }
        // A superglobal has no frame slot either: the argument was a copy of its storage, so
        // `f($_GET)` and `rsort($_GET)` (through `__elephc_rsort_mixed(mixed &$array)`) wrote to
        // the copy and `$_GET` kept its old value. Bind a hidden local to the superglobal's
        // shared cell, as `$x = &$_GET` does.
        let temp = crate::names::generated_local_name(&format!("superglobal_ref_arg_{name}"));
        ctx.bind_superglobal_ref_alias(&temp, name, Some(arg.span));
        return Some(ctx.load_local(&temp, Some(arg.span)).value);
    }
    if !ctx.local_uses_global_storage(name) {
        return None;
    }
    let temp = crate::names::generated_local_name(&format!("global_ref_arg_{name}"));
    ctx.bind_superglobal_ref_alias(&temp, name, Some(arg.span));
    Some(ctx.load_local(&temp, Some(arg.span)).value)
}

/// Returns the hash a packed list operand is rebuilt into for a declared by-value hash
/// parameter, or `None` when the operand already has the parameter's storage.
///
/// Only user-declared parameter types take part: a builtin's signature describes what its
/// runtime helper accepts, and those helpers read either layout through the heap kind.
fn packed_argument_param_storage(
    ctx: &LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    operand: crate::ir::ValueId,
) -> Option<PhpType> {
    if !sig.declared_params.get(index).copied().unwrap_or(false)
        || sig.ref_params.get(index).copied().unwrap_or(false)
    {
        return None;
    }
    let (_, param_ty) = sig.params.get(index)?;
    crate::types::packed_argument_hash_storage(param_ty, &ctx.builder.value_php_type(operand))
}

/// Returns the whole-variable name of a plain by-reference array output whose current
/// storage `zend_try_array_init()` must replace before the call.
///
/// Only an unset variable or a concrete non-array value needs the seed; an initialized array
/// keeps its own storage, and a `mixed`/union local keeps the callee's runtime array check.
pub(super) fn by_ref_array_output_seed_target<'a>(
    ctx: &LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    arg: &'a Expr,
) -> Option<&'a str> {
    if !sig.ref_params.get(index).copied().unwrap_or(false) {
        return None;
    }
    let (_, param_ty) = sig.params.get(index)?;
    if !param_ty.is_php_array()
        || crate::types::is_written_reference_array_param(
            &sig.ref_params,
            &sig.param_type_exprs,
            index,
        )
    {
        return None;
    }
    let mut place = arg;
    while let ExprKind::NamedArg { value, .. } | ExprKind::ErrorSuppress(value) = &place.kind {
        place = value;
    }
    let ExprKind::Variable(name) = &place.kind else {
        return None;
    };
    let slot_initialized = ctx
        .local_slots
        .get(name)
        .is_some_and(|slot| ctx.slot_is_initialized(*slot));
    // `zend_try_array_init()` replaces a `mixed` or union value too. Gate that broader seed
    // on `parse_str()` so a userland `array &$a` parameter keeps its runtime TypeError for a
    // non-array value. `call_description` is the canonical callee during argument lowering.
    let parse_str = ctx
        .call_description
        .as_deref()
        .is_some_and(|callee| callee.trim_start_matches('\\').eq_ignore_ascii_case("parse_str"));
    let storage = ctx.local_type(name).codegen_repr();
    let concrete_non_array = if parse_str {
        !matches!(storage, PhpType::Array(_) | PhpType::AssocArray { .. })
    } else {
        !matches!(
            storage,
            PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Mixed | PhpType::Union(_)
        )
    };
    (!slot_initialized || concrete_non_array).then_some(name.as_str())
}

/// Normalizes concrete local arrays to the storage required by their by-reference parameter.
pub(super) fn lower_by_ref_array_arg_with_signature(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    arg: &Expr,
) -> Option<crate::ir::ValueId> {
    if !sig.ref_params.get(index).copied().unwrap_or(false) {
        return None;
    }
    let (_, param_ty) = sig.params.get(index)?;
    let ExprKind::Variable(name) = &arg.kind else {
        return None;
    };
    // php-src's `parse_str()` runs its by-reference result through `zend_try_array_init`,
    // replacing an unset, null, or other value with a fresh array before parsing (the
    // parameter has no type in arginfo). The documented `array` hint on the prelude would
    // reject a null cell at entry, so seed the caller's slot with the empty array PHP's
    // parser creates. Initialized arrays keep their own storage.
    if let Some(name) = by_ref_array_output_seed_target(ctx, sig, index, arg) {
        let name = name.to_string();
        let empty_ty = PhpType::Array(Box::new(PhpType::Mixed));
        let empty = ctx.emit_value(
            Op::ArrayNew,
            Vec::new(),
            Some(Immediate::Capacity(0)),
            empty_ty.clone(),
            Op::ArrayNew.default_effects(),
            Some(arg.span),
        );
        ctx.store_call_argument_local(&name, empty, empty_ty, Some(arg.span));
    }
    // A method's plain `array &$x` parameter is stored as `mixed` in the signature (the checker
    // records no promotion site for it), so a typed local that is not yet a boxed cell would be
    // handed over raw and the callee's write would be refused at run time ("a by-reference
    // argument was replaced by a value its typed variable cannot hold"). Box and promote it
    // exactly as the php-array parameter form below does.
    let plain_array_param = *param_ty == PhpType::Mixed
        && sig.declared_params.get(index).copied().unwrap_or(false)
        && matches!(
            sig.param_type_exprs.get(index),
            Some(Some(crate::parser::ast::TypeExpr::Named(type_name)))
                if type_name.as_str().trim_start_matches('\\').eq_ignore_ascii_case("array")
        );
    if plain_array_param
        && matches!(ctx.local_type(name).codegen_repr(), PhpType::Array(_) | PhpType::AssocArray { .. })
    {
        let local = ctx.load_local(name, Some(arg.span));
        let array_ty = PhpType::php_array();
        let boxed = ctx.box_value_as_mixed(local, array_ty.clone(), Some(arg.span));
        ctx.store_call_argument_local(name, boxed, array_ty, Some(arg.span));
        promote_reference_return_local_argument(ctx, sig, index, arg);
        return Some(ctx.load_local(name, Some(arg.span)).value);
    }
    if param_ty.is_php_array()
        && matches!(ctx.local_type(name).codegen_repr(), PhpType::Array(_) | PhpType::AssocArray { .. })
    {
        let local = ctx.load_local(name, Some(arg.span));
        let boxed = ctx.box_value_as_mixed(local, param_ty.clone(), Some(arg.span));
        ctx.store_call_argument_local(name, boxed, param_ty.clone(), Some(arg.span));
        promote_reference_return_local_argument(ctx, sig, index, arg);
        return Some(ctx.load_local(name, Some(arg.span)).value);
    }
    // Only a written array type is a layout contract; a plain `array` hint keeps the paths below.
    if crate::types::is_written_reference_array_param(&sig.ref_params, &sig.param_type_exprs, index) {
        if let Some(storage_ty) =
            crate::types::packed_reference_argument_storage(param_ty, &ctx.local_type(name))
        {
            return Some(convert_packed_local_for_reference(ctx, sig, index, arg, name, storage_ty));
        }
    }
    if !sig.declared_params.get(index).copied().unwrap_or(false)
        || !by_ref_array_arg_needs_mixed_storage(ctx, name, param_ty)
    {
        return None;
    }
    let array_ty = PhpType::Array(Box::new(PhpType::Mixed));
    let local = ctx.load_local(name, Some(arg.span));
    let converted = ctx.emit_value(
        Op::ArrayToMixed,
        vec![local.value],
        None,
        array_ty.clone(),
        Op::ArrayToMixed.default_effects(),
        Some(arg.span),
    );
    ctx.store_call_normalized_local(name, converted, array_ty, Some(arg.span));
    promote_reference_return_local_argument(ctx, sig, index, arg);
    Some(ctx.load_local(name, Some(arg.span)).value)
}

/// Returns the class whose reference-promoted slot `$object->property` names, deciding from the
/// static receiver alone (no IR is emitted before the decision).
pub(super) fn reference_property_place_class(
    ctx: &LoweringContext<'_, '_>,
    place: &Expr,
) -> Option<String> {
    let ExprKind::PropertyAccess { object, property } = &place.kind else {
        return None;
    };
    let class = match &object.kind {
        ExprKind::This => ctx.current_class.clone()?,
        ExprKind::Variable(name) if ctx.local_slots.contains_key(name) => {
            match ctx.local_type(name).codegen_repr() {
                PhpType::Object(class) => class,
                _ => return None,
            }
        }
        _ => return None,
    };
    let class = class.trim_start_matches('\\').to_string();
    ctx.classes
        .get(class.as_str())
        .is_some_and(|info| info.reference_properties.contains(property))
        .then_some(class)
}

/// Whether a reference-promoted property can hand a by-reference parameter its own cell.
///
/// A cell holding a boxed Mixed cannot serve a parameter that writes a raw value: `bool &$x` stored
/// a bare 1 where `Symfony\\Component\\VarDumper\\Caster\\LinkStub::$inVendor` kept a box, and the next
/// read jumped through it. That parameter takes the read and write-back path, which converts.
pub(super) fn property_cell_serves_param(
    ctx: &LoweringContext<'_, '_>,
    place: &Expr,
    param_ty: &PhpType,
) -> bool {
    if reference_property_place_class(ctx, place).is_none() {
        return false;
    }
    let boxed = |ty: PhpType| matches!(ty, PhpType::Mixed | PhpType::Union(_));
    // A scalar-typed property bound to a scalar parameter keeps main's shape, a typed reference
    // cell (`promote_local_property_ref_cell`) written back through the typed property store: php
    // gives the reference the property's type source, so `int &$x` with `$x = "abc"` throws the
    // `TypeError`, which the property's own untyped cell cannot enforce. Only a callee that KEEPS
    // the reference (`__construct(private int &$total)`, recorded by the checker as a
    // property-bound site) needs the shared cell.
    if !boxed(param_ty.codegen_repr())
        && super::ref_place_args::static_place_type(ctx, place).is_some_and(|ty| {
            matches!(
                ty.codegen_repr(),
                PhpType::Int | PhpType::Float | PhpType::Str | PhpType::Bool | PhpType::False
            )
        })
        && !ctx.property_bound_promotion_is_authorized(place.span)
    {
        return false;
    }
    boxed(param_ty.codegen_repr())
        || !super::ref_place_args::static_place_type(ctx, place)
            .is_some_and(|ty| boxed(ty.codegen_repr()))
}

/// Whether a reference-promoted TYPED property of exactly the parameter's declared type is
/// handed over as its own cell instead of a temporary read and written back.
///
/// The temporary is only right while the callee drops the reference when it returns. A callee that
/// KEEPS it (`$this->d = &$p`, `static $keep = &$p`) holds the temporary, and the write-back that
/// follows the call undoes every later write through it: `new Holder($owner->items)` left the
/// owner's array untouched by `Holder::push()`. The same cell the untyped path binds
/// (`lower_by_ref_property_arg_with_signature`) serves an array or scalar parameter whose type is
/// the property's own, since neither side then reinterprets the slot.
fn typed_property_cell_is_the_argument(
    ctx: &LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    place_arg: &Expr,
) -> bool {
    if !sig.declared_params.get(index).copied().unwrap_or(false) {
        return false;
    }
    let Some((_, param_ty)) = sig.params.get(index) else { return false; };
    let mut param_ty = param_ty.clone();
    // `?int &$x` over an `int` property: the scalar cell is the same raw word, and only the
    // callee's null test differs. Symfony's `SessionBagProxy::__construct(?int &$usageIndex)` keeps
    // a reference to `Session::$usageIndex`, which `AbstractSessionListener` reads back.
    if let PhpType::Union(members) = &param_ty {
        let mut inner = members.iter().filter(|member| !matches!(member, PhpType::Void | PhpType::Never));
        if let (Some(only), None) = (inner.next(), inner.next()) {
            if members.len() == 2
                && matches!(only, PhpType::Int | PhpType::Float | PhpType::Str | PhpType::Bool)
            {
                param_ty = only.clone();
            }
        }
    }
    // `array` is declared as the union of the two array layouts.
    let array_like = |ty: &PhpType| matches!(ty, PhpType::Array(_) | PhpType::AssocArray { .. });
    let plain = match &param_ty {
        PhpType::Union(members) => !members.is_empty() && members.iter().all(array_like),
        ty => array_like(ty) || matches!(ty, PhpType::Int | PhpType::Float | PhpType::Str | PhpType::Bool),
    };
    if !plain {
        return false;
    }
    property_cell_serves_param(ctx, place_arg, &param_ty)
        && super::ref_place_args::static_place_type(ctx, place_arg)
            .is_some_and(|ty| ty == param_ty)
}

/// Lowers `$object->property` as a by-reference argument bound to the property's own cell.
///
/// php binds the parameter to the property's slot, so `new Svc($this->p)` with
/// `__construct(array &$p) { $this->p = &$p; }` leaves both objects sharing one array, and a
/// write through the parameter is a write to the property. The checker promotes such a property
/// to a reference property (`promote_by_ref_property_args`); the argument is then lowered as
/// `$alias = &$object->property; f($alias)`, the alias form whose cell handling the reference
/// suite already pins. Copying the value into a hidden local instead gave the callee a
/// reference to that temporary -- Symfony's `ServicesConfigurator` read `null` back through it.
fn lower_by_ref_property_arg_with_signature(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    arg: &Expr,
) -> Option<crate::ir::ValueId> {
    if !sig.ref_params.get(index).copied().unwrap_or(false) {
        return None;
    }
    if !property_cell_serves_param(ctx, arg, &sig.params.get(index)?.1) {
        return None;
    }
    // One alias per source position: two property arguments of one call must not share a slot.
    let alias = crate::names::generated_local_name(&format!(
        "by_ref_property_arg_{}_{}_{index}",
        arg.span.line, arg.span.col
    ));
    crate::ir_lower::expr::property_access::lower_ref_assign_property(ctx, &alias, arg, arg.span);
    let variable = Expr::new(ExprKind::Variable(alias), arg.span);
    Some(lower_arg_with_signature(ctx, sig, index, &variable))
}

/// Converts a typed list local, in place, to the layout a declared by-reference container
/// parameter is compiled for: a hash (`array<K, V>`) or a list of boxed values (`array<mixed>`).
///
/// The callee reads and writes the caller's variable through the reference, so the variable
/// has to hold the declared layout before its address is taken. The conversion consumes the
/// local's owner and the local is re-typed and stored back, which also records the conversion
/// for the statement fixed point, so a call inside a loop or a branch converts the local at
/// the region entry instead of mid-flight.
///
/// The checker accepts only an ordinary local here (rule 4 of `require_boxed_by_ref_storage`).
/// A slot lowering cannot convert in place after all is refused rather than bound unconverted.
fn convert_packed_local_for_reference(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    arg: &Expr,
    name: &str,
    storage_ty: PhpType,
) -> crate::ir::ValueId {
    if ctx.is_ref_bound_local(name)
        || !crate::ir_lower::stmt::local_slot_is_convertible_here(ctx, name)
    {
        crate::ir_lower::diagnostics::refuse(
            arg.span,
            "A list variable that other code already reads as a typed list cannot be bound to a \
             by-reference parameter with another array layout; declare the variable with the \
             parameter's type",
        );
    }
    let local = ctx.load_local(name, Some(arg.span));
    if matches!(storage_ty.codegen_repr(), PhpType::AssocArray { .. }) {
        // The conversion MOVES the slot's reference: the retyping store below releases nothing,
        // so a plain `ArrayToHash` over a slot load left the caller's list leaked.
        let hash = ctx.emit_local_array_to_hash_move(name, local, storage_ty.clone(), arg.span);
        // The callee reaches the hash through this slot's address, so the slot has to keep
        // holding the raw container pointer. A plain re-typing store would widen the frame
        // slot to a boxed cell instead, and the callee would then read the box as the table.
        ctx.store_retyped_container_local(name, hash, storage_ty, Some(arg.span));
    } else {
        let boxed = ctx.emit_value(
            Op::ArrayToMixed,
            vec![local.value],
            None,
            storage_ty.clone(),
            Op::ArrayToMixed.default_effects(),
            Some(arg.span),
        );
        ctx.store_mutated_local(name, boxed, storage_ty, Some(arg.span));
    }
    promote_reference_return_local_argument(ctx, sig, index, arg);
    ctx.load_local(name, Some(arg.span)).value
}

/// Lowers `$array[$index]` as a direct by-reference argument cell address.
pub(super) fn lower_by_ref_array_element_arg_with_signature(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    arg: &Expr,
) -> Option<crate::ir::ValueId> {
    if !sig.ref_params.get(index).copied().unwrap_or(false) {
        return None;
    }
    let ExprKind::ArrayAccess { array, index: element_index } = &arg.kind else {
        return None;
    };
    let ExprKind::Variable(array_name) = &array.kind else {
        return None;
    };
    let local_ty = ctx.local_type(array_name).codegen_repr();
    let (_, param_ty) = sig.params.get(index)?;
    if let PhpType::AssocArray { key, value } = &local_ty {
        // A ref-bound table is shared with another frame that keeps its declared layout; the
        // typed write-back rewrite in `ref_place_args` handles those elements instead.
        if param_ty.codegen_repr() == PhpType::Mixed
            && matches!(value.codegen_repr(), PhpType::Pointer(_) | PhpType::Buffer(_) | PhpType::Packed(_))
        {
            // Widening boxes raw pointer, buffer and packed words as plain integers, which would
            // corrupt every entry of the hash before the callee even runs.
            crate::ir_lower::diagnostics::refuse(
                arg.span,
                "A typed array element holding pointers, or whose own entries are arrays or \
                 objects, cannot be passed to a wider by-reference parameter; declare the \
                 parameter with the element's exact type",
            );
        } else if param_ty.codegen_repr() == PhpType::Mixed
            && value.codegen_repr() != PhpType::Mixed
            && !ctx.is_ref_bound_local(array_name)
        {
            // The callee stores a boxed value through this entry's cell, so the hash's value type
            // becomes `mixed` first, as the list branch below widens its slots. Left typed, a later
            // `$map["k"]` read the box `append(array &$v)` published as a raw `array<int>`, and
            // `implode()` printed its slot pointers. Binding the concrete entry also left the
            // local typed `int` while the callee stored an object in it.
            let parent = ctx.load_local(array_name, Some(array.span));
            let owned =
                crate::ir_lower::ownership::acquire_if_refcounted(ctx, parent, Some(arg.span));
            let widened_ty = PhpType::AssocArray {
                key: key.clone(),
                value: Box::new(PhpType::Mixed),
            };
            let converted = ctx.emit_value(
                Op::HashToMixed,
                vec![owned.value],
                None,
                widened_ty.clone(),
                Op::HashToMixed.default_effects(),
                Some(arg.span),
            );
            ctx.store_call_argument_local(array_name, converted, widened_ty, Some(arg.span));
        }
        return Some(managed_element_ref_cell_arg(
            ctx, array_name, array.span, element_index, param_ty, arg.span,
        ));
    }
    if matches!(local_ty, PhpType::Mixed | PhpType::Union(_)) {
        // A declared PHP array reads back as one boxed value, so neither concrete branch above
        // matches even though the element is a managed cell just the same. Leasing it here is
        // what puts the cell in the call's unwind ledger: without that, a later argument whose
        // evaluation throws left the cell unreleased.
        return Some(managed_element_ref_cell_arg(
            ctx, array_name, array.span, element_index, param_ty, arg.span,
        ));
    }
    let PhpType::Array(elem_ty) = local_ty else {
        return None;
    };
    if elem_ty.codegen_repr() == PhpType::Mixed {
        return Some(managed_element_ref_cell_arg(
            ctx, array_name, array.span, element_index, param_ty, arg.span,
        ));
    }
    if param_ty.codegen_repr() == PhpType::Mixed && elem_ty.codegen_repr() != PhpType::Mixed {
        // The callee replaces a Mixed pointer through this element's actual slot, not a
        // detached temporary. Widen the outer array's slots before exposing that address.
        // Retaining the borrowed source lets the consuming conversion separate COW aliases.
        let parent = ctx.load_local(array_name, Some(array.span));
        let owned = crate::ir_lower::ownership::acquire_if_refcounted(ctx, parent, Some(arg.span));
        let boxed_parent_ty = PhpType::Array(Box::new(PhpType::Mixed));
        let converted = ctx.emit_value(
            Op::ArrayToMixed,
            vec![owned.value],
            None,
            boxed_parent_ty.clone(),
            Op::ArrayToMixed.default_effects(),
            Some(arg.span),
        );
        ctx.store_call_argument_local(
            array_name, converted, boxed_parent_ty, Some(arg.span),
        );
        // The parent now stores boxed slots, so this element is a managed cell like any other
        // `array<mixed>` element. Handing out a bare interior address instead left the FIRST of
        // two aliases of one element pointing at a slot the second argument then replaced with a
        // reference cell, so the callee read that cell pointer as the element's value.
        return Some(managed_element_ref_cell_arg(
            ctx, array_name, array.span, element_index, param_ty, arg.span,
        ));
    }
    let array_value = ctx.load_local(array_name, Some(array.span));
    let element_index = lower_expr(ctx, element_index);
    let element_index = coerce_to_int_at_span(ctx, element_index, Some(arg.span));
    let value = ctx
        .builder
        .emit_with_effects(
            Op::ArrayElemAddr,
            vec![array_value.value, element_index.value],
            None,
            IrType::I64,
            PhpType::Pointer(None),
            Ownership::NonHeap,
            Op::ArrayElemAddr.default_effects(),
            Some(arg.span),
        )
        .expect("array_elem_addr produces a value");
    Some(value)
}

/// Binds a local container's element as a leased managed reference cell for a by-reference call.
///
/// The key is evaluated before the container is fetched, as PHP orders a write: a key expression
/// that grows the container would otherwise leave a stale pointer to bind into. The cell op
/// copies a string key into the container, so an owned key temporary (`$m[next_key()]`) is
/// released here -- it leaked one string per call.
fn managed_element_ref_cell_arg(
    ctx: &mut LoweringContext<'_, '_>,
    array_name: &str,
    array_span: Span,
    element_index: &Expr,
    param_ty: &PhpType,
    arg_span: Span,
) -> crate::ir::ValueId {
    let element_index = lower_expr(ctx, element_index);
    let container = ctx.load_local(array_name, Some(array_span));
    let cell = ctx.emit_value(
        Op::LoadArrayElemRefCell,
        vec![container.value, element_index.value],
        None,
        PhpType::Pointer(None),
        Op::LoadArrayElemRefCell.default_effects(),
        Some(arg_span),
    );
    crate::ir_lower::stmt::release_persisted_string_operand(ctx, element_index, arg_span);
    let leased = lease_managed_call_argument_ref_cell(ctx, cell, arg_span);
    if matches!(param_ty.codegen_repr(), PhpType::Mixed | PhpType::TaggedScalar) {
        return leased.value;
    }
    // The cell's payload is a boxed Mixed, and a typed parameter writes a raw value: `int &$p`
    // stored 7 over the box pointer, and the next read of the element jumped through it.
    ctx.emit_value(
        Op::RefCellMixedPayload,
        vec![leased.value],
        None,
        PhpType::Pointer(None),
        Op::RefCellMixedPayload.default_effects(),
        Some(arg_span),
    )
    .value
}

/// Returns true when a local array's concrete slots differ from a generic array parameter.
///
/// Callers must additionally establish that the parameter is source-declared. Internal
/// operations have typed mutation strategies and must retain the concrete representation their
/// backend selected rather than inheriting this declared-parameter normalization.
pub(super) fn by_ref_array_arg_needs_mixed_storage(
    ctx: &LoweringContext<'_, '_>,
    name: &str,
    param_ty: &PhpType,
) -> bool {
    let PhpType::Array(param_elem) = param_ty.codegen_repr() else {
        return false;
    };
    if param_elem.codegen_repr() != PhpType::Mixed {
        return false;
    }
    let PhpType::Array(local_elem) = ctx.local_type(name).codegen_repr() else {
        return false;
    };
    local_elem.codegen_repr() != PhpType::Mixed
}

/// Lowers positional call arguments with omitted optional defaults and variadic tail packing.
pub(super) fn lower_args_with_signature(
    ctx: &mut LoweringContext<'_, '_>,
    sig: Option<&FunctionSig>,
    args: &[Expr],
) -> Vec<crate::ir::ValueId> {
    lower_args_with_signature_options(ctx, sig, args, false, false)
}

/// Lowers a USER callable's arguments, packing spreads that land in its variadic tail into the
/// tail array (`f($fixed, $extra, ...$rest)`).
///
/// Builtins keep [`lower_args_with_signature`]: their registry runtime signatures take the source
/// arguments one operand each and expand a spread themselves (`array_merge_recursive([], ...$r)`).
pub(super) fn lower_user_args_with_signature(
    ctx: &mut LoweringContext<'_, '_>,
    sig: Option<&FunctionSig>,
    args: &[Expr],
) -> Vec<crate::ir::ValueId> {
    lower_args_with_signature_options_for_capture(ctx, sig, args, false, false, None, true)
}

/// Lowers arguments while preserving omission of trailing default-only parameter slots.
pub(super) fn lower_args_with_signature_trimming_trailing_defaults(
    ctx: &mut LoweringContext<'_, '_>,
    sig: Option<&FunctionSig>,
    args: &[Expr],
) -> Vec<crate::ir::ValueId> {
    lower_args_with_signature_options(ctx, sig, args, true, false)
}

/// Applies shared argument planning with optional elision of trailing defaults.
pub(super) fn lower_args_with_signature_options(
    ctx: &mut LoweringContext<'_, '_>,
    sig: Option<&FunctionSig>,
    args: &[Expr],
    trim_trailing_defaults: bool,
    capture_values: bool,
) -> Vec<crate::ir::ValueId> {
    lower_args_with_signature_options_for_capture(
        ctx, sig, args, trim_trailing_defaults, capture_values, None, false,
    )
}

/// Promotes one runtime-parser output when its argument is evaluated in source order.
///
/// A signature that carries only the count-only hidden argc (no variadic) receives the static
/// number of arguments the call passes after its regular operands, or `-1` (unknown) when a
/// spread or a named argument makes the count dynamic.
pub(super) fn lower_args_with_signature_options_for_capture(
    ctx: &mut LoweringContext<'_, '_>,
    sig: Option<&FunctionSig>,
    args: &[Expr],
    trim_trailing_defaults: bool,
    capture_values: bool,
    capture_output_index: Option<(usize, PhpType)>,
    pack_tail_spreads: bool,
) -> Vec<crate::ir::ValueId> {
    let mut operands = lower_args_with_signature_planned(
        ctx, sig, args, trim_trailing_defaults, capture_values, capture_output_index,
        pack_tail_spreads,
    );
    if let Some(sig) = sig {
        // A planner that already filled every declared slot (named arguments, run-time spreads)
        // spliced the argc parameter's own default, the unknown count.
        if crate::func_args::sig_carries_count_only_argc(sig)
            && !trim_trailing_defaults
            && operands.len() < sig.params.len()
        {
            let dynamic = args.iter().any(is_spread_arg)
                || crate::types::call_args::has_named_args(args);
            let count = if dynamic { -1 } else { args.len() as i64 };
            operands.push(emit_i64_at_span(ctx, count, crate::span::Span::dummy()).value);
        }
    }
    operands
}

/// Plans the regular operands of a call; the count-only argc is appended by the caller.
fn lower_args_with_signature_planned(
    ctx: &mut LoweringContext<'_, '_>,
    sig: Option<&FunctionSig>,
    args: &[Expr],
    trim_trailing_defaults: bool,
    capture_values: bool,
    capture_output_index: Option<(usize, PhpType)>,
    pack_tail_spreads: bool,
) -> Vec<crate::ir::ValueId> {
    let unrecorded_sources = std::mem::take(&mut ctx.scalar_guards_unrecorded);
    let Some(sig) = sig else {
        return lower_args(ctx, args);
    };
    let literal_bound = rewrite_literal_param_bindings(sig, args);
    let args = literal_bound.as_deref().unwrap_or(args);
    // A sorted list stored as an int-keyed hash unpacks its values, as the packed list did.
    let spread_bound = super::int_keyed_hash_adapters::spread_values_for_signature(ctx, sig, args);
    let args = spread_bound.as_deref().unwrap_or(args);
    let traversable_bound = materialize_traversable_spreads(ctx, args);
    let args = traversable_bound.as_deref().unwrap_or(args);
    if crate::func_args::sig_collects_surplus_args(sig) {
        if let Some(operands) = dynamic_spreads::lower_boxed_spread_args(ctx, sig, args, "", false) {
            return operands;
        }
    }
    if crate::types::call_args::has_named_args(args) {
        begin_deferred_object_param_checks(ctx);
        let operands = lower_named_args_with_signature_options(
            ctx, sig, args, trim_trailing_defaults, capture_values, capture_output_index,
        );
        let object_checks = finish_deferred_object_param_checks(ctx);
        let sources = vec![super::scalar_param_guards::GuardSource::Unrecorded; operands.len()];
        return coerce_operands_to_params_with_checks(
            ctx, sig, operands, Some(&sources), false, &object_checks,
        );
    }
    if let Some(operands) = lower_positional_spread_args_with_signature(
        ctx, sig, args, None, capture_values, capture_output_index.as_ref(), unrecorded_sources,
    ) {
        return operands;
    }
    let static_spread_args = if has_static_call_spread_args(args) {
        Some(expand_static_call_spread_args(args))
    } else {
        None
    };
    let args = static_spread_args.as_deref().unwrap_or(args);
    if let Some(operands) = lower_assoc_spread_only_args(ctx, sig, args) {
        let sources = vec![super::scalar_param_guards::GuardSource::Unrecorded; operands.len()];
        return coerce_operands_to_params_guarded(ctx, sig, operands, Some(&sources), false);
    }
    let regular_param_count = crate::types::call_args::regular_param_count(sig);
    // Spreads that all land in the variadic tail, after every regular parameter has a plain
    // argument, are packed into the tail array below; any other spread keeps the generic path.
    let spreads_only_in_variadic_tail = pack_tail_spreads
        && sig.variadic.is_some()
        && args.len() > regular_param_count
        && args
            .iter()
            .enumerate()
            .all(|(index, arg)| !is_spread_arg(arg) || index >= regular_param_count);
    if args.iter().any(is_spread_arg) && !spreads_only_in_variadic_tail {
        if capture_values {
            return args.iter().enumerate().map(|(index, arg)| {
                if is_spread_arg(arg) {
                    let lowered = lower_expr(ctx, arg);
                    capture_call_argument_value(ctx, lowered, index, arg.span).value
                } else {
                    lower_arg_with_signature_options(ctx, sig, index, arg, true)
                }
            }).collect();
        }
        return lower_runtime_spread_args(ctx, sig, args, unrecorded_sources);
    }
    let fixed_arg_count = if sig.variadic.is_some() {
        args.len().min(regular_param_count)
    } else {
        args.len()
    };
    // Statically expanded spread elements have no checker record of their own.
    let expanded_spread = static_spread_args.is_some();
    let guard_sources = (0..regular_param_count)
        .map(|index| match args.get(index) {
            Some(_) if expanded_spread || unrecorded_sources => super::scalar_param_guards::GuardSource::Unrecorded,
            Some(arg) => super::scalar_param_guards::GuardSource::Recorded(arg.span),
            None => super::scalar_param_guards::GuardSource::Skip,
        })
        .collect::<Vec<_>>();
    // Check scalar parameters after every argument was evaluated, as PHP does at the callee.
    // Class-like parameter checks are deferred to the same ordered pass
    // (`DeferredObjectParamChecks`).
    let previous_deferral = ctx.scalar_guard_deferral;
    if !capture_values {
        ctx.scalar_guard_deferral = Some((ctx.expression_depth, expanded_spread || unrecorded_sources));
    }
    begin_deferred_object_param_checks(ctx);
    let operands = lower_positional_operands(
        ctx, sig, args, trim_trailing_defaults, capture_values, capture_output_index,
        regular_param_count, fixed_arg_count,
    );
    ctx.scalar_guard_deferral = previous_deferral;
    let object_checks = finish_deferred_object_param_checks(ctx);
    let sources = (!capture_values).then_some(guard_sources.as_slice());
    let mut operands = coerce_operands_to_params_with_checks(
        ctx, sig, operands, sources, true, &object_checks,
    );
    // PHP binds the supplied parameters before it evaluates an omitted default, so a refused
    // argument throws `TypeError` before a throwing default (`int $n = 1 % 0`) runs.
    if !trim_trailing_defaults && fixed_arg_count < regular_param_count {
        let throwing_default = sig.defaults.iter().take(regular_param_count).skip(fixed_arg_count)
            .flatten().any(|default| !default_is_inert(default));
        if !capture_values && throwing_default {
            // The checks leave what they converted (a `mixed`-to-string cast) unrooted: claim
            // it as an owned string so the root releases it if the default throws.
            for index in 0..operands.len() {
                if sig.ref_params.get(index).copied().unwrap_or(false) {
                    continue;
                }
                let claimed = super::call_operand_owners::claim_owned_string_operand(
                    ctx, operands[index], Span::dummy(),
                );
                let lowered = lowered_value_from_id(ctx, claimed);
                operands[index] =
                    root_evaluated_call_argument(ctx, lowered, Span::dummy()).value;
            }
        }
        lower_omitted_defaults_and_tail(
            ctx, sig, args, &mut operands, regular_param_count, fixed_arg_count, capture_values,
        );
        // A default still gets the storage normalization (a packed `[]` bound to a hash).
        let defaults_end = operands.len().min(regular_param_count);
        if (fixed_arg_count..defaults_end)
            .any(|index| operand_needs_param_coercion(ctx, sig, &operands, index))
        {
            operands = coerce_operands_to_params(ctx, sig, operands);
        }
    }
    operands
}

/// Returns whether evaluating a default cannot throw: a literal, a `::class` name or a magic
/// constant, their negation, or an array of those. A constant read is not inert: a deprecated
/// one (`MT_RAND_PHP`) raises `E_DEPRECATED`, which a user error handler can turn into an
/// exception, and anything else (an operator such as `1 % 0`, a `new`) may throw, so what the
/// call already holds is rooted first.
pub(super) fn default_is_inert(default: &Expr) -> bool {
    match &default.kind {
        ExprKind::StringLiteral(_) | ExprKind::IntLiteral(_) | ExprKind::FloatLiteral(_)
        | ExprKind::BoolLiteral(_) | ExprKind::Null | ExprKind::ClassConstant { .. }
        | ExprKind::MagicConstant(_) => true,
        ExprKind::Negate(value) | ExprKind::Not(value) => default_is_inert(value),
        ExprKind::ArrayLiteral(values) => values.iter().all(default_is_inert),
        ExprKind::ArrayLiteralAssoc(entries) => entries.iter()
            .all(|(key, value)| default_is_inert(key) && default_is_inert(value)),
        _ => false,
    }
}

/// Returns whether an omitted parameter's default can throw when it is evaluated.
fn omitted_default_can_throw(sig: &FunctionSig, fixed_arg_count: usize, regular_param_count: usize) -> bool {
    sig.defaults.iter().take(regular_param_count).skip(fixed_arg_count)
        .flatten().any(crate::types::deferred_defaults::contains_deferred_error)
}

/// Appends the omitted parameters' defaults and the (empty) variadic tail of a positional call.
fn lower_omitted_defaults_and_tail(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    args: &[Expr],
    operands: &mut Vec<crate::ir::ValueId>,
    regular_param_count: usize,
    fixed_arg_count: usize,
    capture_values: bool,
) {
    for idx in fixed_arg_count..regular_param_count {
        let Some(Some(default)) = sig.defaults.get(idx) else {
            break;
        };
        let value = lower_arg_with_signature(ctx, sig, idx, default);
        // A later default can still throw (`array $l = [], int $n = 1 % 0`): root this one.
        let later_throws = sig.defaults.iter().take(regular_param_count).skip(idx + 1)
            .flatten().any(|later| !default_is_inert(later));
        let value = if later_throws && !capture_values && !sig.ref_params.get(idx).copied().unwrap_or(false) {
            let lowered = lowered_value_from_id(ctx, value);
            root_evaluated_call_argument(ctx, lowered, default.span).value
        } else {
            value
        };
        operands.push(value);
    }
    if sig.variadic.is_some() {
        let tail = if args.len() > regular_param_count {
            &args[regular_param_count..]
        } else {
            &[]
        };
        if crate::func_args::sig_has_hidden_argc_param(sig) {
            operands.push(emit_i64_at_span(ctx, args.len() as i64, crate::span::Span::dummy()).value);
        }
        operands.push(lower_variadic_tail_array(ctx, sig, tail, args.len()).value);
    }
}

/// Lowers fixed positional arguments in source order, then the variadic tail.
///
/// When a parameter is omitted, only the supplied arguments are returned: the caller checks
/// them and then appends the defaults and the (empty) tail.
#[allow(clippy::too_many_arguments)]
fn lower_positional_operands(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    args: &[Expr],
    trim_trailing_defaults: bool,
    capture_values: bool,
    capture_output_index: Option<(usize, PhpType)>,
    regular_param_count: usize,
    fixed_arg_count: usize,
) -> Vec<crate::ir::ValueId> {
    if sig.variadic.is_none() && fixed_arg_count >= regular_param_count {
        let mut deferred = vec![false; args.len()];
        let mut operands: Vec<crate::ir::ValueId> = Vec::with_capacity(args.len());
        for (index, arg) in args.iter().enumerate() {
            let previous = capture_output_index.as_ref().filter(|(output, _)| *output == index)
                .and_then(|(_, ty)| if capture_values {
                    promote_captured_reference_argument(ctx, arg); None
                } else { prepare_captured_output_argument(ctx, arg, ty) });
            let later_run_code = !capture_values
                && index + 1 < args.len()
                && !arguments_run_no_code(&args[index + 1..]);
            // Bindings run in parameter order: once one is deferred, every later one follows it.
            // The frame php raises a binding error from lists every argument: with more than one,
            // each is bound once all of them are evaluated.
            let defer_wanted = !capture_values && args.len() > 1;
            let (value, was_deferred) = if defer_wanted && previous.is_none() {
                lower_arg_deferring_binding(ctx, sig, index, arg, later_run_code)
            } else {
                (lower_arg_with_signature_options(ctx, sig, index, arg, capture_values), false)
            };
            deferred[index] = was_deferred;
            if let Some((name, ty)) = previous { ctx.set_local_logical_type(&name, ty); }
            operands.push(if was_deferred {
                value
            } else if later_run_code {
                root_prior_argument_preserving_reference_place(ctx, sig, index, arg, value)
            } else {
                value
            });
        }
        bind_deferred_arguments(ctx, sig, args, &mut operands, &deferred);
        return operands;
    }
    let mut deferred = vec![false; fixed_arg_count];
    let mut operands: Vec<crate::ir::ValueId> = Vec::with_capacity(fixed_arg_count);
    for (index, arg) in args[..fixed_arg_count].iter().enumerate() {
        let previous = capture_output_index.as_ref().filter(|(output, _)| *output == index)
            .and_then(|(_, ty)| if capture_values {
                promote_captured_reference_argument(ctx, arg); None
            } else { prepare_captured_output_argument(ctx, arg, ty) });
        // Omitted defaults execute after every caller expression, including the last one.
        let deferred_default = !trim_trailing_defaults
            && omitted_default_can_throw(sig, fixed_arg_count, regular_param_count);
        let later_args_run_code = index + 1 < args.len() && !arguments_run_no_code(&args[index + 1..]);
        let defer_wanted = !capture_values && args.len() > 1;
        let (value, was_deferred) = if defer_wanted && previous.is_none() {
            lower_arg_deferring_binding(ctx, sig, index, arg, later_args_run_code || deferred_default)
        } else {
            (lower_arg_with_signature_options(ctx, sig, index, arg, capture_values), false)
        };
        deferred[index] = was_deferred;
        if let Some((name, ty)) = previous { ctx.set_local_logical_type(&name, ty); }
        operands.push(if was_deferred {
            value
        } else if !capture_values && (later_args_run_code || deferred_default) {
            root_prior_argument_preserving_reference_place(ctx, sig, index, arg, value)
        } else {
            value
        });
    }
    // Omitted defaults (and the then empty variadic tail) are lowered by the caller once the
    // supplied parameters were checked: PHP binds those first.
    if !trim_trailing_defaults && fixed_arg_count < regular_param_count {
        bind_deferred_arguments(ctx, sig, args, &mut operands, &deferred);
        return operands;
    }
    if sig.variadic.is_some() {
        let tail = if args.len() > regular_param_count {
            &args[regular_param_count..]
        } else {
            &[]
        };
        if crate::func_args::sig_has_hidden_argc_param(sig) {
            operands.push(emit_i64_at_span(ctx, args.len() as i64, crate::span::Span::dummy()).value);
        }
        let tail_array = lower_variadic_tail_array(ctx, sig, tail, args.len());
        // A deferred binding refusal throws between this array's creation and the call that
        // would take it: root the fresh array first so the unwinder releases it.
        let tail_array = if !capture_values && deferred.iter().any(|was_deferred| *was_deferred) {
            root_evaluated_call_argument(ctx, tail_array, Span::dummy())
        } else {
            tail_array
        };
        operands.push(tail_array.value);
    }
    bind_deferred_arguments(ctx, sig, args, &mut operands, &deferred);
    operands
}

/// Returns the declaring class and declared type of `property` on `class_name`.
///
/// Untyped properties accept every PHP value regardless of the storage type elephc inferred
/// from their default, so only a declared slot may be re-validated after a by-reference call.
/// The declaring class is what PHP names in the reference-held diagnostic, which can be a
/// parent of the receiver's static class.
fn declared_property_type(
    ctx: &LoweringContext<'_, '_>,
    class_name: &str,
    property: &str,
) -> Option<(String, PhpType)> {
    let class_name = class_name.trim_start_matches('\\');
    let info = ctx.classes.get(class_name)?;
    let index = info.visible_property_index(property)?;
    if !info.property_slot_is_declared(index, property) {
        return None;
    }
    let (_, (_, ty)) = info.visible_property(property)?;
    let declaring = info
        .property_declaring_classes
        .get(property)
        .cloned()
        .unwrap_or_else(|| class_name.to_string());
    Some((declaring, ty.clone()))
}

/// Resolves the statically known receiver class for a property argument.
///
/// Mirrors the checker's `single_object_class_name`: a nullable property or parameter narrows
/// to its object member, and a nested property read is resolved through the declaring class's
/// visible property type. Shapes the checker would not accept (calls, array elements) answer
/// `None` here as well.
fn receiver_class_name(ctx: &LoweringContext<'_, '_>, object: &Expr) -> Option<String> {
    let ty = match &object.kind {
        ExprKind::Variable(name) => ctx.local_type(name),
        ExprKind::This => ctx
            .current_class
            .as_ref()
            .map(|class| PhpType::Object(class.clone()))
            .unwrap_or(PhpType::Mixed),
        ExprKind::PropertyAccess { object: parent, property } => {
            let parent_class = receiver_class_name(ctx, parent)?;
            let info = ctx.classes.get(parent_class.trim_start_matches('\\'))?;
            info.visible_property(property)?.1.1.clone()
        }
        _ => infer_expr_type_syntactic(object),
    };
    crate::types::checker::single_object_class_name(&ty)
}

/// Records one property by-reference type check for the enclosing call's boundary pass.
///
/// Returns false when the argument is lowered outside an argument-evaluation scope; the
/// caller then emits the same check immediately.
fn defer_property_type_guard(
    ctx: &mut LoweringContext<'_, '_>,
    guard: crate::ir_lower::context::PendingPropertyTypeGuard,
) -> bool {
    let Some(scope) = ctx.call_argument_evaluation_scopes.last_mut() else {
        return false;
    };
    scope.pending_property_type_guards.push(guard);
    true
}

/// Emits one property by-reference type check after the complete argument list evaluated.
///
/// A conditional check branches to the call-site `TypeError` when the current value does not
/// satisfy the parameter; its accepted branch retires the raw temporary. An unconditional
/// check raises the statically known diagnostic and leaves the following call unreachable.
pub(super) fn emit_property_type_guard(
    ctx: &mut LoweringContext<'_, '_>,
    guard: &crate::ir_lower::context::PendingPropertyTypeGuard,
) {
    if let (Some(place), Some(temp)) = (guard.place.as_ref(), guard.temp.as_ref()) {
        let read = lower_expr(ctx, place);
        store_value_into_temp(
            ctx,
            temp,
            PhpType::Mixed,
            read,
            guard.span,
        );
        let temp_expr = Expr::new(ExprKind::Variable(temp.clone()), guard.span);
        let accepted = if guard.coerces_weakly && !crate::source::current_strict_types() {
            super::enum_argument_guards::accepts_type(&guard.expected, &temp_expr, guard.span)
        } else {
            crate::types::param_binding::runtime_reference_param_acceptance(
                &guard.expected,
                &temp_expr,
            )
        };
        let Some(accepted) = accepted else {
            let null = ctx.emit_value(
                Op::ConstNull,
                Vec::new(),
                None,
                PhpType::Void,
                Op::ConstNull.default_effects(),
                Some(guard.span),
            );
            ctx.unset_local(temp, null, Some(guard.span));
            return;
        };
        let condition = lower_expr(ctx, &accepted).value;
        let ok = ctx
            .builder
            .create_named_block("ref_property.type.ok", Vec::new());
        let bad = ctx
            .builder
            .create_named_block("ref_property.type.bad", Vec::new());
        ctx.builder.terminate(Terminator::CondBr {
            cond: condition,
            then_target: ok,
            then_args: Vec::new(),
            else_target: bad,
            else_args: Vec::new(),
        });
        ctx.builder.position_at_end(bad);
        let value_type = super::enum_argument_guards::runtime_type(
            &temp_expr,
            &guard.expected,
            guard.span,
        );
        let given_value = super::enum_argument_guards::concat(
            value_type,
            Expr::new(ExprKind::StringLiteral(" given".to_string()), guard.span),
            guard.span,
        );
        let message = super::enum_argument_guards::concat(
            Expr::new(ExprKind::StringLiteral(guard.prefix.clone()), guard.span),
            given_value,
            guard.span,
        );
        super::enum_argument_guards::throw_message(ctx, "TypeError", message, guard.span);
        ctx.builder.position_at_end(ok);
        // Convert into the callee's temporary only after the current value passed the
        // check: an array or object rejected by `string &$slot` must raise the argument
        // TypeError, never run an array-to-string warning or `__toString()` first.
        if let (Some(callee_temp), Some(callee_ty)) =
            (guard.callee_temp.as_ref(), guard.callee_temp_ty.as_ref())
        {
            let snapshot = ctx.load_local(temp, Some(guard.span));
            let snapshot = if callee_ty.codegen_repr() == PhpType::Bool {
                super::unary_logic::lower_truthy_bool(ctx, snapshot, Some(guard.span))
            } else {
                super::merge_temps::coerce_value_for_temp(
                    ctx,
                    snapshot,
                    callee_ty,
                    guard.span,
                )
            };
            ctx.store_local(callee_temp, snapshot, callee_ty.clone(), Some(guard.span));
        }
        let null = ctx.emit_value(
            Op::ConstNull,
            Vec::new(),
            None,
            PhpType::Void,
            Op::ConstNull.default_effects(),
            Some(guard.span),
        );
        ctx.unset_local(temp, null, Some(guard.span));
        return;
    }
    if let Some(message) = &guard.unconditional_message {
        let data = ctx.intern_string(message);
        ctx.emit_void(
            Op::ReferenceArgumentTypeError,
            Vec::new(),
            Some(Immediate::Data(data)),
            Op::ReferenceArgumentTypeError.default_effects(),
            Some(guard.span),
        );
    }
}

/// Returns whether a by-reference property argument uses the boxed temporary read/write-back
/// path instead of binding the property's own reference cell.
///
/// Declared properties, `mixed`/union storage, and an untyped property with a recorded
/// call-boundary type guard all need that temporary; an untyped property without a guard keeps
/// its ordinary storage path.
pub(super) fn property_argument_is_declared(ctx: &LoweringContext<'_, '_>, arg: &Expr) -> bool {
    let ExprKind::PropertyAccess { object, property } = &arg.kind else {
        return false;
    };
    // An untyped property with a recorded call-boundary guard needs the same temporary
    // read/write-back path: its storage can be retyped by the coercion or by the callee.
    if matches!(
        ctx.throw_access_site(arg.span).map(|info| &info.kind),
        Some(crate::types::ThrowAccessKind::ReferenceArgumentType { .. })
    ) {
        return true;
    }
    let Some(class) = receiver_class_name(ctx, object) else {
        return false;
    };
    ctx.classes
        .get(class.trim_start_matches('\\'))
        .is_some_and(|info| {
            info.visible_property_is_declared(property)
                || info.visible_property(property).is_some_and(|(_, (_, ty))| {
                    matches!(ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_))
                })
        })
}

/// Lowers a call whose runtime spread the callee binds itself, then checks and converts the
/// positional arguments written before the first spread.
///
/// PHP evaluates every argument, the spread included, before the callee checks any parameter,
/// so the prefix is checked (in parameter order, like any other call) only after the spread
/// source was evaluated. Without this the prefix reached a declared scalar parameter unchecked:
/// `$o->m($null, ...side())` bound `null` as `""` instead of throwing `TypeError`.
fn lower_runtime_spread_args(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    args: &[Expr],
    unrecorded_sources: bool,
) -> Vec<crate::ir::ValueId> {
    let mut operands = lower_args(ctx, args);
    let prefix_len = args
        .iter()
        .take_while(|arg| !is_spread_arg(arg) && !matches!(arg.kind, ExprKind::NamedArg { .. }))
        .count()
        .min(crate::types::call_args::regular_param_count(sig))
        .min(operands.len());
    if prefix_len == 0 {
        return operands;
    }
    // The prefix check can throw: publish the spread operands first, or a freshly built
    // spread array (the last argument, which argument evaluation never roots) leaks.
    let rest = operands
        .split_off(prefix_len)
        .into_iter()
        .map(|operand| {
            let lowered = lowered_value_from_id(ctx, operand);
            root_evaluated_call_argument(ctx, lowered, Span::dummy()).value
        })
        .collect::<Vec<_>>();
    // A call through a callable alias has no checker record: check the prefix from its values.
    let sources = args[..prefix_len]
        .iter()
        .map(|arg| if unrecorded_sources {
            super::scalar_param_guards::GuardSource::Unrecorded
        } else {
            super::scalar_param_guards::GuardSource::Recorded(arg.span)
        })
        .collect::<Vec<_>>();
    let mut operands = coerce_operands_to_params_guarded(ctx, sig, operands, Some(&sources), false);
    operands.extend(rest);
    operands
}

/// Returns whether two class names name the same class or one descends from the other.
///
/// PHP has single inheritance, so two unrelated classes can never describe one value. An interface
/// on either side answers true: a class may implement any number of them, so relatedness cannot be
/// ruled out and the union stays ambiguous (which turns the caller's guard selection away).
fn nominal_boundary_classes_are_related(
    ctx: &LoweringContext<'_, '_>,
    candidate: &str,
    source: &str,
) -> bool {
    if candidate.eq_ignore_ascii_case(source) {
        return true;
    }
    if !ctx.classes.contains_key(candidate) || !ctx.classes.contains_key(source) {
        return true;
    }
    class_descends_from(ctx, candidate, source) || class_descends_from(ctx, source, candidate)
}

/// Walks the parent chain of `class_name` looking for `ancestor`.
fn class_descends_from(ctx: &LoweringContext<'_, '_>, class_name: &str, ancestor: &str) -> bool {
    let mut current = Some(class_name.to_string());
    while let Some(name) = current {
        if name.eq_ignore_ascii_case(ancestor) {
            return true;
        }
        current = ctx
            .classes
            .get(name.as_str())
            .and_then(|class_info| class_info.parent.clone());
    }
    false
}

/// The callee's declaration span the checker recorded for this argument's binding, if any.
fn argument_declaration_span(ctx: &LoweringContext<'_, '_>, arg: &Expr) -> Option<Span> {
    argument_declaration_span_at(ctx, arg.span)
}

/// [`argument_declaration_span`] for a caller that holds the argument's span, not its node.
pub(super) fn argument_declaration_span_at(ctx: &LoweringContext<'_, '_>, span: Span) -> Option<Span> {
    match ctx
        .throw_access_sites
        .get(&(ctx.loop_storage_scope.clone(), span))
        .map(|info| &info.kind)
    {
        Some(crate::types::ThrowAccessKind::CallArgumentDeclaration { decl }) => Some(*decl),
        _ => None,
    }
}
