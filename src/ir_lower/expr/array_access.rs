//! Purpose:
//! Array, hash, string, and ArrayAccess read lowering.
//!
//! Called from:
//! - `crate::ir_lower::expr`.
//!
//! Key details:
//! - Preserves source-order evaluation, EIR typing, effects, and ownership contracts.

use super::*;

/// Lowers array, hash, string, or ArrayAccess indexing; silently when the context asks for one
/// quiet array read, which this read takes so that its receiver and key still warn.
pub(super) fn lower_array_access(
    ctx: &mut LoweringContext<'_, '_>,
    array: &Expr,
    index: &Expr,
    expr: &Expr,
) -> LoweredValue {
    let warn_on_missing = !ctx.take_quiet_array_read();
    lower_array_access_with_missing_warning(ctx, array, index, expr, warn_on_missing)
}

/// Lowers `$base[...][$index]` as the source of a by-reference `foreach`, separating the element
/// for writing instead of reading a copy of it.
///
/// A by-reference loop mutates its source container in place, and `iter_start` reaches that
/// through `__rt_array_ensure_unique`, which copies as soon as the source is shared. The plain
/// `array_get` read hands back the parent's container plus a reference of its own, so the
/// element sat at refcount 2 and every write went into a private copy that the loop then
/// dropped (issue #580). `Op::ArrayGetForWrite` performs the copy-on-write split itself —
/// separating the receiver first, then the element, publishing each back into the slot it came
/// from — and returns the element borrowed, so the loop mutates the very container the parent
/// holds, exactly like PHP.
///
/// Both receiver kinds take this path. An indexed receiver reaches its element slot with pointer
/// arithmetic (`Op::ArrayGetForWrite`); a hash entry has to be probed for, so it goes through
/// `Op::HashGetForWrite`, which separates the container the matching entry holds. The hash form
/// never needed the reference binding the checker rejects for `$r = &$h['k'];` — nothing here
/// aliases a hash slot into a local, the loop simply iterates the parent's own storage.
///
/// Falls back to the ordinary retaining read whenever the fetch-for-write would not be sound or
/// the codegen cannot express it: a non-container receiver, an indexed receiver with a
/// non-integer key, a `Mixed` element (its read can materialize a fresh box rather than the
/// slot's own storage), or a subscript chain not rooted in a local. The receiver is evaluated
/// exactly once on every path.
pub(crate) fn lower_by_ref_foreach_element_source(
    ctx: &mut LoweringContext<'_, '_>,
    array: &Expr,
    index: &Expr,
    expr: &Expr,
) -> LoweredValue {
    let array_value = lower_by_ref_foreach_source_receiver(ctx, array);
    let Some(op) = element_fetch_for_write_op(ctx, &array_value, index, expr) else {
        if value_is_nullable(ctx, array_value.value) {
            return lower_nullable_array_access(ctx, array_value, index, expr, true);
        }
        return lower_array_access_from_value(ctx, array_value, index, expr, true);
    };
    let index_value = lower_expr(ctx, index);
    // The hash lookup normalizes its own key, so only the indexed slot arithmetic needs an
    // int-coerced one.
    let index_value = if op == Op::ArrayGetForWrite {
        coerce_array_key_to_int_at_span(ctx, index_value, Some(index.span), false)
    } else {
        index_value
    };
    let read_op = if op == Op::ArrayGetForWrite {
        Op::ArrayGet
    } else {
        Op::HashGet
    };
    let result_type = array_access_result_type(ctx, array_value.value, read_op, expr);
    let result = ctx.emit_value(
        op,
        vec![array_value.value, index_value.value],
        None,
        result_type,
        op.default_effects(),
        Some(expr.span),
    );
    // The separated element belongs to the parent's slot, not to this read — pin that explicitly
    // instead of leaving it at the `MaybeOwned` default, which `mark_owned_temporaries` is free
    // to promote to `Owned` later, and which would then have the loop release the parent's
    // element on the way out.
    ctx.builder
        .set_value_ownership(result.value, Ownership::Borrowed);
    release_coerced_source_if_owned(ctx, index_value, Some(index.span));
    // An intermediate that fell back to a retaining read owns a reference to the container it
    // handed us, and holding it for the whole loop would be a leak. Dropping it here is safe
    // precisely because `element_fetch_for_write_op` demanded a local-rooted chain: the base
    // local keeps every level alive until the loop ends. An intermediate that took the
    // fetch-for-write path is already borrowed, so this is a no-op for it.
    // `stabilize_borrowed_result_and_release_receiver` is deliberately NOT used — it would
    // acquire the borrowed result first, restoring the refcount 2 that causes the copy.
    if ctx.value_is_owning_temporary(array_value) {
        crate::ir_lower::ownership::release_if_owned(ctx, array_value, Some(expr.span));
    }
    result
}

/// Lowers the receiver of a by-reference `foreach` element source, fetching it for write too
/// when it is itself an eligible element.
///
/// A chain has to be separated top-down, exactly as PHP does it: `foreach ($a[0][0] as &$v)`
/// separates `$a`, then `$a[0]` into `$a`'s slot, then `$a[0][0]` into `$a[0]`'s slot. Lowering
/// the intermediate with a plain read instead would leave it shared, so publishing the innermost
/// split into it would be visible through every alias of that intermediate. Each level hands the
/// next one a container that is already unique, which is why the inner levels find nothing left
/// to split and why nothing in the chain is owned by the reader.
fn lower_by_ref_foreach_source_receiver(
    ctx: &mut LoweringContext<'_, '_>,
    array: &Expr,
) -> LoweredValue {
    if let ExprKind::ArrayAccess { array: receiver, index } = &array.kind {
        return lower_by_ref_foreach_element_source(ctx, receiver, index, array);
    }
    lower_expr(ctx, array)
}

/// Returns the fetch-for-write element read a by-reference `foreach` source can take, if any.
///
/// Requires a statically-known container element — an indexed array or a hash, the two kinds
/// with a copy-on-write helper to split them — and a subscript chain rooted in a plain variable.
/// That last condition is what makes dropping an intermediate receiver safe: a chain over a
/// temporary — `f()[0]` — has no owner once the read returns, so borrowing out of it would leave
/// the loop iterating freed storage.
///
/// An indexed receiver additionally needs an integer key, because its element slot is reached by
/// scaling the key into the payload. A hash receiver has no such restriction: `__rt_hash_get`
/// normalizes string and integer keys alike and reports the matching entry's address.
fn element_fetch_for_write_op(
    ctx: &LoweringContext<'_, '_>,
    array_value: &LoweredValue,
    index: &Expr,
    expr: &Expr,
) -> Option<Op> {
    if value_is_nullable(ctx, array_value.value) {
        return None;
    }
    let (op, elem_ty) = match (
        array_value.ir_type,
        ctx.builder.value_php_type(array_value.value).codegen_repr(),
    ) {
        (IrType::Heap(IrHeapKind::Array), PhpType::Array(elem_ty)) => {
            if index_expr_key_type(ctx, index) != PhpType::Int {
                return None;
            }
            (Op::ArrayGetForWrite, elem_ty)
        }
        (IrType::Heap(IrHeapKind::Hash), PhpType::AssocArray { value, .. }) => {
            (Op::HashGetForWrite, value)
        }
        _ => return None,
    };
    let elem_ty = normalize_value_php_type(*elem_ty).codegen_repr();
    if !matches!(elem_ty, PhpType::Array(_) | PhpType::AssocArray { .. }) {
        return None;
    }
    subscript_chain_is_variable_rooted(expr).then_some(op)
}

