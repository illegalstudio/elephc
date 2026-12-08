//! Purpose:
//! Lazy isset and empty lowering for magic-property semantics.
//!
//! Called from:
//! - `crate::ir_lower::expr`.
//!
//! Key details:
//! - Preserves source-order evaluation, EIR typing, effects, and ownership contracts.

use super::*;

/// Lowers `isset()` as a lazy language construct instead of an eager builtin call.
pub(super) fn lower_lazy_isset(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    if php_symbol_key(name.trim_start_matches('\\')) != "isset" {
        return None;
    }
    if crate::types::call_args::has_named_args(args) || args.iter().any(is_spread_arg) {
        return None;
    }
    if args.is_empty() {
        return Some(lower_bool_literal(ctx, false, expr));
    }

    let temp_name = ctx.declare_hidden_temp(PhpType::Bool);
    let false_block = ctx.builder.create_named_block("isset.lazy_false", Vec::new());
    let merge = ctx.builder.create_named_block("isset.lazy_merge", Vec::new());
    for (idx, arg) in args.iter().enumerate() {
        ctx.begin_quiet_undefined_reads(arg);
        let checked = lower_lazy_isset_operand(ctx, arg).unwrap_or_else(|| {
            // `isset()` never emits undefined-offset warnings, so eager array
            // operands must be lowered with the silent read variants.
            let value = if let ExprKind::ArrayAccess { array, index } = &arg.kind {
                lower_array_access_with_missing_warning(ctx, array, index, arg, false)
            } else {
                // Nor an undefined-variable warning: `isset($x)` is the construct for asking
                // whether `$x` was ever assigned, and PHP answers `false` in silence.
                lower_null_probe_chain(ctx, arg)
            };
            emit_builtin_call_value(ctx, name, vec![value.value], PhpType::Int, arg.span, None)
        });
        ctx.end_quiet_undefined_reads();
        let then_target = if idx + 1 == args.len() {
            ctx.builder.create_named_block("isset.lazy_true", Vec::new())
        } else {
            ctx.builder.create_named_block("isset.lazy_next", Vec::new())
        };
        ctx.builder.terminate(Terminator::CondBr {
            cond: checked.value,
            then_target,
            then_args: Vec::new(),
            else_target: false_block,
            else_args: Vec::new(),
        });
        ctx.builder.position_at_end(then_target);
    }

    let true_value = lower_bool_literal(ctx, true, expr);
    store_value_into_temp(ctx, &temp_name, PhpType::Bool, true_value, expr.span);
    branch_to(ctx, merge);

    ctx.builder.position_at_end(false_block);
    let false_value = lower_bool_literal(ctx, false, expr);
    store_value_into_temp(ctx, &temp_name, PhpType::Bool, false_value, expr.span);
    branch_to(ctx, merge);

    ctx.builder.position_at_end(merge);
    Some(take_owned_temp(ctx, &temp_name, expr.span))
}

