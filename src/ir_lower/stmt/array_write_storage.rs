//! Purpose:
//! Array push and indexed-array local storage normalization.
//!
//! Called from:
//! - `crate::ir_lower::stmt`.
//!
//! Key details:
//! - Preserves statement ordering, CFG shape, EIR effects, and ownership contracts.

use super::*;

/// Detaches a boxed local before a write can replace its array payload or modify shared cells.
/// Reference locals publish through the existing reference; value aliases keep the original box.
pub(in crate::ir_lower) fn load_array_local_for_write(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    span: Span,
) -> LoweredValue {
    let value = ctx.load_local_for_mutation(name, Some(span));
    let ty = ctx.builder.value_php_type(value.value);
    if ty.codegen_repr() != PhpType::Mixed
        || ctx.append_update_cell_aliases.contains(name)
    {
        return value;
    }
    let detached = ctx.emit_owned_value(
        Op::MixedClone,
        vec![value.value],
        None,
        ty.clone(),
        Op::MixedClone.default_effects(),
        Some(span),
    );
    ctx.store_call_argument_local(name, detached, ty, Some(span));
    ctx.load_local_for_mutation(name, Some(span))
}

/// Returns the container type an undefined local must be auto-vivified as, if this write is its
/// first binding. PHP creates an indexed array for `$undefined[$k] = $v`, with no undefined-read
/// diagnostic.
pub(super) fn auto_vivified_array_type(
    ctx: &LoweringContext<'_, '_>,
    name: &str,
) -> Option<PhpType> {
    if ctx.is_ref_bound_local(name) {
        return None;
    }
    // `unset($a)` (or `$a = null`) leaves a Void binding. PHP re-creates the variable on the
    // next array write; the fresh container is hash-backed because a reference element needs
    // tag-11 storage regardless of the key shape. Inside a loop the body is lowered once, so
    // the write must keep reading the slot the previous iteration published; the established
    // boxed path does that in place, while this first-binding branch would allocate a fresh
    // hash on every iteration and drop the earlier entries.
    if ctx.local_type(name).codegen_repr() == PhpType::Void {
        return Some(PhpType::AssocArray {
            key: Box::new(PhpType::Mixed),
            value: Box::new(PhpType::Mixed),
        });
    }
    if let Some(slot) = ctx.local_slots.get(name).copied() {
        if ctx.slot_is_initialized(slot) {
            return None;
        }
    }
    match ctx.local_type(name).codegen_repr() {
        PhpType::Array(_) | PhpType::AssocArray { .. } => Some(ctx.local_type(name)),
        _ => None,
    }
}

/// Builds the empty container an undefined array local starts from. It is stored only after the
/// offset and value expressions have run, matching PHP's evaluation order when they throw.
pub(super) fn empty_auto_vivified_container(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    ty: &PhpType,
    span: Span,
) -> LoweredValue {
    // The raw load is zero (or the in-band null sentinel after `unset()`) while the variable
    // is unbound; the runtime helper allocates only in that case, so a loop body does not
    // reset a container created by an earlier iteration.
    // only in that case, so a loop body does not reset a container created by an earlier
    // iteration.
    let target = if ctx.local_type(name).codegen_repr() == PhpType::Void {
        crate::ir::RuntimeCallTarget::AutoVivifyHash
    } else if matches!(ty.codegen_repr(), PhpType::AssocArray { .. }) {
        crate::ir::RuntimeCallTarget::AutoVivifyHash
    } else {
        crate::ir::RuntimeCallTarget::AutoVivifyArray
    };
    if ctx.local_type(name).codegen_repr() == PhpType::Void {
        // A killed binding has no container slot yet (an abandoned `unset()` removes it).
        // Create one at the container's own type so this load and the loop's back-edge read
        // the word a previous iteration published, then read that word as the container.
        if !ctx.local_slots.contains_key(name) {
            ctx.declare_local(name, ty.clone());
        }
        let loaded = ctx.load_local_mutation_as(name, ty.clone(), Some(span));
        return ctx.emit_value(
            Op::RuntimeCall,
            vec![loaded.value],
            Some(Immediate::RuntimeCall(target)),
            ty.clone(),
            crate::ir_lower::effects_lookup::runtime_effects(),
            Some(span),
        );
    }
    let loaded = ctx.load_local(name, Some(span));
    ctx.emit_value(
        Op::RuntimeCall,
        vec![loaded.value],
        Some(Immediate::RuntimeCall(target)),
        ty.clone(),
        crate::ir_lower::effects_lookup::runtime_effects(),
        Some(span),
    )
}