/// Returns whether a subscript expression bottoms out in a plain variable receiver.
fn subscript_chain_is_variable_rooted(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Variable(_) => true,
        ExprKind::ArrayAccess { array, .. } => subscript_chain_is_variable_rooted(array),
        _ => false,
    }
}

/// Lowers array, hash, string, or ArrayAccess indexing with configurable
/// undefined-offset warning behavior for array and string reads. Suppressed
/// warnings propagate through the whole subscript chain: PHP's `isset()` and `??`
/// are silent for every level of `$a[1][2][3]`, not just the outermost read.
/// Reads one literal `$GLOBALS['name']` key through its program-global symbol.
///
/// The marker separates an assigned null from a name that was never defined. A direct read of
/// the latter emits PHP's `Undefined global variable` warning; `isset`/`??` requests stay silent.
fn lower_program_global_key_read(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    expr: &Expr,
    warn_on_missing: bool,
) -> LoweredValue {
    let written = ctx.global_written(name, expr.span);
    let temp_name = ctx.declare_owned_hidden_temp(PhpType::Mixed);
    let written_block = ctx
        .builder
        .create_named_block("globals.read.written", Vec::new());
    let missing_block = ctx
        .builder
        .create_named_block("globals.read.missing", Vec::new());
    let merge = ctx
        .builder
        .create_named_block("globals.read.merge", Vec::new());
    ctx.builder.terminate(Terminator::CondBr {
        cond: written.value,
        then_target: written_block,
        then_args: Vec::new(),
        else_target: missing_block,
        else_args: Vec::new(),
    });
    ctx.builder.position_at_end(written_block);
    let value = ctx.load_program_global(name, expr.span);
    store_value_into_temp(ctx, &temp_name, PhpType::Mixed, value, expr.span);
    crate::ir_lower::expr::merge_temps::branch_to(ctx, merge);
    ctx.builder.position_at_end(missing_block);
    let value = if warn_on_missing {
        super::lower_undefined_global_read(ctx, name, expr)
    } else {
        lower_null(ctx, expr)
    };
    store_value_into_temp(ctx, &temp_name, PhpType::Mixed, value, expr.span);
    crate::ir_lower::expr::merge_temps::branch_to(ctx, merge);
    ctx.builder.position_at_end(merge);
    take_owned_temp(ctx, &temp_name, expr.span)
}

pub(super) fn lower_array_access_with_missing_warning(
    ctx: &mut LoweringContext<'_, '_>,
    array: &Expr,
    index: &Expr,
    expr: &Expr,
    warn_on_missing: bool,
) -> LoweredValue {
    // `$GLOBALS['name']` addresses program storage by name whenever a compile-time symbol
    // exists. The written marker distinguishes "assigned null" from "never defined"; the
    // latter keeps PHP's `Undefined global variable` warning unless the read is silent.
    if matches!(&array.kind, ExprKind::Variable(root) if root == "GLOBALS") {
        if let ExprKind::StringLiteral(name) = &index.kind {
            if ctx.has_program_global_storage(name) {
                return lower_program_global_key_read(ctx, name, expr, warn_on_missing);
            }
        }
    }
    if !warn_on_missing {
        if let ExprKind::PropertyAccess { object, property } = &array.kind {
            if property_expr_can_be_uninitialized(ctx, object, property) {
                return lower_guarded_property_array_access(
                    ctx, object, property, index, expr,
                );
            }
        }
    }
    let array_value = if warn_on_missing {
        lower_element_receiver(ctx, array)
    } else {
        // A silent subscript probe never warns about a never-declared chain root.
        ctx.begin_quiet_undefined_reads(array);
        let value = lower_subscript_receiver_silently(ctx, array);
        ctx.end_quiet_undefined_reads();
        value
    };
    lower_array_access_from_receiver(ctx, array_value, index, expr, warn_on_missing)
}

/// Lowers an element receiver, keeping a promotable `array<int>` local in its typed storage.
///
/// The element read dispatches on the heap kind itself, so the boxed `array<mixed>` view a
/// whole-value read of that local takes would only cost a copy and change the element type.
fn lower_element_receiver(ctx: &mut LoweringContext<'_, '_>, array: &Expr) -> LoweredValue {
    match &array.kind {
        ExprKind::Variable(name) if ctx.is_promotable_array_local(name) => {
            ctx.with_promotable_view_suppressed(|ctx| lower_expr(ctx, array))
        }
        _ => lower_expr(ctx, array),
    }
}

/// Lowers array access over an already evaluated receiver, taking the null-safe route when
/// the receiver may be null.
pub(super) fn lower_array_access_from_receiver(
    ctx: &mut LoweringContext<'_, '_>,
    array_value: LoweredValue,
    index: &Expr,
    expr: &Expr,
    warn_on_missing: bool,
) -> LoweredValue {
    if value_is_nullable(ctx, array_value.value) {
        return lower_nullable_array_access(ctx, array_value, index, expr, warn_on_missing);
    }
    lower_array_access_from_value(ctx, array_value, index, expr, warn_on_missing)
}

/// Lowers a subscript-chain receiver with undefined-offset warnings suppressed on
/// nested array reads, so `isset()`/`??` stay silent across chained subscripts.
pub(super) fn lower_subscript_receiver_silently(
    ctx: &mut LoweringContext<'_, '_>,
    array: &Expr,
) -> LoweredValue {
    if let ExprKind::ArrayAccess { array: inner_array, index: inner_index } = &array.kind {
        if array_access_expr_probes_offset_exists(ctx, inner_array) {
            return lower_array_access_object_probe(ctx, inner_array, inner_index, array);
        }
        return lower_array_access_with_missing_warning(ctx, inner_array, inner_index, array, false);
    }
    lower_element_receiver(ctx, array)
}

/// Lowers a silent `$object[$key]` read on an `ArrayAccess` receiver (the value side of `??`,
/// or an inner subscript of an `isset()`/`empty()`/`??` chain) the way PHP reads a dimension in
/// `BP_VAR_IS` mode: `offsetExists` decides first, and `offsetGet` is called only when it said
/// yes; otherwise the value is null. A typed property receiver that may be uninitialized keeps
/// its guard, so `(new Holder())->map[$k] ?? $d` answers the default.
pub(super) fn lower_array_access_object_probe(
    ctx: &mut LoweringContext<'_, '_>,
    array: &Expr,
    index: &Expr,
    value: &Expr,
) -> LoweredValue {
    if let ExprKind::PropertyAccess { object, property } = &array.kind {
        if property_expr_can_be_uninitialized(ctx, object, property) {
            return lower_guarded_property_array_access(ctx, object, property, index, value);
        }
    }
    ctx.begin_quiet_undefined_reads(array);
    let receiver = lower_subscript_receiver_silently(ctx, array);
    ctx.end_quiet_undefined_reads();
    lower_array_access_object_probe_from_value(ctx, receiver, index, value)
}

/// Returns true when a silent read on this evaluated receiver must go through the probe.
pub(super) fn value_probes_offset_exists(ctx: &LoweringContext<'_, '_>, receiver: LoweredValue) -> bool {
    let ty = ctx.builder.value_php_type(receiver.value);
    type_probes_offset_exists_for_ir(ctx, &ty) || type_probes_offset_exists_at_runtime(ctx, &ty)
}