/// Lowers a single `isset()` operand that has special lazy PHP semantics.
pub(super) fn lower_lazy_isset_operand(
    ctx: &mut LoweringContext<'_, '_>,
    arg: &Expr,
) -> Option<LoweredValue> {
    match &arg.kind {
        ExprKind::ArrayAccess { array, index } => {
            if array_access_expr_satisfies_array_access(ctx, array) {
                if matches!(array.kind, ExprKind::Variable(_)) {
                    let (key, key_temp) = evaluate_once(ctx, index, arg);
                    let owner = key_temp.as_ref().filter(|name|
                        Ownership::php_type_needs_lifetime_tracking(&ctx.local_type(name)))
                        .map(|name| ctx.local_slots[name]);
                    if let Some(slot) = owner { register_owned_call_operand(ctx, slot, arg.span); }
                    let value = if array_access_expr_satisfies_array_access(ctx, array) {
                        let ty = array_cast_source::array_cast_source_type_for_ir(ctx, array);
                        let object = lower_expr(ctx, array);
                        native_dimension_probes::lower(ctx, object, &ty, &key,
                            elephc_builtin_contract::ObjectDimension::Isset, arg)
                    } else { lower_native_isset_offset_probe(ctx, array, &key, arg) };
                    if let Some(slot) = owner { unregister_owned_call_operand(ctx, slot, arg.span); }
                    release_evaluated_once(ctx, key_temp, arg.span);
                    return Some(value);
                }
                let ty = array_cast_source::array_cast_source_type_for_ir(ctx, array);
                let object = lower_expr(ctx, array);
                return Some(native_dimension_probes::lower(ctx, object, &ty, index,
                    elephc_builtin_contract::ObjectDimension::Isset, arg));
            }
            if !array_access_expr_supports_native_isset_probe(ctx, array) {
                return native_xml_empty::lower(ctx, "isset", arg, arg);
            }
            Some(lower_native_isset_offset_probe(ctx, array, index, arg))
        }
        ExprKind::PropertyAccess { object, property }
        | ExprKind::NullsafePropertyAccess { object, property } => {
            if let Some(value) = lower_lazy_property_isset_operand(ctx, object, property, arg) {
                return Some(value);
            }
            // A receiver whose class is unknown until run time has no `property_isset_action`
            // answer, so the eager fallback would take the RAISING value-read arm of the Mixed
            // declared-slot ladder. php answers `false` for a property this scope may not reach.
            if !property_probe_needs_runtime_name_form(ctx, object) {
                return None;
            }
            let object = lower_expr(ctx, object);
            let probed = lower_property_isset_probe_from_value(ctx, object, property, arg);
            Some(probe_value_is_set(ctx, probed, arg))
        }
        ExprKind::DynamicPropertyAccess { object, property } => {
            // `isset($o->{$k})` must not raise for a name php refuses, and must not warn for one
            // it has never created, so the read carries php's probe fetch mode.
            let probed =
                lower_dynamic_property_fetch(ctx, object, property, PropertyFetchMode::Isset, arg);
            Some(probe_value_is_set(ctx, probed, arg))
        }
        // `$o?->{$k}` is a nullsafe CHAIN, so its short-circuit belongs to the chain lowering.
        // Passing the silent-probe flag is what carries the fetch mode down to the segment.
        ExprKind::NullsafeDynamicPropertyAccess { .. } => {
            let probed = nullsafe_chain::lower_with_missing_warning(ctx, arg, false)?;
            Some(probe_value_is_set(ctx, probed, arg))
        }
        // A typed static property starts uninitialized and `isset()` must answer false there
        // rather than take the ordinary read, whose backend guard is fatal.
        ExprKind::StaticPropertyAccess { receiver, property }
            if static_property_can_be_uninitialized(ctx, receiver, property) =>
        {
            Some(lower_initialized_static_property_isset(
                ctx, receiver, property, arg,
            ))
        }
        // `isset($this)` inside a static closure always evaluates to `false`
        // because static closures have no `$this` binding. PHP allows this
        // probe and returns false; elephc must not try to load a missing slot.
        ExprKind::This if !ctx.local_slots.contains_key("this") => {
            Some(lower_bool_literal(ctx, false, arg))
        }
        _ => None,
    }
}

/// Reduces a probed property value to php's `isset()` answer: set means "not null".
pub(super) fn probe_value_is_set(
    ctx: &mut LoweringContext<'_, '_>,
    probed: LoweredValue,
    arg: &Expr,
) -> LoweredValue {
    emit_builtin_call_value(ctx, "isset", vec![probed.value], PhpType::Int, arg.span, None)
}

/// Lowers `empty($obj->magicProp)` with PHP's overloaded-property semantics:
/// `empty` consults `__isset` first and only evaluates `__get` when `__isset`
/// is truthy, so an unset virtual property is empty without ever reading it.
/// Returns `None` for operands the eager `empty` builtin already handles (plain
/// variables, declared properties, array elements), letting that path run.
pub(super) fn lower_lazy_empty(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    if php_symbol_key(name.trim_start_matches('\\')) != "empty" {
        return None;
    }
    if args.len() != 1
        || crate::types::call_args::has_named_args(args)
        || args.iter().any(is_spread_arg)
    {
        return None;
    }
    if ctx.classes.contains_key("SimpleXMLElement") {
        if let Some(value) = nullsafe_chain::lower_empty(ctx, &args[0]) {
            return Some(value);
        }
    }
    if let Some(value) = native_xml_empty::lower(ctx, name, &args[0], expr) {
        return Some(value);
    }
    lower_lazy_empty_without_native(ctx, name, args, expr)
}