/// Stores the auto-vivified container into its local and returns the reloaded write receiver.
pub(super) fn publish_auto_vivified_container(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    value: LoweredValue,
    ty: PhpType,
    span: Span,
) -> LoweredValue {
    // A loop iteration may publish the same hash pointer the slot already holds. The store's
    // retain/release pair cancels for that case (and releases the previous container when a
    // fresh one was allocated), so the writer below still owns one balanced reference.
    ctx.store_call_argument_local(name, value, ty, Some(span));
    ctx.load_local_for_mutation(name, Some(span))
}

/// Publishes an auto-vivified container after the write operands ran.
///
/// The container captured before operand evaluation is stale when a value or key expression
/// binds the destination (`$a[0] = count($a = [10, 20])`). Re-read the slot instead: the
/// auto-vivify helper returns the assigned container while it is bound and allocates a fresh
/// empty one only while it is still unbound.
pub(super) fn publish_current_auto_vivified_container(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    stale: LoweredValue,
    ty: PhpType,
    span: Span,
) -> LoweredValue {
    crate::ir_lower::ownership::release_if_owned(ctx, stale, Some(span));
    // The operands may have changed the kind of container bound to the local
    // (`$a = null; $a[0] = count($a = [10, 20])` binds a packed array over a killed slot).
    // Auto-vivify against the CURRENT storage type so the helper and the writer agree.
    let current_ty = match ctx.local_type(name).codegen_repr() {
        PhpType::Array(_) | PhpType::AssocArray { .. } => ctx.local_type(name),
        _ => ty,
    };
    let current = empty_auto_vivified_container(ctx, name, &current_ty, span);
    publish_auto_vivified_container(ctx, name, current, current_ty, span)
}

/// Lowers `$array[] = value`.
pub(super) fn lower_array_push(ctx: &mut LoweringContext<'_, '_>, array: &str, value: &Expr, span: Span) {
    if super::native_reference_mutations::lower(ctx, array, span,
        |ctx| lower_array_push_inner(ctx, array, value, span)) { return; }
    lower_array_push_inner(ctx, array, value, span);
}