/// Probes an already evaluated receiver; the key is evaluated once, after it.
pub(super) fn lower_array_access_object_probe_from_value(
    ctx: &mut LoweringContext<'_, '_>,
    receiver: LoweredValue,
    index: &Expr,
    value: &Expr,
) -> LoweredValue {
    let receiver_ty = ctx.builder.value_php_type(receiver.value);
    let (object, receiver_temp) = hold_in_hidden_temp(ctx, receiver, value.span);
    let (key, key_temp) = evaluate_once(ctx, index, value);
    let result = lower_offset_exists_probe(ctx, &object, &key, value, &receiver_ty);
    release_evaluated_once(ctx, key_temp, value.span);
    release_evaluated_once(ctx, Some(receiver_temp), value.span);
    result
}

/// Probes a receiver and key that are both already evaluated.
fn lower_array_access_object_probe_from_values(
    ctx: &mut LoweringContext<'_, '_>,
    receiver: LoweredValue,
    key: LoweredValue,
    value: &Expr,
) -> LoweredValue {
    let receiver_ty = ctx.builder.value_php_type(receiver.value);
    let (object, receiver_temp) = hold_in_hidden_temp(ctx, receiver, value.span);
    let (key, key_temp) = hold_in_hidden_temp(ctx, key, value.span);
    let result = lower_offset_exists_probe(ctx, &object, &key, value, &receiver_ty);
    release_evaluated_once(ctx, Some(key_temp), value.span);
    release_evaluated_once(ctx, Some(receiver_temp), value.span);
    result
}

/// Stores a lowered value in a hidden temp and returns its expression and name for later cleanup.
fn hold_in_hidden_temp(ctx: &mut LoweringContext<'_, '_>, value: LoweredValue, span: Span) -> (Expr, String) {
    let ty = ctx.builder.value_php_type(value.value);
    let temp = ctx.declare_hidden_temp(ty.clone());
    store_value_into_temp(ctx, &temp, ty, value, span);
    (Expr::new(ExprKind::Variable(temp.clone()), span), temp)
}

/// `isset($o[$k]) ? $o[$k] : null` over hidden temps. A nullable receiver is narrowed to its
/// class first (null reads as null); one known only at run time takes that route when it holds
/// an `ArrayAccess` object and the ordinary silent read otherwise.
fn lower_offset_exists_probe(
    ctx: &mut LoweringContext<'_, '_>,
    object: &Expr,
    key: &Expr,
    value: &Expr,
    receiver_ty: &PhpType,
) -> LoweredValue {
    let span = value.span;
    let (class, otherwise_null) = match receiver_ty {
        PhpType::Union(members) if type_probes_offset_exists_for_ir(ctx, receiver_ty) => {
            let mut objects = members.iter().filter(|member| matches!(member, PhpType::Object(_)));
            match (objects.next(), objects.next()) {
                (Some(PhpType::Object(class)), None) => (class.clone(), true),
                _ => (String::new(), false),
            }
        }
        _ if type_probes_offset_exists_at_runtime(ctx, receiver_ty) => ("ArrayAccess".to_string(), false),
        _ => (String::new(), false),
    };
    if class.is_empty() {
        let access = Expr::new(ExprKind::ArrayAccess { array: Box::new(object.clone()), index: Box::new(key.clone()) }, span);
        let probe = Expr::new(ExprKind::Ternary {
            condition: Box::new(Expr::new(
                ExprKind::FunctionCall { name: Name::unqualified("isset"), args: vec![access.clone()] },
                span,
            )),
            then_expr: Box::new(access),
            else_expr: Box::new(Expr::new(ExprKind::Null, span)),
        }, span);
        return lower_expr(ctx, &probe);
    }
    let instance_of = |name: &str| Expr::new(ExprKind::InstanceOf {
        value: Box::new(object.clone()),
        target: crate::parser::ast::InstanceOfTarget::Name(Name::from(name)),
    }, span);
    let mut condition = instance_of(&class);
    // `ArrayAccess` also matches the internal class that answers silent reads itself.
    if class == "ArrayAccess" && has_own_silent_read_dimension(ctx, OWN_SILENT_READ_CLASS) {
        condition = Expr::new(ExprKind::BinaryOp {
            left: Box::new(condition),
            op: BinOp::And,
            right: Box::new(Expr::new(ExprKind::Not(Box::new(instance_of(OWN_SILENT_READ_CLASS))), span)),
        }, span);
    }
    let matches_class = lower_expr(ctx, &condition);
    let probe_block = ctx.builder.create_named_block("dimension.probe.object", Vec::new());
    let other_block = ctx.builder.create_named_block("dimension.probe.other", Vec::new());
    let merge = ctx.builder.create_named_block("dimension.probe.merge", Vec::new());
    let result = ctx.declare_owned_hidden_temp(PhpType::Mixed);
    let initial = ctx.initialized_slots_snapshot();
    ctx.builder.terminate(Terminator::CondBr {
        cond: matches_class.value,
        then_target: probe_block,
        then_args: Vec::new(),
        else_target: other_block,
        else_args: Vec::new(),
    });

    ctx.builder.position_at_end(probe_block);
    let narrowed_ty = PhpType::Object(class);
    let narrowed = ctx.declare_hidden_temp(narrowed_ty.clone());
    let receiver = lower_expr(ctx, object);
    store_value_into_temp(ctx, &narrowed, narrowed_ty.clone(), receiver, span);
    let narrowed_expr = Expr::new(ExprKind::Variable(narrowed.clone()), span);
    let selected = lower_offset_exists_probe(ctx, &narrowed_expr, key, value, &narrowed_ty);
    release_evaluated_once(ctx, Some(narrowed), span);
    store_value_into_temp(ctx, &result, PhpType::Mixed, selected, span);
    branch_to(ctx, merge);
    let probe_slots = ctx.initialized_slots_snapshot();

    ctx.builder.position_at_end(other_block);
    ctx.restore_initialized_slots(initial.clone());
    let selected = if otherwise_null {
        lower_boxed_null(ctx, value)
    } else {
        let receiver = lower_expr(ctx, object);
        lower_array_access_from_receiver(ctx, receiver, key, value, false)
    };
    store_value_into_temp(ctx, &result, PhpType::Mixed, selected, span);
    branch_to(ctx, merge);
    let other_slots = ctx.initialized_slots_snapshot();

    ctx.builder.position_at_end(merge);
    ctx.restore_initialized_slots(merge_initialized_slots_for_expr(&initial, probe_slots, true, other_slots, true));
    take_owned_temp(ctx, &result, span)
}