/// Keeps ordinary empty semantics after an enclosing native receiver guard has selected fallback.
pub(super) fn lower_lazy_empty_without_native(
    ctx: &mut LoweringContext<'_, '_>, name: &str, args: &[Expr], expr: &Expr,
) -> Option<LoweredValue> {
    if let ExprKind::ArrayAccess { array, index } = &args[0].kind {
        // The receiver is read ONCE and judged by the type it lowers to. `$this`, a property
        // and a call or `new` result only get that type by being lowered (#1448), and even a
        // variable is not named again: `offsetExists` may reassign it, and `offsetGet` must
        // still ask the object that answered (#1449). An `ArrayAccess` object is kept in a
        // hidden temp for the two calls and released as soon as `empty()` has decided, so it
        // lives no longer than PHP holds the container: a later `unset()` or reassignment
        // still runs the destructor at that point. Any other value continues as the plain read.
        if array_access_expr_satisfies_array_access(ctx, array)
            || receiver_is_computed_value(array)
            || receiver_is_typed_once_lowered(array)
        {
            let receiver = lower_subscript_receiver_silently(ctx, array);
            let receiver_type = ctx.builder.value_php_type(receiver.value);
            if type_satisfies_array_access_for_ir(ctx, &receiver_type) {
                let nullable = value_is_nullable(ctx, receiver.value);
                let temp_name = ctx.declare_hidden_temp(receiver_type.clone());
                store_value_into_temp(ctx, &temp_name, receiver_type, receiver, args[0].span);
                let object = Expr::new(ExprKind::Variable(temp_name.clone()), args[0].span);
                let result = lower_array_access_object_empty(
                    ctx, &object, nullable, index, name, expr, &args[0],
                );
                release_evaluated_once(ctx, Some(temp_name), args[0].span);
                return Some(result);
            }
            // Keep a computed native receiver in the same hidden-local form used by the
            // ArrayAccess route, through both the silent read and the empty test.
            // Retire the local immediately after the decision instead of at function exit.
            let temp_name = ctx.declare_hidden_temp(receiver_type.clone());
            store_value_into_temp(ctx, &temp_name, receiver_type, receiver, args[0].span);
            let staged = Expr::new(ExprKind::Variable(temp_name.clone()), args[0].span);
            let value = lower_array_access_with_missing_warning(
                ctx, &staged, index, &args[0], false,
            );
            let result = lower_empty_of_probed_value(ctx, value, name, expr);
            release_evaluated_once(ctx, Some(temp_name), args[0].span);
            return Some(result);
        }
        let value = lower_array_access_with_missing_warning(ctx, array, index, &args[0], false);
        return Some(lower_empty_of_probed_value(ctx, value, name, expr));
    }
    // FIRST, because the arm below claims every property access and would answer this one with
    // the eager builtin — the read that raises. An uninitialized typed slot is EMPTY in php, and
    // `property_isset_action` already decides whether the slot is a declared one worth probing:
    // the same decision `isset()` makes, reused rather than re-derived so the two constructs
    // cannot drift on which properties they consider declared.
    if let ExprKind::PropertyAccess { object, property } = &args[0].kind {
        match property_isset_action(ctx, object, property, &args[0]) {
            Some(IssetPropertyAction::Initialized) => {
                // `empty($x->p)` probes the whole chain: php raises nothing for an undeclared
                // `$x`, so the receiver read runs inside the probe's quiet scope.
                ctx.begin_quiet_undefined_reads(object);
                let receiver = lower_null_probe_chain(ctx, object);
                ctx.end_quiet_undefined_reads();
                let object = refine_member_receiver(ctx, receiver, &args[0]);
                return Some(lower_initialized_property_empty(
                    ctx, object, property, name, &args[0],
                ));
            }
            // A class with neither a declared slot nor a dynamic hash can never hold the
            // name, so `empty()` answers true without reading (and without a warning). The
            // receiver expression still runs, as PHP evaluates it before the probe.
            Some(IssetPropertyAction::AlwaysFalse) => {
                ctx.begin_quiet_undefined_reads(object);
                let receiver = lower_member_receiver(ctx, object, &args[0]);
                ctx.end_quiet_undefined_reads();
                crate::ir_lower::ownership::release_if_owned(ctx, receiver, Some(args[0].span));
                return Some(lower_bool_literal(ctx, true, expr));
            }
            _ => {}
        }
        // Same reason as `isset()`: php's `empty()` is a silent probe, so an inaccessible or
        // never-created name answers `true` instead of raising.
        if property_probe_needs_runtime_name_form(ctx, object) {
            ctx.begin_quiet_undefined_reads(object);
            let object = lower_expr(ctx, object);
            ctx.end_quiet_undefined_reads();
            let probed = lower_property_empty_probe_from_value(ctx, object, property, &args[0]);
            return Some(lower_empty_of_probed_value(ctx, probed, name, expr));
        }
        // A class with `__get` but no `__isset`: php finds no property and never calls
        // `__get`, so the probe below answers from the dynamic hash or null.
        if property_existence_magic_class(ctx, object, property, "__get").is_some()
            && property_existence_magic_class(ctx, object, property, "__isset").is_none()
        {
            ctx.begin_quiet_undefined_reads(object);
            let object = lower_expr(ctx, object);
            ctx.end_quiet_undefined_reads();
            let probed = lower_property_empty_probe_from_value(ctx, object, property, &args[0]);
            return Some(lower_empty_of_probed_value(ctx, probed, name, expr));
        }
    }
    if let ExprKind::DynamicPropertyAccess { object, property } = &args[0].kind {
        let probed =
            lower_dynamic_property_fetch(ctx, object, property, PropertyFetchMode::Empty, &args[0]);
        return Some(lower_empty_of_probed_value(ctx, probed, name, expr));
    }
    // A `?->` operand is a nullsafe CHAIN. Its segments only learn they are in a silent probe
    // from the flag below, so `empty($o?->{$k})` raised for a name php refuses. The magic route
    // keeps precedence: php consults `__isset` before it evaluates anything.
    if lazy_empty_magic_property_calls(ctx, &args[0]).is_none() {
        if let Some(probed) = nullsafe_chain::lower_with_missing_warning(ctx, &args[0], false) {
            return Some(lower_empty_of_probed_value(ctx, probed, name, expr));
        }
    }
    let ordinary_value = match &args[0].kind {
        ExprKind::Variable(name) => ctx.has_local_slot(name),
        ExprKind::PropertyAccess { .. } | ExprKind::DynamicPropertyAccess { .. }
        | ExprKind::StaticPropertyAccess { .. } | ExprKind::NullsafePropertyAccess { .. }
        | ExprKind::NullsafeDynamicPropertyAccess { .. } => false,
        _ => true,
    };
    let ty = materialized_expr_type_for_merge(ctx, &args[0]);
    let may_have_handler = crate::types::object_operators::operator_class(&ty).is_some()
        || (matches!(ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_) | PhpType::Object(_))
            && ctx.classes.keys().any(|name| elephc_builtin_contract::lookup_class(name).is_some_and(|class| class.operators.is_some())));
    if ordinary_value && may_have_handler {
        let value = lower_expr(ctx, &args[0]);
        return Some(lower_empty_of_probed_value(ctx, value, name, expr));
    }
    if let Some(value) = lower_hash_aware_magic_property_empty(ctx, &args[0], name, expr) {
        return Some(value);
    }
    // A plain variable — or a property chain rooted in one — has no magic-property semantics to
    // lower lazily, so it used to fall through to the eager builtin, which reads its operand
    // like any other expression and so warned about a name `empty()` exists to ask about. PHP
    // answers `true` in silence for both.
    // …but not a property whose class answers `__isset`: php asks THAT before it asks `__get`,
    // and the eager builtin below would call `__get` and believe its 7. The magic arm at the tail
    // of this function is what handles those, and it can only be reached by leaving them here.
    // The probe builds expression trees and emits nothing, so asking it twice costs nothing.
    if matches!(
        &args[0].kind,
        ExprKind::Variable(_) | ExprKind::PropertyAccess { .. }
    ) && lazy_empty_magic_property_calls(ctx, &args[0]).is_none()
    {
        // `empty()` is a silent probe exactly like `isset()`: the variable read it performs
        // must not raise PHP's `Undefined variable` warning. `isset()` opens this scope around
        // its operand; without the same scope here `empty($x)` warned while `isset($x)` and
        // `$x ?? null` stayed silent.
        ctx.begin_quiet_undefined_reads(&args[0]);
        let value = lower_null_probe_chain(ctx, &args[0]);
        ctx.end_quiet_undefined_reads();
        return Some(emit_builtin_call_value(
            ctx,
            name,
            vec![value.value],
            PhpType::Bool,
            expr.span,
            None,
        ));
    }
    // A typed static property that is still uninitialized is EMPTY in PHP, and reading it the
    // ordinary way to find that out is fatal — the same reason `isset()` and `??` need the
    // slot probe. Uninitialized answers true without the read.
    if let ExprKind::StaticPropertyAccess { receiver, property } = &args[0].kind {
        if static_property_can_be_uninitialized(ctx, receiver, property) {
            return Some(lower_initialized_static_property_empty(
                ctx, receiver, property, name, &args[0],
            ));
        }
    }
    let (exists_call, get_call) = lazy_empty_magic_property_calls(ctx, &args[0])?;
    Some(lower_empty_through_exists_then_get(
        ctx,
        &exists_call,
        &get_call,
        name,
        expr,
    ))
}