/// Emits one append after native reference layout dispatch has selected its writable view.
fn lower_array_push_inner(ctx: &mut LoweringContext<'_, '_>, array: &str, value: &Expr, span: Span) {
    let receiver = Expr::new(ExprKind::Variable(array.into()), span);
    if crate::ir_lower::expr::lower_weak_map_denied_append(ctx, &receiver, value, span) { return; }
    // Value first, container second: see `lower_array_assign` for the stale-pointer failure.
    let value_span = value.span;
    let value = lower_array_reference_or_value(ctx, value);
    if ctx.builder.insertion_block_is_terminated() {
        return;
    }
    // PHP selects the current append target after RHS effects, including reference writes.
    // Loading here also gives the ordinary parent guards the RHS-updated storage type.
    // Append's final-storage normalization mutates a bound box directly. Other indexed
    // writers still require the detached cell published by load_array_local_for_write.
    // PHP 8 auto-vivifies a missing variable on `$a[] = ...`. The checker admitted the
    // write, so declare a generic boxed array local before loading it for the append.
    // A `$GLOBALS['x']` alias has no slot of its own: it IS the global's storage, so seeding an
    // empty array here replaced the global's existing elements before the append.
    // A name whose binding was killed (`unset($a)`) is not seeded: the body of a loop is lowered
    // once, so the seed would allocate a fresh array on every iteration. The auto-vivify below
    // creates the container only while the slot is still unbound and keeps the one the previous
    // iteration published.
    if !ctx.has_local_slot(array)
        && !ctx.is_ref_bound_local(array)
        && !crate::globals_array::is_alias(array)
        && ctx.local_type(array).codegen_repr() != PhpType::Void
    {
        let array_ty = PhpType::Array(Box::new(PhpType::Mixed));
        ctx.declare_local(array, array_ty.clone());
        let empty = ctx.emit_value(
            Op::ArrayNew,
            Vec::new(),
            Some(crate::ir::Immediate::Capacity(0)),
            array_ty.clone(),
            Op::ArrayNew.default_effects(),
            Some(span),
        );
        ctx.store_local(array, empty, array_ty, Some(span));
    }
    let array_value = if let Some(ty) = auto_vivified_array_type(ctx, array) {
        let empty = empty_auto_vivified_container(ctx, array, &ty, span);
        publish_auto_vivified_container(ctx, array, empty, ty, span)
    } else if ctx.is_ref_bound_local(array) {
        ctx.load_local_for_mutation(array, Some(span))
    } else {
        load_array_local_for_write(ctx, array, span)
    };
    let array_ty = ctx.builder.value_php_type(array_value.value);
    let value = ctx.retype_value_for_container_element(&array_ty, value, Some(span));
    // A boxed operand the checker typed as the payload this container stores is appended as
    // that payload; widening here is a storage change no checked consumer was compiled for.
    let value = match crate::ir_lower::expr::container_element_type(&array_ty) {
        Some(element) => crate::ir_lower::expr::project_element_value(
            ctx, value, value_span, None, Some(&element),
        ),
        None => value,
    };
    let value = coerce_declared_array_append(ctx, &array_ty, value, span);
    let pins = crate::ir_lower::expr::pin_in_flight_owners(
        ctx,
        &[array_value.value, value.value],
        span,
    );
    if !super::nested_write_guards::guard_array_push_parent(
        ctx,
        array_value,
        value,
        &pins,
        span,
    ) {
        return;
    }
    crate::ir_lower::expr::unpin_in_flight_owners(ctx, pins, span);
    let op = if array_value.ir_type == IrType::Heap(crate::ir::IrHeapKind::Array) {
        Op::ArrayPush
    } else if array_value.ir_type == IrType::Heap(crate::ir::IrHeapKind::Hash) {
        Op::HashAppend
    } else if array_value.ir_type == IrType::Heap(crate::ir::IrHeapKind::Mixed) {
        Op::MixedArrayAppend
    } else {
        Op::RuntimeCall
    };
    // A hash whose stamped value type cannot hold the appended value widens its storage first,
    // like the indexed path does; PHP's untyped arrays keep the runtime value (#1951).
    let (array_value, hash_storeback) = if op == Op::HashAppend {
        prepare_hash_local_write(ctx, array, array_value, value, span)
    } else {
        (array_value, None)
    };
    if op == Op::ArrayPush {
        let (array_value, updated_ty, needs_storeback) =
            if ref_bound_mixed_indexed_array_write(ctx, array, value) {
                (array_value, Some(ctx.local_type(array)), true)
            } else {
                prepare_indexed_array_local_write(ctx, array_value, value, span)
            };
        // A promotable `array<int>` local may already be hash storage: its append keeps the raw
        // integer under its own tag, as the typed reads of the promoted hash expect.
        let promotable = ctx.is_promotable_array_local(array)
            && matches!(ctx.builder.value_php_type(array_value.value).codegen_repr(),
                PhpType::Array(element) if element.codegen_repr() == PhpType::Int);
        ctx.emit_void(
            op,
            vec![array_value.value, value.value],
            promotable.then_some(crate::ir::Immediate::PromotableArray),
            op.default_effects(),
            Some(span),
        );
        let elem_ty = indexed_array_write_element_type(ctx, array_value, updated_ty.as_ref());
        finish_indexed_array_local_write(
            ctx,
            array,
            array_value,
            updated_ty,
            needs_storeback,
            span,
        );
        release_indexed_array_write_operand(ctx, elem_ty.as_ref(), value, span);
        return;
    }
    if super::native_dimension_append::lower(ctx, array_value, value, span, |ctx, array, value| {
        emit_array_append_operation(ctx, op, array, value, span);
    }) {
        crate::ir_lower::ownership::release_if_owned(ctx, value, Some(span));
        // A concrete object read from final Mixed storage owns its unboxed lease.
        // A boxed receiver still borrows its local/global cell after the append.
        if matches!(ctx.builder.value_php_type(array_value.value).codegen_repr(), PhpType::Object(_)) {
            crate::ir_lower::ownership::release_if_owned(ctx, array_value, Some(span));
        }
        return;
    }
    emit_array_append_operation(ctx, op, array_value, value, span);
    finish_hash_local_write(ctx, array, array_value, hash_storeback, span);
    // A boxed append TAKES OVER a call's string (`box_value_for_mixed_container`); releasing it
    // again freed what the array holds -- `$this->paths[$ns][] = rtrim($path, '/\\')` goes
    // through a hidden Mixed local and stored freed bytes.
    if op == Op::MixedArrayAppend {
        // `__rt_mixed_array_append` retains an already-boxed value for the container, so a
        // fresh Mixed box (a call result, or the cell of `$a[] = &$ref`) is still owed a release
        // here; without it every `$global[] = mixedCall()` / `$global[] = &$ref` leaked a box.
        let value_ty = ctx.builder.value_php_type(value.value).codegen_repr();
        if matches!(value_ty, PhpType::Mixed | PhpType::Union(_)) {
            if ctx.value_is_owning_temporary(value) {
                crate::ir_lower::ownership::release_if_owned(ctx, value, Some(span));
            }
        } else {
            super::array_write_core::release_string_copied_into_box(ctx, value, span);
        }
    } else if op == Op::RuntimeCall {
        super::array_write_core::release_object_offset_set_operand(ctx, value, span);
    } else {
        release_persisted_string_operand(ctx, value, span);
    }
}