/// Probes a typed property before indexing it without erasing the initialized value's type.
fn lower_guarded_property_array_access(
    ctx: &mut LoweringContext<'_, '_>,
    object: &Expr,
    property: &str,
    index: &Expr,
    expr: &Expr,
) -> LoweredValue {
    let object_value = lower_member_receiver(ctx, object, expr);
    let mut pending_object = [object_value];
    let (index_value, object_pins) = lower_with_pending_owners(
        ctx,
        &mut pending_object,
        expr.span,
        |ctx| lower_expr(ctx, index),
    );
    let object_value = pending_object[0];
    unpin_in_flight_owners(ctx, object_pins, expr.span);
    let property_name = ctx.intern_string(property);
    let initialized = ctx.emit_value(
        Op::PropInitialized,
        vec![object_value.value],
        Some(Immediate::Data(property_name)),
        PhpType::Bool,
        Op::PropInitialized.default_effects(),
        Some(expr.span),
    );
    let missing = ctx
        .builder
        .create_named_block("dimension.property.uninitialized", Vec::new());
    let present = ctx
        .builder
        .create_named_block("dimension.property.initialized", Vec::new());
    let merge = ctx
        .builder
        .create_named_block("dimension.property.merge", Vec::new());
    let result = ctx.declare_owned_hidden_temp(PhpType::Mixed);
    let initial = ctx.initialized_slots_snapshot();
    ctx.builder.terminate(Terminator::CondBr {
        cond: initialized.value,
        then_target: present,
        then_args: Vec::new(),
        else_target: missing,
        else_args: Vec::new(),
    });

    ctx.builder.position_at_end(missing);
    crate::ir_lower::ownership::release_if_owned(ctx, index_value, Some(index.span));
    crate::ir_lower::ownership::release_marked_normalized_cast_copies(
        ctx,
        index_value,
        Some(index.span),
    );
    release_owning_receiver_temporary(ctx, object_value, expr.span);
    let null = lower_boxed_null(ctx, expr);
    store_value_into_temp(ctx, &result, PhpType::Mixed, null, expr.span);
    branch_to(ctx, merge);
    let missing_slots = ctx.initialized_slots_snapshot();

    ctx.builder.position_at_end(present);
    ctx.restore_initialized_slots(initial.clone());
    let property_value = lower_property_get_from_value(
        ctx,
        object_value,
        property,
        Op::PropGet,
        expr,
    );
    let selected = if value_probes_offset_exists(ctx, property_value) {
        lower_array_access_object_probe_from_values(ctx, property_value, index_value, expr)
    } else {
        lower_array_access_from_values(ctx, property_value, index_value, index, expr, false, false)
    };
    store_silent_dimension_result(ctx, &result, selected, expr);
    branch_to(ctx, merge);
    let present_slots = ctx.initialized_slots_snapshot();

    ctx.builder.position_at_end(merge);
    ctx.restore_initialized_slots(merge_initialized_slots_for_expr(
        &initial,
        missing_slots,
        true,
        present_slots,
        true,
    ));
    take_owned_temp(ctx, &result, expr.span)
}

/// Stores a silent dimension read without turning its missing sentinel into a real scalar.
///
/// The property-initialization guard merges through boxed `Mixed` storage. Boxing a missing
/// typed string or scalar read directly would preserve its scalar tag and make `isset()` see a
/// value, while `??` would receive an empty string or sentinel payload. Test the typed result
/// first and publish a boxed PHP null on the missing path instead.
fn store_silent_dimension_result(
    ctx: &mut LoweringContext<'_, '_>,
    result: &str,
    selected: LoweredValue,
    expr: &Expr,
) {
    let is_null = ctx.emit_value(
        Op::IsNull,
        vec![selected.value],
        None,
        PhpType::Bool,
        Op::IsNull.default_effects(),
        Some(expr.span),
    );
    let missing = ctx
        .builder
        .create_named_block("dimension.value.missing", Vec::new());
    let present = ctx
        .builder
        .create_named_block("dimension.value.present", Vec::new());
    let merge = ctx
        .builder
        .create_named_block("dimension.value.merge", Vec::new());
    let initial = ctx.initialized_slots_snapshot();
    ctx.builder.terminate(Terminator::CondBr {
        cond: is_null.value,
        then_target: missing,
        then_args: Vec::new(),
        else_target: present,
        else_args: Vec::new(),
    });

    ctx.builder.position_at_end(missing);
    crate::ir_lower::ownership::release_if_owned(ctx, selected, Some(expr.span));
    let null = lower_boxed_null(ctx, expr);
    store_value_into_temp(ctx, result, PhpType::Mixed, null, expr.span);
    branch_to(ctx, merge);
    let missing_slots = ctx.initialized_slots_snapshot();

    ctx.builder.position_at_end(present);
    ctx.restore_initialized_slots(initial.clone());
    store_value_into_temp(ctx, result, PhpType::Mixed, selected, expr.span);
    branch_to(ctx, merge);
    let present_slots = ctx.initialized_slots_snapshot();

    ctx.builder.position_at_end(merge);
    ctx.restore_initialized_slots(merge_initialized_slots_for_expr(
        &initial,
        missing_slots,
        true,
        present_slots,
        true,
    ));
}

/// Lowers array access once the receiver is already evaluated.
pub(super) fn lower_array_access_from_value(
    ctx: &mut LoweringContext<'_, '_>,
    array_value: LoweredValue,
    index: &Expr,
    expr: &Expr,
    warn_on_missing: bool,
) -> LoweredValue {
    lower_array_access_from_value_with_null_preservation(ctx, array_value, index, expr, warn_on_missing, false)
}

/// Keeps scalar misses boxed at merge boundaries while ordinary typed reads retain their ABI.
pub(super) fn lower_array_access_from_value_with_null_preservation(
    ctx: &mut LoweringContext<'_, '_>,
    array_value: LoweredValue,
    index: &Expr,
    expr: &Expr,
    warn_on_missing: bool,
    preserve_null: bool,
) -> LoweredValue {
    let array_value = crate::ir_lower::ownership::persist_string_byte_view(
        ctx,
        array_value,
        Some(expr.span),
    );
    let (array_value, receiver_owner) = super::string_offset_owners::prepare_receiver(
        ctx, array_value, expr.span,
    );
    let mut pending_receiver = [array_value];
    let (index_value, receiver_pins) = super::lower_with_pending_owners(
        ctx,
        &mut pending_receiver,
        expr.span,
        |ctx| lower_expr(ctx, index),
    );
    let array_value = pending_receiver[0];
    let receiver_pins = if receiver_pins.is_empty() {
        super::pin_in_flight_owners(ctx, &[array_value.value], expr.span)
    } else {
        receiver_pins
    };
    lower_array_access_from_values_with_receiver_pins(
        ctx,
        array_value,
        index_value,
        index,
        expr,
        warn_on_missing,
        preserve_null,
        receiver_pins,
        receiver_owner,
    )
}

/// Reads an already evaluated receiver and key, preserving their normal read cleanup.
pub(crate) fn lower_array_access_from_values(
    ctx: &mut LoweringContext<'_, '_>,
    array_value: LoweredValue,
    index_value: LoweredValue,
    index: &Expr,
    expr: &Expr,
    warn_on_missing: bool,
    preserve_null: bool,
) -> LoweredValue {
    // Key coercion and missing-key warnings can invoke a throwing user handler. Keep an
    // owning intermediate receiver reachable until the read finishes; the normal release
    // below still retires it after the independent result has been stabilized.
    let (array_value, receiver_owner) = super::string_offset_owners::prepare_receiver(
        ctx, array_value, expr.span,
    );
    let receiver_pins = super::pin_in_flight_owners(ctx, &[array_value.value], expr.span);
    lower_array_access_from_values_with_receiver_pins(
        ctx,
        array_value,
        index_value,
        index,
        expr,
        warn_on_missing,
        preserve_null,
        receiver_pins,
        receiver_owner,
    )
}