/// Lowers `empty($object->property)` when a known class keeps dynamic properties in a hash
/// and declares `__isset`: a stored entry answers from the hash, while a miss uses PHP's
/// `(__isset, __get)` accessor pair.
fn lower_hash_aware_magic_property_empty(
    ctx: &mut LoweringContext<'_, '_>,
    arg: &Expr,
    name: &str,
    expr: &Expr,
) -> Option<LoweredValue> {
    let ExprKind::PropertyAccess { object, property } = &arg.kind else {
        return None;
    };
    let class_name = property_existence_magic_class(ctx, object, property, "__isset")?;
    if !ctx
        .classes
        .get(&class_name)
        .is_some_and(|info| info.dynamic_property_hash_is_name_addressable())
    {
        return None;
    }
    // The literal-name Empty fetch reaches the codegen runtime plan, which probes the
    // per-instance hash before it asks `__isset`/`__get`.
    let object = lower_member_receiver(ctx, object, arg);
    let probed = super::property_access::lower_dynamic_property_fetch_from_value(
        ctx,
        object,
        &Expr::new(ExprKind::StringLiteral(property.clone()), arg.span),
        crate::ir::PropertyFetchMode::Empty,
        arg,
    );
    Some(lower_empty_of_probed_value(ctx, probed, name, expr))
}