/// Operands of the runtime call that appends `value` to an object receiver (`$o[] = $v`).
///
/// php runs `$obj[] = $v` as `$obj->offsetSet(null, $v)`. The two-operand form is the SPL
/// containers' native `append()`, which a user `ArrayAccess` class does not have: the backend
/// refused the push with "method call to unknown method Bag::append" (Doctrine's
/// `ArrayCollection`, league/commonmark's block parsers).
pub(super) fn object_push_operands(
    ctx: &mut LoweringContext<'_, '_>,
    receiver_ty: &PhpType,
    receiver: LoweredValue,
    value: LoweredValue,
    span: Span,
) -> Vec<crate::ir::ValueId> {
    if !push_goes_through_offset_set(ctx, receiver_ty) {
        return vec![receiver.value, value.value];
    }
    let null_key = ctx
        .builder
        .emit_with_effects(
            Op::ConstNull,
            Vec::new(),
            None,
            IrType::I64,
            PhpType::Void,
            Ownership::NonHeap,
            Op::ConstNull.default_effects(),
            Some(span),
        )
        .expect("const_null produces a value");
    vec![receiver.value, null_key, value.value]
}

/// Returns whether `$value[] = $v` on a value of this static type is `offsetSet(null, $v)`: an
/// `ArrayAccess` object other than the SPL containers the runtime backs directly, whose push
/// lowers to their native `append()`. Anything else keeps its existing lowering — an array or a
/// hash is written in place, and an object that is NOT `ArrayAccess` must still raise php's
/// "Cannot use object of type … as array".
fn push_goes_through_offset_set(ctx: &LoweringContext<'_, '_>, ty: &PhpType) -> bool {
    let PhpType::Object(class_name) = ty.codegen_repr() else {
        return false;
    };
    if !type_satisfies_array_access_for_ir(ctx, &ty.codegen_repr()) {
        return false;
    }
    !matches!(
        crate::names::php_symbol_key(class_name.trim_start_matches('\\')).as_str(),
        "arrayobject"
            | "arrayiterator"
            | "recursivearrayiterator"
            | "spldoublylinkedlist"
            | "splqueue"
            | "splstack"
    )
}