/// Reads an evaluated receiver and key while preserving an owner published before key evaluation.
fn lower_array_access_from_values_with_receiver_pins(
    ctx: &mut LoweringContext<'_, '_>,
    array_value: LoweredValue,
    mut index_value: LoweredValue,
    index: &Expr,
    expr: &Expr,
    warn_on_missing: bool,
    preserve_null: bool,
    receiver_pins: Vec<super::PinnedInFlightOwner>,
    receiver_owner: Option<crate::ir::LocalSlotId>,
) -> LoweredValue {
    if !warn_on_missing && matches!(ctx.builder.value_php_type(array_value.value).codegen_repr(),
        PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::Void | PhpType::Never | PhpType::TaggedScalar)
    {
        super::unpin_in_flight_owners(ctx, receiver_pins, expr.span);
        crate::ir_lower::ownership::release_if_owned(ctx, index_value, Some(index.span));
        return lower_null(ctx, expr);
    }
    // A statically scalar receiver has no offsets: PHP warns
    // ("Trying to access array offset on <type>") and answers null. Handing the scalar to the
    // container runtime dereferenced its payload as a pointer and crashed the program (#2025).
    // Match the semantic PHP type, not its storage repr: `codegen_repr()` maps a resource to
    // `Int` and `false` to `Bool`, and the warning must name the type PHP names. Nullable
    // scalar receivers (`?int`) reach here through their non-null payload once null is
    // excluded, so they are covered by the same guard.
    let receiver_php = ctx.builder.value_php_type(array_value.value);
    // A nullable scalar receiver (`?int`) still holds a scalar payload on its non-null branch,
    // so it takes the same guard with a runtime null split (the null branch warns "on null").
    let scalar_receiver = match &receiver_php {
        PhpType::Union(items) => items
            .iter()
            .find(|ty| matches!(
                ty,
                PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::False | PhpType::Resource(_)
            ))
            .map(|ty| (ty.clone(), true)),
        ty @ (PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::False | PhpType::Resource(_)) => {
            Some((ty.clone(), false))
        }
        _ => None,
    };
    if let Some((scalar_ty, nullable)) = scalar_receiver {
        // An owned callable key is pinned across the warning (a user handler may throw) and
        // retired afterwards, exactly like the container read path pins it across its runtime
        // call. `release_coerced_source_if_owned` never releases a callable, so without this
        // the closure and its captures leaked per read (#2025 review).
        let callable_owner = if ctx.builder.value_php_type(index_value.value).codegen_repr()
            == PhpType::Callable
        {
            let (rooted, owner) = root_owned_call_operand(ctx, index_value, index.span);
            index_value = rooted;
            owner
        } else {
            None
        };
        if warn_on_missing {
            if nullable {
                let is_null = ctx.emit_value(
                    Op::IsNull,
                    vec![array_value.value],
                    None,
                    PhpType::Bool,
                    Op::IsNull.default_effects(),
                    Some(expr.span),
                );
                let null_block = ctx.builder.create_named_block("array.offset.null", Vec::new());
                let value_block = ctx.builder.create_named_block("array.offset.value", Vec::new());
                let done = ctx.builder.create_named_block("array.offset.split_done", Vec::new());
                ctx.builder.terminate(Terminator::CondBr {
                    cond: is_null.value,
                    then_target: null_block,
                    then_args: Vec::new(),
                    else_target: value_block,
                    else_args: Vec::new(),
                });
                ctx.builder.position_at_end(null_block);
                emit_scalar_offset_warning_text(ctx, "null", expr.span);
                branch_to(ctx, done);
                ctx.builder.position_at_end(value_block);
                emit_scalar_offset_warning(ctx, array_value, &scalar_ty, expr.span);
                branch_to(ctx, done);
                ctx.builder.position_at_end(done);
            } else {
                emit_scalar_offset_warning(ctx, array_value, &scalar_ty, expr.span);
            }
        }
        let result = lower_expr(ctx, &Expr::new(ExprKind::Null, expr.span));
        super::unpin_in_flight_owners(ctx, receiver_pins, expr.span);
        if let Some(owner) = callable_owner {
            retire_owned_call_operand(ctx, owner, index.span);
        } else {
            release_coerced_source_if_owned(ctx, index_value, Some(index.span));
        }
        if let Some(owner) = receiver_owner {
            return super::string_offset_owners::finish_read(ctx, result, owner, expr.span);
        }
        return stabilize_borrowed_result_and_release_receiver(ctx, array_value, result, expr.span);
    }
    let op = match array_value.ir_type {
        IrType::Heap(IrHeapKind::Array) => {
            // Nullable scalar keys carry an inline tag. Preserve null as the empty-string
            // key instead of coercing its payload to integer zero before the runtime lookup.
            if index_value.ir_type == IrType::TaggedScalar {
                index_value = ctx.box_value_as_mixed(index_value, PhpType::Mixed, Some(index.span));
            }
            let index_ty = lowered_index_expr_key_type(ctx, index, index_value.value);
            // A genuinely boxed Mixed key is materialized by array codegen. Do not coerce it
            // here: string keys would become integer zero, while checked integer loop counters
            // use I64 and therefore still take the ordinary coercion path below.
            let index_is_mixed = matches!(index_value.ir_type, IrType::Heap(IrHeapKind::Mixed));
            if index_is_mixed {
                if warn_on_missing {
                    Op::ArrayGet
                } else {
                    Op::ArrayGetSilent
                }
            } else if index_ty == PhpType::Int {
                index_value = coerce_array_key_to_int_at_span(ctx, index_value, Some(index.span), false);
                if warn_on_missing {
                    Op::ArrayGet
                } else {
                    Op::ArrayGetSilent
                }
            } else {
                // String or Mixed key on indexed storage: use the mixed-key
                // runtime read path (mirrors Op::ArraySetMixedKey for writes).
                if warn_on_missing {
                    Op::ArrayGetMixedKey
                } else {
                    Op::ArrayGetMixedKeySilent
                }
            }
        }
        IrType::Heap(IrHeapKind::Hash) => {
            if warn_on_missing {
                Op::HashGet
            } else {
                Op::HashGetSilent
            }
        }
        IrType::Heap(IrHeapKind::Buffer) => {
            index_value = coerce_to_int_at_span(ctx, index_value, Some(index.span));
            Op::BufferGet
        }
        IrType::Str => {
            // PHP fetches a boxed variable again after its cast warning handler returns.
            let reload_boxed_variable = matches!(index.kind, ExprKind::Variable(_))
                && matches!(index_value.ir_type, IrType::Heap(IrHeapKind::Mixed | IrHeapKind::Union));
            index_value = if index_value.ir_type == IrType::F64 {
                ctx.emit_value(
                    Op::FToI,
                    vec![index_value.value],
                    Some(Immediate::Bool(true)),
                    PhpType::Int,
                    Op::FToI.default_effects() | Effects::MAY_WARN,
                    Some(index.span),
                )
            } else {
                coerce_string_offset_to_int(ctx, index_value, index.span)
            };
            if reload_boxed_variable {
                let current_index = lower_expr(ctx, index);
                index_value = coerce_to_int_at_span(ctx, current_index, Some(index.span));
            }
            Op::StrCharAt
        }
        _ => Op::RuntimeCall,
    };
    let mut result_type = array_access_result_type(ctx, array_value.value, op, expr);
    if preserve_null
        && matches!(op, Op::ArrayGet | Op::ArrayGetSilent | Op::HashGet | Op::HashGetSilent)
        && matches!(result_type.codegen_repr(),
            PhpType::Int | PhpType::Bool | PhpType::False | PhpType::Float | PhpType::Str | PhpType::Callable)
    {
        // The boxed getter distinguishes a miss before scalar conversion destroys its marker.
        // Object/container getters already preserve null and retain their typed fast paths.
        result_type = PhpType::Mixed;
    }
    let index_owner = if op == Op::RuntimeCall
        && ctx.builder.value_php_type(index_value.value).codegen_repr() == PhpType::Callable
    {
        let (rooted, owner) = root_owned_call_operand(ctx, index_value, index.span);
        index_value = rooted;
        owner
    } else { None };
    // Native dimension syntax is distinct from explicit ArrayAccess method calls, even
    // when a nullable subclass implements that interface and overrides offsetGet.
    let native_method = (op == Op::RuntimeCall).then(|| {
        native_dimension_method_for_type(ctx, &ctx.builder.value_php_type(array_value.value),
            elephc_builtin_contract::ObjectDimension::Get)
    }).flatten();
    if native_method.is_some() {
        index_value.value = claim_owned_string_operand(ctx, index_value.value, index.span);
    }
    let is_string_key = (matches!(op, Op::HashGet | Op::HashGetSilent
        | Op::ArrayGetMixedKey | Op::ArrayGetMixedKeySilent) || native_method.is_some())
        && ctx.builder.value_php_type(index_value.value).codegen_repr() == PhpType::Str;
    let owns_string_key = is_string_key && ctx.value_is_owning_temporary(index_value);
    // A later foreach can make this local read own a detached string copy. Cleanup is
    // provisional until final storage is known; unwind pins still require an independent owner.
    let release_string_key = is_string_key && ctx.value_needs_release_after_use(index_value);
    let key_pins = if owns_string_key || native_method.is_some() {
        // A native getter can throw before the existing key cleanup, including on a null path.
        super::pin_in_flight_owners(ctx, &[index_value.value], index.span)
    } else { Vec::new() };
    let result = if let Some(method) = native_method {
        lower_native_dimension_read(ctx, array_value, index_value, method, warn_on_missing,
            result_type, expr)
    } else {
        let mut operands = vec![array_value.value, index_value.value];
        if op == Op::RuntimeCall {
            let warning = emit_bool_literal(ctx, warn_on_missing, Some(expr.span));
            operands.push(warning.value);
        }
        ctx.emit_value(op, operands,
            (op == Op::StrCharAt).then_some(Immediate::Bool(warn_on_missing)),
            result_type, op.default_effects(), Some(expr.span))
    };
    if op == Op::StrCharAt {
        // The backend returns a view into the receiver. The common stabilization below
        // must copy that byte before an owning receiver can be retired (issue #1908).
        ctx.builder.set_value_ownership(result.value, Ownership::Borrowed);
    }
    super::unpin_in_flight_owners(ctx, key_pins, index.span);
    super::unpin_in_flight_owners(ctx, receiver_pins, expr.span);
    // An owning boxed index temporary (e.g. `$B[$i + 1]` on the mixed-key read
    // path) is consumed by the read without any runtime refcount operation on
    // the key, and the result is freshly allocated storage that never aliases
    // it — release it here or it leaks per read (issue #500). Int-coerced
    // index paths rebound `index_value` to a non-owning raw cast, so the
    // owning-temporary gate makes this a no-op for them.
    if let Some(owner) = index_owner {
        guard_descriptor_container(ctx, result, expr.span);
        retire_owned_call_operand(ctx, owner, expr.span);
        ctx.unguard_call_argument(result.value, expr.span);
    } else {
        release_coerced_source_if_owned(ctx, index_value, Some(index.span));
        let normalized_copy = ctx.builder.value_defining_instruction(index_value.value)
            .is_some_and(|producer| producer.op == Op::StrPersist
                && producer.immediate == Some(Immediate::Bool(true)));
        if release_string_key && !normalized_copy {
            // Indexed, hash and native reads never retain the key. Ternaries and calls can own
            // ordinary string keys independently of the normalized-cast copies below.
            crate::ir_lower::ownership::release_if_owned(ctx, index_value, Some(index.span));
        }
        // A string key is not a coerced Mixed/array source, so the call above
        // leaves a normalized `(string)` copy alive after `hash_get_silent`.
        crate::ir_lower::ownership::release_marked_normalized_cast_copies(
            ctx, index_value, Some(index.span),
        );
    }
    // Array access consumes an owning receiver produced by an earlier read,
    // call, or one-shot temp. Preserve borrowed string/callable payloads before
    // dropping that receiver; boxed and retained container reads are already
    // independent and must not be acquired twice.
    if let Some(owner) = receiver_owner {
        return super::string_offset_owners::finish_read(ctx, result, owner, expr.span);
    }
    stabilize_borrowed_result_and_release_receiver(ctx, array_value, result, expr.span)
}

