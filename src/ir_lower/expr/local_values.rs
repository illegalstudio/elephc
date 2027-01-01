//! Purpose:
//! Applies checked value contracts while preserving nullable local and reference storage.
//!
//! Called from:
//! - Ordinary variable expressions and by-value closure captures.
//! - Call arguments keep addressable reference reads outside the projection.
//!
//! Key details:
//! - Proofs are source-point facts, never the function's final environment.
//! - The existing TaggedScalar-to-I64 cast preserves the target-aware payload ABI.
//! - A boxed local read as a container element is projected to its checked element view
//!   (`element_values`), so the element and the storage predicted for it agree.

use super::*;

/// Reads a local's PHP value, answering `null` where no path to the read assigned it.
///
/// The slot keeps the representation every other access agreed on, so only this read is boxed.
pub(super) fn lower_local_value(
    ctx: &mut LoweringContext<'_, '_>, name: &str, span: Span,
) -> LoweredValue {
    let Some(flag) = ctx.guarded_read_flag(name, span) else {
        return lower_assigned_local_value(ctx, name, span);
    };
    let temp = ctx.declare_owned_hidden_temp(PhpType::Mixed);
    let assigned = load_assigned_flag(ctx, flag, span);
    let value_block = ctx.builder.create_named_block("local.assigned", Vec::new());
    let null_block = ctx.builder.create_named_block("local.unassigned", Vec::new());
    let merge = ctx.builder.create_named_block("local.value", Vec::new());
    ctx.builder.terminate(Terminator::CondBr {
        cond: assigned.value,
        then_target: value_block, then_args: Vec::new(),
        else_target: null_block, else_args: Vec::new(),
    });
    ctx.builder.position_at_end(value_block);
    // The path lowered last may have unset the local; an assigned slot still holds its own type.
    let unset = ctx.local_types.get(name)
        .filter(|ty| matches!(ty.codegen_repr(), PhpType::Void | PhpType::Never)).cloned();
    if unset.is_some() {
        let storage = ctx.builder.local_php_type(ctx.local_slots[name]);
        ctx.local_types.insert(name.to_string(), storage);
    }
    let value = lower_assigned_local_value(ctx, name, span);
    if let Some(unset) = unset { ctx.local_types.insert(name.to_string(), unset); }
    let boxed = coerce_value_for_temp(ctx, value, &PhpType::Mixed, span);
    // A slot that widens to Mixed later hands this load a detached copy, which the box does not
    // take over.
    if boxed.value != value.value && ctx.value_needs_release_after_use(value) {
        crate::ir_lower::ownership::release_if_owned(ctx, value, Some(span));
    }
    store_value_into_temp(ctx, &temp, PhpType::Mixed, boxed, span);
    branch_to(ctx, merge);
    ctx.builder.position_at_end(null_block);
    let null = ctx.emit_value(Op::ConstNull, Vec::new(), None, PhpType::Void,
        Op::ConstNull.default_effects(), Some(span));
    store_value_into_temp(ctx, &temp, PhpType::Mixed, null, span);
    branch_to(ctx, merge);
    ctx.builder.position_at_end(merge);
    take_owned_temp(ctx, &temp, span)
}

/// Loads the hidden flag that says whether a local has been assigned.
pub(super) fn load_assigned_flag(
    ctx: &mut LoweringContext<'_, '_>, flag: crate::ir::LocalSlotId, span: Span,
) -> LoweredValue {
    ctx.emit_value(Op::LoadLocal, Vec::new(), Some(Immediate::LocalSlot(flag)), PhpType::Bool,
        Op::LoadLocal.default_effects(), Some(span))
}