/// Passes a null offset to user ArrayAccess while preserving internal dimension handlers.
fn emit_array_append_operation(
    ctx: &mut LoweringContext<'_, '_>, op: Op, array: LoweredValue,
    value: LoweredValue, span: Span,
) {
    let user_array_access = op == Op::RuntimeCall
        && matches!(ctx.builder.value_php_type(array.value).codegen_repr(), PhpType::Object(name)
            if ctx.interfaces.contains_key(&name)
                || ctx.classes.get(&name).is_some_and(|info| !info.is_internal));
    let operands = if user_array_access {
        let null = ctx.builder.emit_const_null();
        vec![array.value, null, value.value]
    } else {
        vec![array.value, value.value]
    };
    ctx.emit_void(op, operands, None, op.default_effects(), Some(span));
}

/// Extracts an admitted value into a declared builder's scalar or callable element storage.
///
/// The checker separately proves the declared element, current receiver and stable RHS type
/// agree at this source point. An `int|float` contract is integer arithmetic appended to a
/// declared `array<int>`: `narrow_integer_arithmetic_append` stores its int and refuses an
/// overflowed float. Unknown or widening appends retain their previous semantics.
fn coerce_declared_array_append(
    ctx: &mut LoweringContext<'_, '_>, array_ty: &PhpType,
    value: LoweredValue, span: Span,
) -> LoweredValue {
    let Some(Some(element)) = ctx.array_append_element_types
        .get(&(ctx.loop_storage_scope.clone(), span)).cloned() else { return value; };
    let PhpType::Array(current) = array_ty.codegen_repr() else { return value; };
    if element.is_int_float_union() {
        return narrow_integer_arithmetic_append(ctx, &current, value, span);
    }
    let target = element.codegen_repr();
    if current.codegen_repr() != target { return value; }
    let source = ctx.builder.value_php_type(value.value).codegen_repr();
    if source != PhpType::Mixed { return value; }
    if target == PhpType::Callable && source == PhpType::Mixed {
        return coerce_typed_assign_value(ctx, value, &element, span);
    }
    if !matches!(target, PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::Str) {
        return value;
    }
    let result = ctx.emit_value(
        Op::Cast, vec![value.value],
        Some(Immediate::CastTarget(crate::ir_lower::context::value_ir_type(&target))),
        target, Op::Cast.default_effects(), Some(span),
    );
    // String casts detach their result; scalar casts cannot alias the source cell. Borrowed
    // loop-local boxes keep their owner, while independent temporary sources retire here.
    if ctx.value_needs_release_after_use(value) {
        crate::ir_lower::ownership::release_if_owned(ctx, value, Some(span));
    }
    result
}

/// Narrows integer arithmetic appended to a declared `array<int>` local to its `int` element.
///
/// The checker proved the value holds an int, the float overflow promoted it to, or `null` read
/// before a local's first store. An int is stored as is; anything else violates the declaration
/// and throws the `TypeError` eval raises for the same write (`Array write violates typed local
/// array<int>`), through the narrowing a declared `int` local uses, always strict: a generic
/// element contract binds no float, as in eval. A value in neither a box nor a float register (a
/// tagged `?int`, a `null`) is boxed first, so the narrowing reads its runtime tag. A value
/// already lowered as an `int`, or a receiver that is no longer `array<int>`, is left to the
/// ordinary append.
fn narrow_integer_arithmetic_append(
    ctx: &mut LoweringContext<'_, '_>, current: &PhpType,
    value: LoweredValue, span: Span,
) -> LoweredValue {
    if current.codegen_repr() != PhpType::Int {
        return value;
    }
    let value = match ctx.builder.value_php_type(value.value).codegen_repr() {
        PhpType::Int => return value,
        PhpType::Mixed | PhpType::Float => value,
        _ => ctx.box_value_as_mixed(value, PhpType::Mixed, Some(span)),
    };
    crate::ir_lower::expr::narrow_to_typed_local_int(
        ctx, value, "Array write violates typed local array<int>", true, span,
    )
}