/// Emits PHP's warning for a scalar array-offset receiver, naming its runtime type.
///
/// A bool receiver names the current value (`on true` / `on false`), so it needs a runtime
/// split; the other scalar types have one fixed message.
fn emit_scalar_offset_warning(
    ctx: &mut LoweringContext<'_, '_>,
    receiver: LoweredValue,
    php_type: &PhpType,
    span: Span,
) {
    let fixed = match php_type {
        PhpType::Int => Some("int"),
        PhpType::Float => Some("float"),
        PhpType::Resource(_) => Some("resource"),
        PhpType::False => Some("false"),
        _ => None,
    };
    if let Some(type_name) = fixed {
        emit_scalar_offset_warning_text(ctx, type_name, span);
        return;
    }
    let truth = ctx.emit_value(
        Op::IsTruthy,
        vec![receiver.value],
        None,
        PhpType::Bool,
        Op::IsTruthy.default_effects(),
        Some(span),
    );
    let true_block = ctx.builder.create_named_block("array.offset.true", Vec::new());
    let false_block = ctx.builder.create_named_block("array.offset.false", Vec::new());
    let done = ctx.builder.create_named_block("array.offset.done", Vec::new());
    ctx.builder.terminate(Terminator::CondBr {
        cond: truth.value,
        then_target: true_block,
        then_args: Vec::new(),
        else_target: false_block,
        else_args: Vec::new(),
    });
    ctx.builder.position_at_end(true_block);
    emit_scalar_offset_warning_text(ctx, "true", span);
    branch_to(ctx, done);
    ctx.builder.position_at_end(false_block);
    emit_scalar_offset_warning_text(ctx, "false", span);
    branch_to(ctx, done);
    ctx.builder.position_at_end(done);
}

/// Emits the fixed, error-reporting-aware PHP warning for one scalar receiver type name.
fn emit_scalar_offset_warning_text(
    ctx: &mut LoweringContext<'_, '_>, type_name: &str, span: Span,
) {
    let message = lower_expr(
        ctx,
        &Expr::new(
            ExprKind::StringLiteral(format!(
                "Warning: Trying to access array offset on {}\n",
                type_name
            )),
            span,
        ),
    );
    ctx.emit_void(
        Op::RuntimeCall,
        vec![message.value],
        Some(Immediate::RuntimeCall(crate::ir::RuntimeCallTarget::WriteDiagnostic)),
        crate::ir_lower::effects_lookup::runtime_effects(),
        Some(span),
    );
    crate::ir_lower::ownership::release_if_owned(ctx, message, Some(span));
}