/// Lowers `empty($object[$index])` on an `ArrayAccess` receiver the way PHP does:
/// `offsetExists` decides first, and `offsetGet` is read only when it said yes. `object` is
/// already evaluated into a hidden temp, so both calls reach the same object; the offset is
/// evaluated here, once, before either call names it.
///
/// A `nullable` receiver that holds null is empty without either call, as a null container
/// is in PHP; its offset is still evaluated first, as PHP evaluates it. A computed offset is
/// released once the decision is made, on every path.
fn lower_array_access_object_empty(
    ctx: &mut LoweringContext<'_, '_>,
    object: &Expr,
    nullable: bool,
    index: &Expr,
    name: &str,
    expr: &Expr,
    arg: &Expr,
) -> LoweredValue {
    let (key, key_temp) = evaluate_once(ctx, index, arg);
    let exists_call = synthetic_method_call(object, "offsetExists", &key, arg.span);
    let get_call = synthetic_method_call(object, "offsetGet", &key, arg.span);
    let result = if nullable {
        lower_nullable_receiver_empty(ctx, object, &exists_call, &get_call, name, expr, arg)
    } else {
        lower_empty_through_exists_then_get(ctx, &exists_call, &get_call, name, expr)
    };
    release_evaluated_once(ctx, key_temp, arg.span);
    result
}