/// Prepares an indexed-array local for an offset assignment.
pub(super) fn prepare_indexed_array_local_set(
    ctx: &mut LoweringContext<'_, '_>,
    array_value: LoweredValue,
    value: LoweredValue,
    span: Span,
) -> (LoweredValue, Option<PhpType>, bool) {
    let current_ty = ctx.builder.value_php_type(array_value.value);
    let value_ty = ctx.builder.value_php_type(value.value);
    if indexed_object_write_keeps_element(ctx, &current_ty, &value_ty) {
        return (array_value, None, false);
    }
    if indexed_array_refcounted_set_needs_mixed_conversion(&current_ty, &value_ty) {
        let updated_ty = PhpType::Array(Box::new(PhpType::Mixed));
        let converted = ctx.emit_value(
            Op::ArrayToMixed,
            vec![array_value.value],
            None,
            updated_ty.clone(),
            Op::ArrayToMixed.default_effects(),
            Some(span),
        );
        return (converted, Some(updated_ty), true);
    }
    prepare_indexed_array_local_write(ctx, array_value, value, span)
}

/// Coerces miss-capable scalar reads before writing them into a concrete indexed-array slot.
pub(super) fn coerce_indexed_array_set_value(
    ctx: &mut LoweringContext<'_, '_>,
    array_ty: &PhpType,
    value: LoweredValue,
    span: Option<Span>,
) -> LoweredValue {
    match array_ty.codegen_repr() {
        PhpType::Array(elem_ty)
            if elem_ty.codegen_repr() == PhpType::Int
                && matches!(
                    ctx.builder.value_php_type(value.value).codegen_repr(),
                    PhpType::Mixed | PhpType::TaggedScalar | PhpType::Union(_)
                ) =>
        {
            coerce_owned_box_to_int(ctx, value, span)
        }
        _ => value,
    }
}

/// Coerces a boxed or nullable value to `int` and releases the source when it is a fresh
/// temporary (`$a[0] + 1` over an `int|null` element boxes its sum): the int is all the write
/// keeps, and the box leaked one cell per write. A value still owned elsewhere is left alone.
fn coerce_owned_box_to_int(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    span: Option<Span>,
) -> LoweredValue {
    let is_fresh = ctx.value_is_owning_temporary(value);
    let coerced = coerce_to_int(ctx, value, span);
    if is_fresh && coerced.value != value.value {
        crate::ir_lower::ownership::release_if_owned(ctx, value, span);
    }
    coerced
}

/// Returns true when a refcounted indexed-array assignment should use Mixed slots.
pub(super) fn indexed_array_refcounted_set_needs_mixed_conversion(
    current_ty: &PhpType,
    value_ty: &PhpType,
) -> bool {
    let PhpType::Array(elem_ty) = current_ty.codegen_repr() else {
        return false;
    };
    let elem_ty = elem_ty.codegen_repr();
    let value_ty = value_ty.codegen_repr();
    elem_ty != value_ty
        && elem_ty != PhpType::Mixed
        && elem_ty.is_refcounted()
        && value_ty.is_refcounted()
}

/// Converts typed indexed arrays to Mixed when a local write would make them heterogeneous.
pub(in crate::ir_lower) fn prepare_indexed_array_local_write(
    ctx: &mut LoweringContext<'_, '_>,
    array_value: LoweredValue,
    value: LoweredValue,
    span: Span,
) -> (LoweredValue, Option<PhpType>, bool) {
    let current_ty = ctx.builder.value_php_type(array_value.value);
    let value_ty = ctx.builder.value_php_type(value.value);
    if indexed_object_write_keeps_element(ctx, &current_ty, &value_ty) {
        return (array_value, None, false);
    }
    let Some(updated_ty) = indexed_array_write_updated_type(current_ty.clone(), value_ty) else {
        return (array_value, None, false);
    };
    if !indexed_array_write_needs_mixed_conversion(&current_ty, &updated_ty) {
        return (array_value, Some(updated_ty), false);
    }
    let converted = ctx.emit_value(
        Op::ArrayToMixed,
        vec![array_value.value],
        None,
        updated_ty.clone(),
        Op::ArrayToMixed.default_effects(),
        Some(span),
    );
    (converted, Some(updated_ty), true)
}