/// Keeps null offset reads on the ordinary warning path and dispatches non-null native syntax.
fn lower_native_dimension_read(
    ctx: &mut LoweringContext<'_, '_>, object: LoweredValue, index: LoweredValue,
    method: &str, warn: bool, result_type: PhpType, expr: &Expr,
) -> LoweredValue {
    let class = singular_object_class(&ctx.builder.value_php_type(object.value))
        .filter(|(_, nullable)| *nullable).map(|(class, _)| class.to_string());
    let Some(class) = class else {
        return emit_native_dimension_read(ctx, object, index, method, result_type, expr);
    };
    let absent = ctx.builder.create_named_block("dimension.read.null", vec![]);
    let present = ctx.builder.create_named_block("dimension.read.present", vec![]);
    let merge = ctx.builder.create_named_block("dimension.read.merge", vec![]);
    let temp = ctx.declare_owned_hidden_temp(result_type.clone());
    let slot = ctx.local_slots[&temp];
    register_owned_call_operand(ctx, slot, expr.span);
    let initial = ctx.initialized_slots_snapshot();
    let condition = ctx.emit_value(Op::IsNull, vec![object.value], None, PhpType::Bool,
        Op::IsNull.default_effects(), Some(expr.span));
    ctx.builder.terminate(Terminator::CondBr { cond: condition.value,
        then_target: absent, then_args: vec![], else_target: present, else_args: vec![] });
    ctx.builder.position_at_end(absent);
    let warning = emit_bool_literal(ctx, warn, Some(expr.span));
    // Erase the nullable interface type on this proven-null branch so RuntimeCall cannot
    // redispatch through an ArrayAccess vtable with a null object payload.
    let null = ctx.emit_value(Op::Borrow, vec![object.value], None, PhpType::Mixed,
        Op::Borrow.default_effects(), Some(expr.span));
    ctx.builder.set_value_ownership(null.value, Ownership::Borrowed);
    let value = ctx.emit_value(Op::RuntimeCall, vec![null.value, index.value, warning.value],
        None, result_type.clone(), Op::RuntimeCall.default_effects(), Some(expr.span));
    store_value_into_temp(ctx, &temp, result_type.clone(), value, expr.span);
    branch_to(ctx, merge);
    let absent_slots = ctx.initialized_slots_snapshot();
    ctx.builder.position_at_end(present);
    ctx.restore_initialized_slots(initial.clone());
    let target = PhpType::Object(class);
    let receiver = ctx.emit_owned_value(Op::MixedUnbox, vec![object.value], None, target.clone(),
        Op::mixed_unbox_effects(&target), Some(expr.span));
    let receiver_pins = pin_in_flight_owners(ctx, &[receiver.value], expr.span);
    let value = emit_native_dimension_read(ctx, receiver, index, method, result_type.clone(), expr);
    store_value_into_temp(ctx, &temp, result_type, value, expr.span);
    unpin_in_flight_owners(ctx, receiver_pins, expr.span);
    crate::ir_lower::ownership::release_if_owned(ctx, receiver, Some(expr.span));
    branch_to(ctx, merge);
    let present_slots = ctx.initialized_slots_snapshot();
    ctx.builder.position_at_end(merge);
    ctx.restore_initialized_slots(merge_initialized_slots_for_expr(&initial,
        absent_slots, true, present_slots, true));
    unregister_owned_call_operand(ctx, slot, expr.span);
    take_owned_temp(ctx, &temp, expr.span)
}

/// Calls a native dimension adapter while protecting its hidden argument owners during unwind.
fn emit_native_dimension_read(
    ctx: &mut LoweringContext<'_, '_>, object: LoweredValue, index: LoweredValue,
    method: &str, result_type: PhpType, expr: &Expr,
) -> LoweredValue {
    let mut operands = vec![object.value, index.value];
    let signature = ctx.classes.get("SimpleXMLElement")
        .and_then(|class| class.methods.get(method)).cloned();
    let extra = object_operators::append_hidden_arguments(ctx, signature.as_ref(),
        &mut operands, 1, expr);
    // Array lowering already protects the receiver; the new collectors need their own pins.
    let extra_values = extra.iter().map(|argument| argument.value).collect::<Vec<_>>();
    let pins = pin_in_flight_owners(ctx, &extra_values, expr.span);
    let name = ctx.intern_string(method);
    let result = ctx.emit_value(Op::MethodCall, operands, Some(Immediate::Data(name)),
        result_type, Op::MethodCall.default_effects(), Some(expr.span));
    unpin_in_flight_owners(ctx, pins, expr.span);
    for argument in extra {
        crate::ir_lower::ownership::release_if_owned(ctx, argument, Some(expr.span));
    }
    result
}

/// Converts a non-float string offset while preserving warnings for boxed float values.
fn coerce_string_offset_to_int(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    span: crate::span::Span,
) -> LoweredValue {
    if matches!(value.ir_type, IrType::Heap(IrHeapKind::Mixed | IrHeapKind::Union)) {
        let result = ctx.emit_value(
            Op::Cast,
            vec![value.value],
            Some(Immediate::StringOffsetCast),
            PhpType::Int,
            Op::Cast.default_effects(),
            Some(span),
        );
        release_coerced_source_if_owned(ctx, value, Some(span));
        result
    } else {
        coerce_to_int_at_span(ctx, value, Some(span))
    }
}

/// Lowers nullable indexing while preserving offset evaluation and ordinary warning behavior.
pub(super) fn lower_nullable_array_access(
    ctx: &mut LoweringContext<'_, '_>,
    array_value: LoweredValue,
    index: &Expr,
    expr: &Expr,
    warn_on_missing: bool,
) -> LoweredValue {
    let is_null = ctx.emit_value(
        Op::IsNull,
        vec![array_value.value],
        None,
        PhpType::Bool,
        Op::IsNull.default_effects(),
        Some(expr.span),
    );
    let result_type = PhpType::Mixed;
    let temp_name = ctx.declare_owned_hidden_temp(result_type.clone());
    let null_block = ctx
        .builder
        .create_named_block("nullable.index.null", Vec::new());
    let read_block = ctx
        .builder
        .create_named_block("nullable.index.read", Vec::new());
    let merge = ctx
        .builder
        .create_named_block("nullable.index.merge", Vec::new());
    ctx.builder.terminate(Terminator::CondBr {
        cond: is_null.value,
        then_target: null_block,
        then_args: Vec::new(),
        else_target: read_block,
        else_args: Vec::new(),
    });

    ctx.builder.position_at_end(null_block);
    // Undefined roots and native nullable containers may carry a raw null word, not a Mixed
    // cell. The getter's dynamic ABI requires a real boxed null while evaluating the offset
    // and delivering its ordinary/silent warning. A proven-null source has no destructor,
    // so retire its owner first and protect the canonical receiver across throwing user code.
    release_owning_receiver_temporary(ctx, array_value, expr.span);
    let null_receiver = lower_boxed_null(ctx, expr);
    // This pin covers only offset evaluation: the shared read publishes its own receiver
    // record, and two live records over one reference would release it twice on a throw.
    let pins = crate::ir_lower::expr::pin_in_flight_owners(ctx, &[null_receiver.value], expr.span);
    let index_value = lower_expr(ctx, index);
    crate::ir_lower::expr::unpin_in_flight_owners(ctx, pins, expr.span);
    let null_value = lower_array_access_from_values(
        ctx, null_receiver, index_value, index, expr, warn_on_missing, false,
    );
    store_value_into_temp(ctx, &temp_name, result_type.clone(), null_value, expr.span);
    branch_to(ctx, merge);

    ctx.builder.position_at_end(read_block);
    let read_value = lower_array_access_from_value(ctx, array_value, index, expr, warn_on_missing);
    store_value_into_temp(ctx, &temp_name, result_type, read_value, expr.span);
    branch_to(ctx, merge);

    ctx.builder.position_at_end(merge);
    take_owned_temp(ctx, &temp_name, expr.span)
}