/// Loads physical storage, then projects a proven integer or boxes an uncertain snapshot.
pub(super) fn lower_assigned_local_value(
    ctx: &mut LoweringContext<'_, '_>, name: &str, span: Span,
) -> LoweredValue {
    // A branch-local view must not reinterpret a two-word frame slot as a raw scalar.
    let checked = ctx.local_value_read_types.get(&(ctx.loop_storage_scope.clone(), span, name.to_string()));
    let boxed_read = checked == Some(&PhpType::Mixed);
    let reference_view = checked.filter(|ty| ty.codegen_repr() == PhpType::TaggedScalar
        && ctx.is_ref_bound_local(name)).cloned();
    let physical = reference_view.or_else(|| ctx.local_slots.get(name).and_then(|slot| {
        let local = &ctx.builder.function().locals[slot.as_raw() as usize];
        (local.ir_type == IrType::TaggedScalar).then(|| local.php_type.clone())
    }));
    let previous = physical.as_ref().and_then(|physical|
        ctx.local_types.insert(name.to_string(), physical.clone()));
    let value = ctx.load_local(name, Some(span));
    if !entry_initialized_local(ctx, name) {
        ctx.record_local_value_read(name, value.value, span);
    }
    if physical.is_some() {
        if let Some(previous) = previous { ctx.local_types.insert(name.to_string(), previous); }
        else { ctx.local_types.remove(name); }
    }
    if ctx.is_promotable_array_value_read(name, span)
        && matches!(ctx.builder.value_php_type(value.value).codegen_repr(),
            PhpType::Array(element) if element.codegen_repr() == PhpType::Int)
    {
        return promotable_array_value_view(ctx, value, span);
    }
    if boxed_read && value.ir_type == IrType::TaggedScalar {
        ctx.box_value_as_mixed(value, PhpType::Mixed, Some(span))
    } else if projected_local_value_type(ctx, name, span).is_some() && value.ir_type == IrType::TaggedScalar {
        coerce_to_int_at_span(ctx, value, Some(span))
    } else if element_values::projected_local_element_type(
        ctx, name, span, &ctx.builder.value_php_type(value.value),
    ).is_some() {
        // A boxed local written as a container element is read as the value the checker
        // proved, which keeps the container on the payload its checked type promises.
        element_values::project_element_value(ctx, value, span, Some(name), None)
    } else {
        value
    }
}

/// Views a promotable `array<int>` local as the boxed `array<mixed>` the checker typed this read.
///
/// The local's storage may already be a hash (a key skipped a slot at run time). `ArrayToMixed`
/// boxes either storage kind and returns its own owner, so the read retains the local's array
/// first, exactly as a merge temporary converts a local load: the conversion's copy-on-write split
/// then leaves the local's typed storage untouched.
fn promotable_array_value_view(
    ctx: &mut LoweringContext<'_, '_>, value: LoweredValue, span: Span,
) -> LoweredValue {
    let source = crate::ir_lower::ownership::acquire_if_refcounted(ctx, value, Some(span));
    ctx.emit_value(
        Op::ArrayToMixed,
        vec![source.value],
        None,
        PhpType::Array(Box::new(PhpType::Mixed)),
        Op::ArrayToMixed.default_effects(),
        Some(span),
    )
}

/// Gives literal and merge planning the same integer shape as the eventual value read.
pub(super) fn projected_local_value_type(
    ctx: &LoweringContext<'_, '_>, name: &str, span: Span,
) -> Option<PhpType> {
    let integer_read = ctx.local_value_read_types
        .get(&(ctx.loop_storage_scope.clone(), span, name.to_string())) == Some(&PhpType::Int);
    let tagged = ctx.local_slots.get(name).is_some_and(|slot|
        ctx.builder.function().locals[slot.as_raw() as usize].ir_type == IrType::TaggedScalar)
        || ctx.local_load_php_type(name).is_some_and(|ty| ty.codegen_repr() == PhpType::TaggedScalar);
    if integer_read && tagged {
        return Some(PhpType::Int);
    }
    // A boxed local read as a container element produces the checked value (see
    // `lower_local_value`), so literal storage is predicted from that type as well.
    let physical = ctx.local_load_php_type(name)?;
    element_values::projected_local_element_type(ctx, name, span, &physical)
}

/// Returns the type literal and merge planning must expect from `lower_local_value`.
pub(super) fn value_read_type(ctx: &LoweringContext<'_, '_>, name: &str, span: Span) -> Option<PhpType> {
    if ctx.guarded_read_flag(name, span).is_some() {
        return Some(PhpType::Mixed);
    }
    projected_local_value_type(ctx, name, span).or_else(|| ctx.local_types.get(name).cloned())
}

/// Loads a reference argument's actual local slot without projecting its value view.
pub(super) fn lower_reference_local(
    ctx: &mut LoweringContext<'_, '_>, arg: &Expr,
) -> Option<LoweredValue> {
    let mut place = arg;
    while let ExprKind::NamedArg { value, .. } | ExprKind::ErrorSuppress(value) = &place.kind {
        place = value;
    }
    let ExprKind::Variable(name) = &place.kind else { return None; };
    Some(ctx.load_local(name, Some(place.span)))
}