/// Returns whether an object write keeps an indexed array's declared object element type.
///
/// Every object element is one counted object pointer whatever its class, so storing an
/// instance of the element class, of a subclass, or of a class implementing the element
/// interface is a safe upcast: the slots keep their layout and the array keeps its element
/// view instead of being boxed into `mixed` slots. Wider, sibling or unrelated classes still
/// widen. The checker's loop-storage join (`types::checker::loop_storage`) applies the same
/// nominal rule, so both layers agree on when a builder's storage changes.
fn indexed_object_write_keeps_element(
    ctx: &LoweringContext<'_, '_>, current_ty: &PhpType, value_ty: &PhpType,
) -> bool {
    let PhpType::Array(element) = current_ty.codegen_repr() else { return false; };
    let (PhpType::Object(element), PhpType::Object(value)) =
        (element.codegen_repr(), value_ty.codegen_repr()) else { return false; };
    crate::ir_lower::expr::object_class_is_a(ctx, &value, &element)
}

/// Returns the widened storage when a stamped hash value type cannot hold `value_ty`.
///
/// PHP's untyped arrays keep the runtime value, so a value the stamp cannot represent widens
/// the storage to `Mixed` values — the hash analogue of `indexed_array_write_updated_type`.
fn assoc_array_write_updated_type(storage: &PhpType, value_ty: &PhpType) -> Option<PhpType> {
    let PhpType::AssocArray { key, value } = storage.codegen_repr() else {
        return None;
    };
    if value.codegen_repr() == PhpType::Mixed || value.codegen_repr() == value_ty.codegen_repr() {
        return None;
    }
    Some(PhpType::AssocArray {
        key,
        value: Box::new(PhpType::Mixed),
    })
}

/// Converts a typed hash to Mixed values when a local write would make it heterogeneous.
pub(in crate::ir_lower) fn prepare_hash_local_write(
    ctx: &mut LoweringContext<'_, '_>,
    array: &str,
    array_value: LoweredValue,
    value: LoweredValue,
    span: Span,
) -> (LoweredValue, Option<PhpType>) {
    let current_ty = ctx.builder.value_php_type(array_value.value);
    let value_ty = ctx.builder.value_php_type(value.value);
    let Some(updated_ty) = assoc_array_write_updated_type(&current_ty, &value_ty) else {
        return (array_value, None);
    };
    // `HashToMixed` consumes its input owner and a reference-bound local's load is borrowed,
    // so acquire the shared cell first (mirrors the typed-foreach conversion).
    let array_value = if ctx.is_ref_bound_local(array) {
        crate::ir_lower::ownership::acquire_if_refcounted(ctx, array_value, Some(span))
    } else {
        array_value
    };
    let converted = ctx.emit_value(
        Op::HashToMixed,
        vec![array_value.value],
        None,
        updated_ty.clone(),
        Op::HashToMixed.default_effects(),
        Some(span),
    );
    (converted, Some(updated_ty))
}

/// Updates local type facts and emits explicit storeback for a converted hash write.
pub(in crate::ir_lower) fn finish_hash_local_write(
    ctx: &mut LoweringContext<'_, '_>,
    array: &str,
    array_value: LoweredValue,
    updated_ty: Option<PhpType>,
    span: Span,
) {
    if let Some(updated_ty) = updated_ty {
        ctx.store_mutated_local(array, array_value, updated_ty, Some(span));
    }
}

/// Updates local type facts and emits explicit storeback for converted array writes.
pub(in crate::ir_lower) fn finish_indexed_array_local_write(
    ctx: &mut LoweringContext<'_, '_>,
    array: &str,
    array_value: LoweredValue,
    updated_ty: Option<PhpType>,
    needs_storeback: bool,
    span: Span,
) {
    let Some(updated_ty) = updated_ty else {
        return;
    };
    if needs_storeback {
        ctx.store_mutated_local(array, array_value, updated_ty, Some(span));
    } else {
        ctx.set_local_type(array, updated_ty);
    }
}