/// Lowers the gated `empty()` for a receiver that may hold null: null is empty without either
/// `ArrayAccess` call, an object takes the `offsetExists` then `offsetGet` route.
fn lower_nullable_receiver_empty(
    ctx: &mut LoweringContext<'_, '_>,
    object: &Expr,
    exists_call: &Expr,
    get_call: &Expr,
    name: &str,
    expr: &Expr,
    arg: &Expr,
) -> LoweredValue {
    let temp_name = ctx.declare_hidden_temp(PhpType::Bool);
    let null_block = ctx.builder.create_named_block("empty.null_receiver", Vec::new());
    let object_block = ctx.builder.create_named_block("empty.object_receiver", Vec::new());
    let merge = ctx.builder.create_named_block("empty.receiver_merge", Vec::new());
    let receiver = lower_expr(ctx, object);
    let is_null = ctx.emit_value(
        Op::IsNull,
        vec![receiver.value],
        None,
        PhpType::Bool,
        Op::IsNull.default_effects(),
        Some(arg.span),
    );
    ctx.builder.terminate(Terminator::CondBr {
        cond: is_null.value,
        then_target: null_block,
        then_args: Vec::new(),
        else_target: object_block,
        else_args: Vec::new(),
    });

    ctx.builder.position_at_end(null_block);
    let true_value = lower_bool_literal(ctx, true, expr);
    store_value_into_temp(ctx, &temp_name, PhpType::Bool, true_value, expr.span);
    branch_to(ctx, merge);

    ctx.builder.position_at_end(object_block);
    let empty_value = lower_empty_through_exists_then_get(ctx, exists_call, get_call, name, expr);
    store_value_into_temp(ctx, &temp_name, PhpType::Bool, empty_value, expr.span);
    branch_to(ctx, merge);

    ctx.builder.position_at_end(merge);
    ctx.load_local(&temp_name, Some(expr.span))
}

/// Returns an expression that can be named twice with the effects of evaluating `expr` once,
/// plus the hidden temp holding the value when one was needed.
///
/// A variable or a literal already is one; anything else is lowered once into a hidden temp,
/// which the caller hands to `release_evaluated_once` as soon as both reads are done. A hidden
/// temp, not a one-shot owned temp: its loads borrow from the slot, so the `offsetExists` and
/// `offsetGet` calls can both name it without consuming its reference.
pub(super) fn evaluate_once(
    ctx: &mut LoweringContext<'_, '_>,
    expr: &Expr,
    arg: &Expr,
) -> (Expr, Option<String>) {
    match expr.kind {
        ExprKind::Variable(_)
        | ExprKind::This
        | ExprKind::StringLiteral(_)
        | ExprKind::IntLiteral(_)
        | ExprKind::FloatLiteral(_)
        | ExprKind::BoolLiteral(_)
        | ExprKind::Null => (expr.clone(), None),
        _ => {
            let value = lower_expr(ctx, expr);
            let temp_type = ctx.builder.value_php_type(value.value);
            let temp_name = ctx.declare_hidden_temp(temp_type.clone());
            store_value_into_temp(ctx, &temp_name, temp_type, value, arg.span);
            (Expr::new(ExprKind::Variable(temp_name.clone()), arg.span), Some(temp_name))
        }
    }
}