/// Lowers a subscript read whose receiver has already been evaluated,
/// including the nullable-receiver guard. Used by the nested-assign parent
/// lowering when a receiver produced by a for-write chain turns out not to be
/// a boxed Mixed cell (e.g. ArrayAccess object intermediates, issue #555).
pub(crate) fn lower_array_access_from_lowered_receiver(
    ctx: &mut LoweringContext<'_, '_>,
    receiver: LoweredValue,
    index: &Expr,
    expr: &Expr,
) -> LoweredValue {
    if value_is_nullable(ctx, receiver.value) {
        return lower_nullable_array_access(ctx, receiver, index, expr, true);
    }
    lower_array_access_from_value(ctx, receiver, index, expr, true)
}

/// Returns the statically-known key type for an array index expression.
/// Used to decide between Op::ArrayGet (int key) and Op::ArrayGetMixedKey.
pub(crate) fn index_expr_key_type(_ctx: &LoweringContext<'_, '_>, index: &Expr) -> PhpType {
    let ty = infer_expr_type_syntactic(index);
    normalized_array_key_type(index, ty)
}

/// Refines a read key's syntactic type from its lowered SSA value when it is definitely a string.
pub(super) fn lowered_index_expr_key_type(
    ctx: &LoweringContext<'_, '_>,
    index: &Expr,
    index_value: ValueId,
) -> PhpType {
    let syntactic = index_expr_key_type(ctx, index);
    if syntactic == PhpType::Int && ctx.builder.value_php_type(index_value) == PhpType::Str {
        return normalized_array_key_type(index, PhpType::Str);
    }
    syntactic
}

/// Refines an `isset` key from its lowered value, including boxed Mixed keys.
pub(super) fn isset_index_expr_key_type(
    ctx: &LoweringContext<'_, '_>,
    index: &Expr,
    index_value: ValueId,
) -> PhpType {
    let syntactic = index_expr_key_type(ctx, index);
    if syntactic != PhpType::Int {
        return syntactic;
    }
    let lowered = ctx.builder.value_php_type(index_value);
    if matches!(lowered.codegen_repr(), PhpType::TaggedScalar) {
        return syntactic;
    }
    match lowered {
        ty @ (PhpType::Str | PhpType::Mixed | PhpType::Union(_)) => {
            normalized_array_key_type(index, ty)
        }
        _ => syntactic,
    }
}

/// Returns the best PHP result type for a lowered array/string/hash access.
pub(super) fn array_access_result_type(
    ctx: &LoweringContext<'_, '_>,
    array: crate::ir::ValueId,
    op: Op,
    expr: &Expr,
) -> PhpType {
    match op {
        Op::StrCharAt => PhpType::Str,
        Op::ArrayGet | Op::ArrayGetSilent => match ctx.builder.value_php_type(array).codegen_repr() {
            PhpType::Array(elem_ty) => {
                array_access_element_result_type(normalize_value_php_type(*elem_ty))
            }
            _ => fallback_expr_type(expr),
        },
        Op::HashGet | Op::HashGetSilent => match ctx.builder.value_php_type(array).codegen_repr() {
            PhpType::AssocArray { value, .. } => {
                array_access_element_result_type(normalize_value_php_type(*value))
            }
            _ => fallback_expr_type(expr),
        },
        Op::BufferGet => match ctx.builder.value_php_type(array).codegen_repr() {
            PhpType::Buffer(elem_ty) => normalize_value_php_type(elem_ty.storage_value_type()),
            _ => fallback_expr_type(expr),
        },
        Op::RuntimeCall => array_access_runtime_call_result_type(ctx, array, expr),
        Op::ArrayGetMixedKey | Op::ArrayGetMixedKeySilent => PhpType::Mixed,
        _ => match ctx.builder.value_php_type(array).codegen_repr() {
            PhpType::Mixed | PhpType::Union(_) => PhpType::Mixed,
            _ => fallback_expr_type(expr),
        },
    }
}

/// Returns the materialized result type for a PHP array read, including miss-capable int reads.
///
/// A pointer element reads as `?ptr<T>`: the slot holds the bare word, a stored `null` is 0,
/// and a missing key reads as 0 too, so the read must keep PHP null in its type.
pub(crate) fn array_access_element_result_type(element_ty: PhpType) -> PhpType {
    if crate::codegen::sentinels::null_repr_is_tagged() && matches!(element_ty, PhpType::Int) {
        PhpType::TaggedScalar
    } else {
        crate::types::pointer_element_read_type(element_ty)
    }
}

/// Returns the EIR result type for object indexing routed through `ArrayAccess::offsetGet`.
pub(super) fn array_access_runtime_call_result_type(
    ctx: &LoweringContext<'_, '_>,
    array: crate::ir::ValueId,
    expr: &Expr,
) -> PhpType {
    let array_ty = ctx.builder.value_php_type(array);
    if let Some((class_name, _)) = singular_object_class(&array_ty) {
        return array_access_offset_get_return_type(ctx, class_name)
            .unwrap_or_else(|| fallback_expr_type(expr));
    }
    match array_ty.codegen_repr() {
        PhpType::Mixed => PhpType::Mixed,
        _ => fallback_expr_type(expr),
    }
}

/// Looks up the effective `offsetGet` return type for an ArrayAccess class.
pub(super) fn array_access_offset_get_return_type(
    ctx: &LoweringContext<'_, '_>,
    class_name: &str,
) -> Option<PhpType> {
    if crate::types::builtin_classes::has_native_dimensions(class_name, ctx.classes) {
        return Some(nullable_result_type(PhpType::Object(class_name.to_string())));
    }
    if !object_name_supports_dimensions_for_ir(ctx, class_name) {
        return None;
    }
    let method_key = php_symbol_key("offsetGet");
    class_method_return_type_for_ir(ctx, class_name, &method_key)
        .or_else(|| interface_method_return_type_for_ir(ctx, "ArrayAccess", &method_key))
        .map(normalize_value_php_type)
}

/// Returns true when a silent (`BP_VAR_IS`) read of a syntactic array receiver must ask
/// `offsetExists` before `offsetGet`, as php's standard dimension handler does.
pub(super) fn array_access_expr_probes_offset_exists(
    ctx: &LoweringContext<'_, '_>,
    array: &Expr,
) -> bool {
    let ty = super::array_cast_source::array_cast_source_type_for_ir(ctx, array);
    type_probes_offset_exists_for_ir(ctx, &ty) || type_probes_offset_exists_at_runtime(ctx, &ty)
}

/// Returns true when a syntactic array receiver is statically known as `ArrayAccess`.
pub(super) fn array_access_expr_satisfies_array_access(
    ctx: &LoweringContext<'_, '_>,
    array: &Expr,
) -> bool {
    let ty = super::array_cast_source::array_cast_source_type_for_ir(ctx, array);
    type_satisfies_array_access_for_ir(ctx, &ty)
}