/// Returns true when a ref-bound indexed array should keep its caller-visible element type.
pub(in crate::ir_lower) fn ref_bound_mixed_indexed_array_write(
    ctx: &LoweringContext<'_, '_>,
    array: &str,
    value: LoweredValue,
) -> bool {
    ctx.is_ref_bound_local(array)
        && matches!(
            ctx.builder.value_php_type(value.value).codegen_repr(),
            PhpType::Mixed | PhpType::Union(_)
        )
}

/// Returns the refined array type after writing a value into an indexed array.
pub(super) fn indexed_array_write_updated_type(current_ty: PhpType, value_ty: PhpType) -> Option<PhpType> {
    match current_ty.codegen_repr() {
        PhpType::Array(elem_ty) if is_empty_indexed_array_element(elem_ty.as_ref()) => Some(
            PhpType::Array(Box::new(normalize_empty_array_write_element_type(value_ty))),
        ),
        PhpType::Array(elem_ty) if elem_ty.codegen_repr() == PhpType::Mixed => None,
        PhpType::Array(elem_ty) => {
            let elem_ty = elem_ty.codegen_repr();
            if elem_ty == value_ty.codegen_repr() {
                return None;
            }
            // Every pointer is one raw word: a pointer with another target keeps pointer
            // storage, refined to an untyped `ptr` element instead of boxed `mixed` slots.
            if let (PhpType::Pointer(_), PhpType::Pointer(_)) = (&elem_ty, &value_ty.codegen_repr()) {
                return crate::types::merge_pointer_elements(&elem_ty, &value_ty.codegen_repr())
                    .map(|merged| PhpType::Array(Box::new(merged.codegen_repr())));
            }
            let value_ty = normalize_array_write_element_type(value_ty.codegen_repr());
            if elem_ty == value_ty {
                None
            } else {
                Some(PhpType::Array(Box::new(PhpType::Mixed)))
            }
        }
        _ => None,
    }
}

/// Returns true when an indexed-array write needs runtime conversion to Mixed slots.
pub(super) fn indexed_array_write_needs_mixed_conversion(current_ty: &PhpType, updated_ty: &PhpType) -> bool {
    let PhpType::Array(current_elem) = current_ty.codegen_repr() else {
        return false;
    };
    let PhpType::Array(updated_elem) = updated_ty.codegen_repr() else {
        return false;
    };
    updated_elem.codegen_repr() == PhpType::Mixed && current_elem.codegen_repr() != PhpType::Mixed
}

/// Returns true for the placeholder element type used by empty indexed arrays.
pub(super) fn is_empty_indexed_array_element(elem_ty: &PhpType) -> bool {
    matches!(elem_ty.codegen_repr(), PhpType::Never | PhpType::Void)
}

/// Preserves the first concrete value type written into an empty indexed array.
///
/// A first value whose storage is the inline tagged scalar (`int|null`, as `$n ?? null` over a
/// `?int $n` is) widens the array to boxed `mixed` slots instead: the tagged indexed array has no
/// `ArrayPush`/`ArraySet` entry for an empty receiver and most consumers refuse it (see
/// `box_tagged_scalar_element`), so the append and the offset write box the value like a literal.
pub(super) fn normalize_empty_array_write_element_type(item_type: PhpType) -> PhpType {
    match crate::ir_lower::expr::box_tagged_scalar_element(normalize_materialized_element_type(item_type)) {
        PhpType::Void => PhpType::Mixed,
        other => other,
    }
}

/// Coerces a boxed or nullable-int value written into a `static` hash whose elements are `int`
/// to that element type, so the write keeps the slot's program-wide storage type.
pub(super) fn coerce_static_hash_set_value(
    ctx: &mut LoweringContext<'_, '_>,
    hash_ty: &PhpType,
    value: LoweredValue,
    span: Option<Span>,
) -> LoweredValue {
    match hash_ty.codegen_repr() {
        PhpType::AssocArray { value: elem_ty, .. }
            if elem_ty.codegen_repr() == PhpType::Int
                && matches!(
                    ctx.builder.value_php_type(value.value).codegen_repr(),
                    PhpType::Mixed | PhpType::TaggedScalar | PhpType::Union(_)
                ) =>
        {
            coerce_owned_box_to_int(ctx, value, span)
        }
        _ => value,
    }
}