/// Releases the hidden temp that held an `empty()` receiver or offset for its two
/// `ArrayAccess` calls, once neither call needs it.
///
/// The value's lifetime then ends with the `empty()` expression, as in PHP, instead of at
/// function exit, where the frame cleanup would otherwise release the slot: until then the
/// extra reference kept an object alive past its last `unset()` and delayed `__destruct()`.
/// `ReleaseLocalSlot` clears the slot before releasing its occupant, so the epilogue finds it
/// empty and a throwing destructor cannot revisit it.
pub(super) fn release_evaluated_once(ctx: &mut LoweringContext<'_, '_>, temp: Option<String>, span: Span) {
    let Some(temp_name) = temp else {
        return;
    };
    let slot = ctx.declare_local(&temp_name, ctx.local_type(&temp_name));
    ctx.emit_void(
        Op::ReleaseLocalSlot,
        Vec::new(),
        Some(Immediate::LocalSlot(slot)),
        Op::ReleaseLocalSlot.default_effects(),
        Some(span),
    );
}

/// Returns true for `$this` and property receivers, whose type is known only once they are
/// lowered: nothing types them syntactically.
fn receiver_is_typed_once_lowered(receiver: &Expr) -> bool {
    matches!(
        receiver.kind,
        ExprKind::This | ExprKind::PropertyAccess { .. } | ExprKind::StaticPropertyAccess { .. }
    )
}

/// Returns true for a receiver that is a call or `new` result: evaluating it has effects, and
/// its type is only known once it is lowered.
fn receiver_is_computed_value(receiver: &Expr) -> bool {
    matches!(
        receiver.kind,
        ExprKind::FunctionCall { .. }
            | ExprKind::ClosureCall { .. }
            | ExprKind::ExprCall { .. }
            | ExprKind::MethodCall { .. }
            | ExprKind::StaticMethodCall { .. }
            | ExprKind::NewObject { .. }
            | ExprKind::NewDynamic { .. }
            | ExprKind::NewDynamicObject { .. }
            | ExprKind::NewScopedObject { .. }
    )
}

/// Builds `$object->method($key)` for a receiver and key that are already side-effect free.
fn synthetic_method_call(object: &Expr, method: &str, key: &Expr, span: Span) -> Expr {
    Expr::new(
        ExprKind::MethodCall {
            object: Box::new(object.clone()),
            method: method.to_string(),
            args: vec![key.clone()],
        },
        span,
    )
}

/// Lowers PHP's two-step `empty()` over an overloaded read: `exists_call` decides whether the
/// value is set at all, and only a truthy answer evaluates `get_call` to test its emptiness.
/// An unset value is empty without ever being read.
fn lower_empty_through_exists_then_get(
    ctx: &mut LoweringContext<'_, '_>,
    exists_call: &Expr,
    get_call: &Expr,
    name: &str,
    expr: &Expr,
) -> LoweredValue {
    let temp_name = ctx.declare_hidden_temp(PhpType::Bool);
    let present_block = ctx.builder.create_named_block("empty.present", Vec::new());
    let absent_block = ctx.builder.create_named_block("empty.absent", Vec::new());
    let merge = ctx.builder.create_named_block("empty.merge", Vec::new());

    // `__isset(prop)` decides whether the property is considered set at all.
    let exists = lower_expr(ctx, exists_call);
    let exists = ctx.truthy_consuming(exists, Some(expr.span));
    ctx.builder.terminate(Terminator::CondBr {
        cond: exists.value,
        then_target: present_block,
        then_args: Vec::new(),
        else_target: absent_block,
        else_args: Vec::new(),
    });

    // Set: apply the fetched value's own boolean contract.
    ctx.builder.position_at_end(present_block);
    // The read value is a fresh call result nothing else owns, so the builtin path, which
    // releases owned operands once the test has consumed them, is the one to take.
    let get_value = lower_expr(ctx, get_call);
    let empty_value = lower_empty_of_probed_value(ctx, get_value, name, expr);
    store_value_into_temp(ctx, &temp_name, PhpType::Bool, empty_value, expr.span);
    branch_to(ctx, merge);

    // Not set: empty is true and `__get` is never called.
    ctx.builder.position_at_end(absent_block);
    let true_value = lower_bool_literal(ctx, true, expr);
    store_value_into_temp(ctx, &temp_name, PhpType::Bool, true_value, expr.span);
    branch_to(ctx, merge);

    ctx.builder.position_at_end(merge);
    ctx.load_local(&temp_name, Some(expr.span))
}

/// Applies php's `empty()` emptiness test to an already probed property value.
pub(super) fn lower_empty_of_probed_value(
    ctx: &mut LoweringContext<'_, '_>,
    probed: LoweredValue,
    name: &str,
    expr: &Expr,
) -> LoweredValue {
    if ctx.builder.value_php_type(probed.value).codegen_repr() == PhpType::Str {
        // A string offset can be the byte "0", which PHP considers empty despite its length.
        let truthy = ctx.truthy_consuming(probed, Some(expr.span));
        let zero = lower_int_literal(ctx, 0, expr);
        return ctx.emit_value(Op::ICmp, vec![truthy.value, zero.value],
            Some(Immediate::CmpPredicate(CmpPredicate::Eq)), PhpType::Bool,
            Op::ICmp.default_effects(), Some(expr.span));
    }
    if let Some(truthy) = object_operators::lower_object_truthy(ctx, probed, Some(expr.span)) {
        let zero = lower_int_literal(ctx, 0, expr);
        let result = ctx.emit_value(Op::ICmp, vec![truthy.value, zero.value],
            Some(Immediate::CmpPredicate(CmpPredicate::Eq)), PhpType::Bool,
            Op::ICmp.default_effects(), Some(expr.span));
        release_binary_operand_temporary(ctx, probed, expr.span);
        return result;
    }
    emit_builtin_call_value(ctx, name, vec![probed.value], PhpType::Bool, expr.span, None)
}

/// For an `empty()` operand that is an overloaded (magic) property access,
/// returns the `(__isset, __get)` synthetic call expressions PHP would evaluate.
/// The property name is a string literal, so reusing it for both calls is
/// side-effect free. Returns `None` for any other operand shape.
pub(super) fn lazy_empty_magic_property_calls(
    ctx: &LoweringContext<'_, '_>,
    arg: &Expr,
) -> Option<(Expr, Expr)> {
    match &arg.kind {
        ExprKind::PropertyAccess { object, property } => {
            property_existence_magic_class(ctx, object, property, "__isset")?;
            let key = Expr::new(ExprKind::StringLiteral(property.clone()), arg.span);
            let exists = Expr::new(
                ExprKind::MethodCall {
                    object: object.clone(),
                    method: "__isset".to_string(),
                    args: vec![key.clone()],
                },
                arg.span,
            );
            let get = Expr::new(
                ExprKind::MethodCall {
                    object: object.clone(),
                    method: "__get".to_string(),
                    args: vec![key],
                },
                arg.span,
            );
            Some((exists, get))
        }
        ExprKind::NullsafePropertyAccess { object, property } => {
            property_existence_magic_class(ctx, object, property, "__isset")?;
            let key = Expr::new(ExprKind::StringLiteral(property.clone()), arg.span);
            let exists = Expr::new(
                ExprKind::NullsafeMethodCall {
                    object: object.clone(),
                    method: "__isset".to_string(),
                    args: vec![key.clone()],
                },
                arg.span,
            );
            let get = Expr::new(
                ExprKind::NullsafeMethodCall {
                    object: object.clone(),
                    method: "__get".to_string(),
                    args: vec![key],
                },
                arg.span,
            );
            Some((exists, get))
        }
        _ => None,
    }
}

/// Returns the class whose `magic` method (`__isset`/`__unset`) should handle
/// property existence/removal: a property that cannot be accessed normally on an
/// object whose class declares the magic method.
pub(super) fn property_existence_magic_class(
    ctx: &LoweringContext<'_, '_>,
    object: &Expr,
    property: &str,
    magic: &str,
) -> Option<String> {
    let class_name = instance_callable_object_class(ctx, object)?;
    if crate::types::builtin_classes::native_property_method(
        &class_name, property, elephc_builtin_contract::ObjectProperty::Probe, ctx.classes,
    ).is_some() { return None; }
    let class_info = ctx.classes.get(&class_name)?;
    if property_is_accessible_for_ir(ctx, &class_name, class_info, property) {
        return None;
    }
    class_method_signature(ctx, &class_name, &php_symbol_key(magic)).map(|_| class_name)
}
