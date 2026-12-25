//! Purpose:
//! Instance property array mutations and retaining-store cleanup.
//!
//! Called from:
//! - `crate::ir_lower::stmt`.
//!
//! Key details:
//! - Preserves statement ordering, CFG shape, EIR effects, and ownership contracts.

use super::*;
use crate::parser::ast::BinOp;

mod native_xml;
mod native_property_children;
mod magic_append;
mod magic_index;
mod compound;
mod incdec;
mod runtime_receivers;
pub(super) use incdec::native as lower_native_incdec;
pub(crate) use incdec::step as with_dimension_incdec_value;
use compound::{compound_source, with_compound_value, write_ordinary_compound};

/// Selects declaration initialization rules for a property used as a dimension container.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum PropertyDimensionFetchMode { Write, ReadWrite }

/// Shares the declared-writer candidate rule with runtime-name update planning.
pub(super) fn has_declared_readwrite_candidate(
    ctx: &LoweringContext<'_, '_>, name: &str, info: &crate::types::ClassInfo, property: &str,
) -> bool {
    runtime_receivers::has_declared_readwrite_candidate(ctx, name, info, property)
}

/// Guards a stabilized expression increment receiver before its prelude reads the element.
pub(super) fn guard_property_dimension_readwrite(
    ctx: &mut LoweringContext<'_, '_>, object: &Expr, property: &str, span: Span,
) {
    if !runtime_receivers::may_need_guard(ctx, property, PropertyDimensionFetchMode::ReadWrite)
        || !matches!(object.kind, ExprKind::Variable(_) | ExprKind::This) { return; }
    let object = lower_expr(ctx, object);
    let receiver = property_write_receiver::PropertyWriteReceiver::new(ctx, object, span);
    runtime_receivers::guard_readwrite(ctx, receiver.value, property, span);
    receiver.finish(ctx, span);
}

/// Keeps the owning receiver visible across either write-only or read-modify-write validation.
pub(crate) fn guard_property_dimension_fetch(
    ctx: &mut LoweringContext<'_, '_>, object: LoweredValue, property: &str, span: Span,
    mode: PropertyDimensionFetchMode,
) {
    if !runtime_receivers::may_need_guard(ctx, property, mode) { return; }
    let pins = crate::ir_lower::expr::pin_in_flight_owners(ctx, &[object.value], span);
    match mode {
        PropertyDimensionFetchMode::Write => runtime_receivers::guard_write(ctx, object, property, span),
        PropertyDimensionFetchMode::ReadWrite => runtime_receivers::guard_readwrite(ctx, object, property, span),
    }
    crate::ir_lower::expr::unpin_in_flight_owners(ctx, pins, span);
}

/// Defers storage-only receiver chains while preserving early evaluation of computed receivers.
pub(super) fn deferred_property_receiver(ctx: &LoweringContext<'_, '_>, object: &Expr) -> bool {
    match &object.kind {
        ExprKind::Variable(_) | ExprKind::This | ExprKind::StaticPropertyAccess { .. } => true,
        ExprKind::PropertyAccess { object, .. } => deferred_property_receiver(ctx, object),
        ExprKind::DynamicPropertyAccess { .. } | ExprKind::ArrayAccess { .. } =>
            crate::ir_lower::expr::defer_native_property_write_receiver(ctx, object),
        _ => false,
    }
}

/// Lowers `$object->prop[] = value`.
pub(super) fn lower_property_array_push(
    ctx: &mut LoweringContext<'_, '_>,
    object: &Expr,
    property: &str,
    value: &Expr,
    span: Span,
) {
    let receiver = Expr::new(ExprKind::PropertyAccess {
        object: Box::new(object.clone()), property: property.into(),
    }, span);
    if crate::ir_lower::expr::lower_weak_map_denied_append(ctx, &receiver, value, span) { return; }
    let mut roots = Vec::new();
    let (mut receiver, value) = if deferred_property_receiver(ctx, object) {
        let value = lower_rooted_property_write_operand(ctx, value, &mut roots);
        let receiver = crate::ir_lower::expr::lower_static_property_write_chain(ctx, object, value, span);
        (receiver, value)
    } else {
        let object = crate::ir_lower::expr::lower_property_write_receiver(ctx, object);
        let mut receiver = property_write_receiver::PropertyWriteReceiver::new(ctx, object, span);
        let value = lower_rooted_property_write_operand(ctx, value, &mut roots);
        receiver.place_above_operand_roots(ctx, &roots, span);
        (receiver, value)
    };
    receiver.narrow_for_array(ctx, property, &[value.value], span);
    if let Some(child) = native_xml::fetch(ctx, &receiver, object, property, span)
        .or_else(|| lower_native_dimension_property(ctx, receiver.value, object, property, span,
            PropertyDimensionFetchMode::Write).map(native_xml::Fetch::known)) {
        native_xml::write(ctx, receiver, child, property, None, None, value, None, span, false);
        retire_property_write_roots(ctx, roots, span);
        return;
    }
    lower_property_array_push_value(ctx, receiver.value, property, value, span);
    receiver.finish(ctx, span);
    retire_property_write_roots(ctx, roots, span);
}

/// Mutates the array property while the caller holds its receiver lease.
fn lower_property_array_push_value(
    ctx: &mut LoweringContext<'_, '_>, object: LoweredValue, property: &str, value: LoweredValue, span: Span,
) {
    if runtime_receivers::lower_append(ctx, object, property, value, span) { return; }
    lower_property_array_push_value_direct(ctx, object, property, value, span);
}

/// Uses the already selected class without repeating runtime dispatch on its fallback.
fn lower_property_array_push_value_direct(
    ctx: &mut LoweringContext<'_, '_>, object: LoweredValue, property: &str, value: LoweredValue, span: Span,
) {
    if runtime_receivers::has_dynamic_slot(ctx, object.value, property) {
        native_xml::attached_append(ctx, object, property, value, span);
        return;
    }
    if object_property_type(ctx, object.value, property)
        .is_some_and(|ty| ty.codegen_repr() == PhpType::Iterable)
    {
        lower_iterable_property_write(ctx, object, property, None, value, span, false);
        return;
    }
    if object_property_type(ctx, object.value, property)
        .is_some_and(|ty| ty.is_php_array() || ty == PhpType::Mixed)
    {
        lower_php_array_property_write(ctx, object, property, None, value, span, false);
        return;
    }
    if let Some(property_ty) =
        object_property_type(ctx, object.value, property).filter(is_indexed_array_type)
    {
        let value = ctx.retype_value_for_container_element(&property_ty, value, Some(span));
        lower_property_element_write(ctx, object, property, &property_ty, value, span, |ctx, container| {
            ctx.emit_void(
                Op::ArrayPush,
                vec![container.value, value.value],
                None,
                Op::ArrayPush.default_effects(),
                Some(span),
            );
        });
        return;
    }
    if let Some(property_ty) =
        object_property_type(ctx, object.value, property).filter(is_assoc_array_type)
    {
        // An untyped slot a skipping integer key promoted to hash storage appends at the hash's
        // own next integer key, with the same retain discipline as the keyed `HashSet` write.
        let value = ctx.retype_value_for_container_element(&property_ty, value, Some(span));
        lower_property_element_write(ctx, object, property, &property_ty, value, span, |ctx, container| {
            ctx.emit_void(
                Op::HashAppend,
                vec![container.value, value.value],
                None,
                Op::HashAppend.default_effects(),
                Some(span),
            );
        });
        return;
    }

    native_xml::ordinary_append(ctx, object, property, value, span);
}

/// Lowers `$object->prop[index] = value`.
///
/// A desugared `??=` becomes a probe plus a conditional insert, and a desugared compound update
/// writes with the key its own read already converted (see `ElementUpdate`).
pub(super) fn lower_property_array_assign(
    ctx: &mut LoweringContext<'_, '_>,
    object: &Expr,
    property: &str,
    index: &Expr,
    value: &Expr,
    span: Span,
) {
    let update = desugared_element_update(value, span, |read| {
        reads_property_array_element(read, object, property, index)
    });
    if matches!(&update, Some(ElementUpdate::Compound | ElementUpdate::IncDec { .. }))
        && crate::ir_lower::expr::lower_weak_map_incdec_stmt(ctx, value, span)
    {
        return;
    }
    if let Some(ElementUpdate::NullCoalesce { read, default }) = update {
        crate::ir_lower::expr::lower_null_coalesce_update_stmt(ctx, read, default, span);
        return;
    }
    let element_update = match &update {
        Some(ElementUpdate::IncDec { increment }) => PropertyElementUpdate::IncDec(*increment),
        _ => PropertyElementUpdate::Written,
    };
    lower_property_array_assign_with_update(
        ctx,
        object,
        property,
        index,
        value,
        span,
        update.is_some(),
        element_update,
    );
}

/// Keeps scalar buffer updates on their existing typed read/step/store path.
fn known_buffer_property(ctx: &LoweringContext<'_, '_>, object: &Expr, property: &str) -> bool {
    let name = match &object.kind { ExprKind::This => "this", ExprKind::Variable(name) => name, _ => return false };
    let Some(PhpType::Object(class)) = ctx.local_load_php_type(name) else { return false; };
    ctx.classes.get(&class).and_then(|info| info.visible_property(property))
        .is_some_and(|(_, (_, ty))| matches!(ty.codegen_repr(), PhpType::Buffer(_)))
}

/// How a property-array element write may store a typed scalar buffer update.
#[derive(Clone, Copy)]
pub(super) enum PropertyElementUpdate {
    /// The value is lowered as written.
    Written,
    /// A statement `++`/`--` (`true` for `++`), typed once the receiver shows a scalar buffer.
    IncDec(bool),
    /// An expression `++`/`--` whose element read and step already ran, as the parser's prelude
    /// runs them before the write: the write stores this value instead of lowering `value`.
    Stored(LoweredValue),
}

/// Returns whether `read` is the element `$object->property[index]` a statement writes.
fn reads_property_array_element(read: &Expr, object: &Expr, property: &str, index: &Expr) -> bool {
    matches!(
        &read.kind,
        ExprKind::ArrayAccess { array, index: read_index }
            if read_index.as_ref() == index
                && matches!(
                    &array.kind,
                    ExprKind::PropertyAccess { object: read_object, property: read_property }
                        if read_object.as_ref() == object && read_property == property
                )
    )
}

/// Rejects a null receiver before a prelude statement reads the element `target` names, the
/// first step of an expression `++`/`--` or compound update of `$receiver->p[k]`.
///
/// PHP fetches the property for read-write there and throws before any read; the same fetch
/// converts `false` in a `mixed` property and rejects its scalars. The parser binds
/// a computed receiver to a variable and replays a side-effect-free one, so the receiver is a
/// variable or an element of array storage (`$nodes[5]`); both are probed.
pub(crate) fn reject_null_receiver_before_element_read(
    ctx: &mut LoweringContext<'_, '_>, target: &Expr, prelude: &Stmt, span: Span,
) {
    let ExprKind::ArrayAccess { array, index } = &target.kind else { return; };
    let ExprKind::PropertyAccess { object, property } = &array.kind else { return; };
    let StmtKind::Assign { value: read, .. } = &prelude.kind else { return; };
    // An increment captures the element itself; a compound binds `element OP rhs`.
    let read = match &read.kind {
        ExprKind::BinaryOp { left, .. } => left.as_ref(),
        _ => read,
    };
    if !reads_property_array_element(read, object, property, index) { return; }
    if matches!(object.kind, ExprKind::Variable(_)) {
        reject_null_variable_receiver(ctx, object, property, span);
    } else if reads_class_element_of_array_storage(ctx, object) {
        // The probe reports PHP's one `Undefined array key` warning for a missed element.
        let probe = crate::ir_lower::expr::lower_expr(ctx, object);
        runtime_receivers::reject_null_receiver_probe(ctx, probe, property, span);
    }
    let mut root = object.as_ref();
    while let ExprKind::PropertyAccess { object, .. } = &root.kind { root = object; }
    if matches!(root.kind, ExprKind::Variable(_) | ExprKind::This)
        && static_receiver_storage(ctx, array) == Some(PhpType::Mixed)
    {
        let object = lower_expr(ctx, object);
        let receiver = property_write_receiver::PropertyWriteReceiver::new(ctx, object, span);
        with_mixed_property_fetched_for_update(ctx, receiver.value, property, span, |_| {}, |_| {});
        receiver.finish(ctx, span);
    }
}

/// Returns whether `receiver` reads an element of array storage whose declared element is a
/// concrete class, the read that answers null for a missing key.
///
/// The chain is typed from declarations alone, through any depth of elements and declared
/// properties (`$nodes[5]`, `$grid[0][1]`, `$nodes[0]->peers[3]`). An `ArrayAccess` object, a
/// boxed container, a hooked property and an interface element are excluded: reading them
/// again could run user code, or their null is not this check's to make.
fn reads_class_element_of_array_storage(ctx: &LoweringContext<'_, '_>, receiver: &Expr) -> bool {
    matches!(receiver.kind, ExprKind::ArrayAccess { .. })
        && static_receiver_storage(ctx, receiver)
            .is_some_and(|ty| concrete_class(ctx, &ty).is_some())
}

/// Returns the declared storage type a side-effect-free receiver chain reads, when it is known.
fn static_receiver_storage(ctx: &LoweringContext<'_, '_>, receiver: &Expr) -> Option<PhpType> {
    match &receiver.kind {
        ExprKind::This => ctx.local_load_php_type("this"),
        ExprKind::Variable(name) => ctx.local_load_php_type(name),
        ExprKind::PropertyAccess { object, property } => {
            let class = concrete_class(ctx, &static_receiver_storage(ctx, object)?)?;
            let info = ctx.classes.get(&class)?;
            if info.property_hooks.get(property.as_str()).is_some_and(|hooks| hooks.any()) {
                return None;
            }
            info.visible_property(property).map(|(_, (_, ty))| ty.clone())
        }
        ExprKind::ArrayAccess { array, .. } => {
            match static_receiver_storage(ctx, array)?.codegen_repr() {
                PhpType::Array(element) | PhpType::AssocArray { value: element, .. } => Some(*element),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Returns the class of a value typed as one declared, non-interface class.
fn concrete_class(ctx: &LoweringContext<'_, '_>, ty: &PhpType) -> Option<String> {
    let PhpType::Object(class) = ty.codegen_repr() else { return None; };
    let class = class.trim_start_matches('\\').to_string();
    (!class.is_empty() && !ctx.interfaces.contains_key(&class) && ctx.classes.contains_key(&class))
        .then_some(class)
}

/// Probes a variable receiver without consuming it and rejects the null sentinel.
///
/// Of the storage-only receivers a write defers past its operands, only a variable can hold
/// the null sentinel of a missed element read.
fn reject_null_variable_receiver(
    ctx: &mut LoweringContext<'_, '_>, object: &Expr, property: &str, span: Span,
) {
    let ExprKind::Variable(name) = &object.kind else { return; };
    if !ctx.local_slots.contains_key(name.as_str()) { return; }
    let probe = ctx.load_local(name, Some(span));
    ctx.builder.set_value_ownership(probe.value, Ownership::Borrowed);
    runtime_receivers::reject_null_receiver(ctx, probe, property, span);
}

/// Lowers `$object->prop[index] = value`, optionally reusing a float-key diagnosis.
///
/// `key_already_diagnosed` marks the write half of a compound update: its read of the same
/// element already reported the float key's conversion, as PHP does once per update. An
/// `ArrayAccess` property receives the key unconverted, and a runtime-typed receiver keeps its
/// own conversion, so neither consults the flag.
pub(crate) fn lower_property_array_assign_with_diagnosed_key(
    ctx: &mut LoweringContext<'_, '_>,
    object: &Expr,
    property: &str,
    index: &Expr,
    value: &Expr,
    span: Span,
    key_already_diagnosed: bool,
) {
    lower_property_array_assign_with_update(
        ctx,
        object,
        property,
        index,
        value,
        span,
        key_already_diagnosed,
        PropertyElementUpdate::Written,
    );
}

/// Lowers `$object->prop[index] = value`, storing a typed buffer update when `update` names one.
///
/// A statement `++`/`--` is decided after the receiver is lowered, from the same property type
/// that selects the `BufferSet` write below, and its element read then runs where `value` would.
/// `value` is not lowered when the write stores a typed update.
pub(super) fn lower_property_array_assign_with_update(
    ctx: &mut LoweringContext<'_, '_>,
    object: &Expr,
    property: &str,
    index: &Expr,
    value: &Expr,
    span: Span,
    key_already_diagnosed: bool,
    update: PropertyElementUpdate,
) {
    let compound = compound_source(value, object, property, index, span);
    let incdec_results = value_incdec_locals(value);
    let index_expression = index;
    let delayed_incdec = match update {
        PropertyElementUpdate::IncDec(increment) if (ctx.classes.contains_key("SimpleXMLElement")
            || runtime_receivers::may_need_guard(ctx, property, PropertyDimensionFetchMode::ReadWrite)
            || static_receiver_storage(ctx, &Expr::new(ExprKind::PropertyAccess {
                object: Box::new(object.clone()), property: property.into(),
            }, span)) == Some(PhpType::Mixed))
            && !known_buffer_property(ctx, object, property) => Some(increment),
        _ => None,
    };
    if ctx.classes.contains_key("SimpleXMLElement")
        && (compound.is_some() || delayed_incdec.is_some())
    {
        crate::ir_lower::scoped_writes::consume_update_receiver(ctx, object);
    }
    let placeholder = Expr::new(ExprKind::Null, span);
    let late_index = (ctx.classes.contains_key("SimpleXMLElement")
        && !known_buffer_property(ctx, object, property)
        && matches!(index.kind, ExprKind::Variable(_))).then_some(index);
    let staged_index = if late_index.is_some() { &placeholder } else { index };
    let source_value = if delayed_incdec.is_some() { &placeholder } else { compound.map_or(value, |(_, rhs)| rhs) };
    let mut roots = Vec::new();
    // A `++`/`--` lowered from its desugared value reads the element while that value is staged;
    // PHP rejects a null receiver before the read. The parser hoisted the key, so no operand
    // effect is skipped.
    let early_null_check = matches!(update, PropertyElementUpdate::IncDec(_)) && delayed_incdec.is_none();
    let (mut receiver, index, value) = if deferred_property_receiver(ctx, object) && !known_buffer_property(ctx, object, property) {
        if early_null_check { reject_null_variable_receiver(ctx, object, property, span); }
        let source = match update {
            PropertyElementUpdate::Stored(stored) => PropertyWriteValue::Stored(stored),
            PropertyElementUpdate::Written | PropertyElementUpdate::IncDec(_) => {
                PropertyWriteValue::Expr(source_value)
            }
        };
        let (index, value) = lower_property_write_operands(ctx, staged_index, source, &mut roots, span);
        let receiver = crate::ir_lower::expr::lower_static_property_write_chain_with_operands(
            ctx, object, &[index.value, value.value], span);
        (receiver, index, value)
    } else {
        // A receiver reached through a nullable step is lowered boxed; its source decides.
        let element_receiver = reads_class_element_of_array_storage(ctx, object);
        let object = crate::ir_lower::expr::lower_property_write_receiver(ctx, object);
        let mut receiver = property_write_receiver::PropertyWriteReceiver::new(ctx, object, span);
        if early_null_check && element_receiver {
            runtime_receivers::reject_null_receiver_value(ctx, receiver.value, property, span);
        } else if early_null_check {
            runtime_receivers::reject_null_receiver(ctx, receiver.value, property, span);
        }
        let source = match update {
            PropertyElementUpdate::Written => PropertyWriteValue::Expr(source_value),
            PropertyElementUpdate::IncDec(_) if delayed_incdec.is_some() => PropertyWriteValue::Expr(&placeholder),
            PropertyElementUpdate::IncDec(increment) => {
                super::buffer_element_updates::property_statement_update(
                    ctx, receiver.value, property, value, increment,
                )
                .map_or(PropertyWriteValue::Expr(value), PropertyWriteValue::Buffer)
            }
            PropertyElementUpdate::Stored(stored) => PropertyWriteValue::Stored(stored),
        };
        let (index, value) = lower_property_write_operands(ctx, staged_index, source, &mut roots, span);
        receiver.place_above_operand_roots(ctx, &roots, span);
        // A compound or delayed `++`/`--` reads the element after its operands; the receiver
        // is rejected here, once they have run, as PHP's read-write fetch does.
        if element_receiver && !early_null_check && (compound.is_some() || delayed_incdec.is_some()) {
            runtime_receivers::reject_null_receiver_value(ctx, receiver.value, property, span);
        }
        (receiver, index, value)
    };
    receiver.narrow_for_array(ctx, property, &[index.value, value.value], span);
    let fetch_mode = if delayed_incdec.is_some() || compound.is_some() {
        PropertyDimensionFetchMode::ReadWrite
    } else { PropertyDimensionFetchMode::Write };
    if let Some(child) = native_xml::fetch(ctx, &receiver, object, property, span)
        .or_else(|| lower_native_dimension_property(ctx, receiver.value, object, property, span,
            fetch_mode).map(native_xml::Fetch::known)) {
        if let Some(increment) = delayed_incdec {
            native_xml::dispatch(ctx, receiver, child, span,
                |ctx, child| with_late_property_key(ctx, late_index, index, span,
                    |ctx, index| incdec::native(ctx, child, index, increment, incdec_results, span)),
                |ctx, object| with_late_property_key(ctx, late_index, index, span,
                    |ctx, index| incdec::ordinary(ctx, object, property, index, index_expression, increment, incdec_results, span)));
        } else {
            native_xml::write(ctx, receiver, child, property, Some(index), late_index, value,
                compound.map(|(op, _)| (op, index_expression)), span, key_already_diagnosed);
        }
        retire_property_write_roots(ctx, roots, span);
        return;
    }
    with_late_property_key(ctx, late_index, index, span, |ctx, index| {
        if let Some(increment) = delayed_incdec {
            incdec::ordinary(ctx, receiver.value, property, index, index_expression, increment, incdec_results, span);
        } else {
            write_ordinary_compound(ctx, receiver.value, property, index, value,
                compound.map(|(op, _)| (op, index_expression)), span, key_already_diagnosed);
        }
    });
    receiver.finish(ctx, span);
    retire_property_write_roots(ctx, roots, span);
}

/// Loads a bare variable key at mutation time, after a native parent destructor can change it.
fn with_late_property_key(
    ctx: &mut LoweringContext<'_, '_>, expression: Option<&Expr>, staged: LoweredValue, span: Span,
    write: impl FnOnce(&mut LoweringContext<'_, '_>, LoweredValue),
) {
    let Some(expression) = expression else { write(ctx, staged); return; };
    let mut roots = Vec::new();
    let key = lower_rooted_property_write_operand(ctx, expression, &mut roots);
    write(ctx, key);
    retire_property_write_roots(ctx, roots, span);
}

/// Reads a native XML child through its write-fetch while the parent lease protects the receiver.
fn lower_native_dimension_property(
    ctx: &mut LoweringContext<'_, '_>, receiver: LoweredValue, object: &Expr, property: &str, span: Span,
    mode: PropertyDimensionFetchMode,
) -> Option<LoweredValue> {
    let ty = ctx.builder.value_php_type(receiver.value);
    let (class, _) = crate::ir_lower::expr::singular_object_class(&ty)?;
    let info = ctx.classes.get(class.trim_start_matches('\\'))?;
    let native_property = crate::types::builtin_classes::native_property_method(class, property,
        elephc_builtin_contract::ObjectProperty::Get, ctx.classes).is_some();
    let native = if native_property {
        true
    } else if let Some((_, (_, ty))) = info.visible_property(property) {
        crate::ir_lower::expr::singular_object_class(ty).is_some_and(|(name, _)|
            crate::types::builtin_classes::has_native_dimensions(name, ctx.classes))
    } else { crate::types::builtin_classes::has_native_dimensions(class, ctx.classes) };
    if !native { return None; }
    let native_hook_owner = info.property_hooks.get(property).filter(|hooks| hooks.requires_get())
        .map(|_| info.property_declaring_classes.get(property).cloned().unwrap_or_else(|| class.to_string()));
    let borrowed = ctx.emit_value(Op::Borrow, vec![receiver.value], None, ty,
        Op::Borrow.default_effects(), Some(span));
    ctx.builder.set_value_ownership(borrowed.value, Ownership::Borrowed);
    let expression = Expr::new(ExprKind::PropertyAccess {
        object: Box::new(object.clone()), property: property.into(),
    }, span);
    if native_property {
        return Some(crate::ir_lower::expr::lower_native_xml_property_write_fetch(ctx, borrowed, property, &expression));
    }
    guard_property_dimension_fetch(ctx, receiver, property, span, mode);
    let child = crate::ir_lower::expr::lower_property_get_from_value(
        ctx, borrowed, property, Op::PropGet, &expression,
    );
    if let Some(owner) = native_hook_owner {
        let null = ctx.emit_value(Op::IsNull, vec![child.value], None, PhpType::Bool,
            Op::IsNull.default_effects(), Some(span));
        let invalid = ctx.builder.create_named_block("xml.hook.null", vec![]);
        let selected = ctx.builder.create_named_block("xml.hook.object", vec![]);
        let initial = ctx.initialized_slots_snapshot();
        ctx.builder.terminate(Terminator::CondBr { cond: null.value,
            then_target: invalid, then_args: vec![], else_target: selected, else_args: vec![] });
        ctx.builder.position_at_end(invalid);
        crate::ir_lower::ownership::release_if_owned(ctx, child, Some(span));
        lower_throw_access_exception(ctx, "Error",
            &format!("Indirect modification of {}::${property} is not allowed", owner.trim_start_matches('\\')), span);
        ctx.builder.position_at_end(selected);
        ctx.restore_initialized_slots(initial);
    }
    Some(child)
}

/// The value a property-array write stores, resolved once the receiver is known.
enum PropertyWriteValue<'a> {
    /// The written expression, lowered and rooted as an ordinary operand.
    Expr(&'a Expr),
    /// A statement `++`/`--` of a scalar buffer element, read and stepped where `Expr` would run.
    Buffer(super::buffer_element_updates::BufferIncDec<'a>),
    /// A typed update the caller already read and stepped.
    Stored(LoweredValue),
}

/// Lowers a property-array write's key and stored value in PHP's variable-key order.
fn lower_property_write_operands(
    ctx: &mut LoweringContext<'_, '_>,
    index: &Expr,
    source: PropertyWriteValue<'_>,
    roots: &mut Vec<LocalSlotId>,
    span: Span,
) -> (LoweredValue, LoweredValue) {
    match source {
        PropertyWriteValue::Expr(value) => {
            lower_rooted_property_write_key_and_value(ctx, index, value, roots)
        }
        // The typed element values are scalars, so they need no unwind root.
        PropertyWriteValue::Buffer(buffer) => lower_rooted_property_write_key_then(
            ctx, index, roots, |ctx, _| buffer.lower_values(ctx, span).stored,
        ),
        PropertyWriteValue::Stored(stored) => {
            lower_rooted_property_write_key_then(ctx, index, roots, |_, _| stored)
        }
    }
}

/// Lowers one operand into an unwind-visible owner and lends a borrowed view to the writer.
fn lower_rooted_property_write_operand(
    ctx: &mut LoweringContext<'_, '_>,
    expr: &Expr,
    roots: &mut Vec<LocalSlotId>,
) -> LoweredValue {
    let value = lower_expr(ctx, expr);
    root_property_write_value(ctx, value, expr.span, roots)
}

/// Publishes an already evaluated write operand and lends a non-consuming view to nested calls.
fn root_property_write_value(
    ctx: &mut LoweringContext<'_, '_>, value: LoweredValue, span: Span, roots: &mut Vec<LocalSlotId>,
) -> LoweredValue {
    let (value, root) = crate::ir_lower::expr::root_owned_call_operand(ctx, value, span);
    let Some(root) = root else {
        return value;
    };
    roots.push(root);
    let ty = ctx.builder.value_php_type(value.value);
    let borrowed = ctx.emit_value(
        Op::Borrow,
        vec![value.value],
        None,
        ty,
        Op::Borrow.default_effects(),
        Some(span),
    );
    ctx.builder.set_value_ownership(borrowed.value, Ownership::Borrowed);
    borrowed
}

/// Preserves PHP's variable-key timing while rooting every evaluated write operand immediately.
fn lower_rooted_property_write_key_and_value(
    ctx: &mut LoweringContext<'_, '_>,
    index: &Expr,
    value: &Expr,
    roots: &mut Vec<LocalSlotId>,
) -> (LoweredValue, LoweredValue) {
    lower_rooted_property_write_key_then(ctx, index, roots, |ctx, roots| {
        lower_rooted_property_write_operand(ctx, value, roots)
    })
}

/// Roots the key of a property-array write and runs `lower_value` in PHP's variable-key order.
///
/// A bare variable key is read after the value and a computed key before it, exactly as for
/// `lower_rooted_property_write_key_and_value`; `lower_value` receives the same root list.
fn lower_rooted_property_write_key_then<'m, 'f, T>(
    ctx: &mut LoweringContext<'m, 'f>,
    index: &Expr,
    roots: &mut Vec<LocalSlotId>,
    lower_value: impl FnOnce(&mut LoweringContext<'m, 'f>, &mut Vec<LocalSlotId>) -> T,
) -> (LoweredValue, T) {
    if matches!(index.kind, ExprKind::Variable(_)) {
        let value = lower_value(ctx, roots);
        return (lower_rooted_property_write_operand(ctx, index, roots), value);
    }
    let index = lower_rooted_property_write_operand(ctx, index, roots);
    let value = lower_value(ctx, roots);
    (index, value)
}

/// Releases rooted operands after the receiver lease and write have both completed.
fn retire_property_write_roots(
    ctx: &mut LoweringContext<'_, '_>, roots: Vec<LocalSlotId>, span: Span,
) {
    for root in roots.into_iter().rev() {
        crate::ir_lower::expr::retire_owned_call_operand(ctx, root, span);
    }
}

/// Mutates the indexed property while the caller holds its receiver lease.
fn lower_property_array_assign_value(
    ctx: &mut LoweringContext<'_, '_>, object: LoweredValue, property: &str, index: LoweredValue,
    value: LoweredValue, span: Span, key_already_diagnosed: bool,
) {
    if magic_index::lower(ctx, object, property, index, value, None, span, key_already_diagnosed,
        |ctx, object| lower_property_array_assign_value_without_magic(
            ctx, object, property, index, value, span, key_already_diagnosed)) { return; }
    lower_property_array_assign_value_without_magic(ctx, object, property, index, value, span, key_already_diagnosed);
}

/// Retains declared-slot COW after special runtime getter and visibility cases are excluded.
fn lower_property_array_assign_value_without_magic(
    ctx: &mut LoweringContext<'_, '_>, object: LoweredValue, property: &str, index: LoweredValue,
    value: LoweredValue, span: Span, diagnosed: bool,
) {
    if runtime_receivers::lower(ctx, object, property, index, value, span, diagnosed) { return; }
    lower_property_array_assign_value_direct(ctx, object, property, index, value, span, diagnosed);
}

/// Reuses typed storage after class selection without recursively dispatching an erased fallback.
fn lower_property_array_assign_value_direct(
    ctx: &mut LoweringContext<'_, '_>, object: LoweredValue, property: &str, index: LoweredValue,
    value: LoweredValue, span: Span, key_already_diagnosed: bool,
) {
    if object_property_type(ctx, object.value, property)
        .is_some_and(|ty| ty.codegen_repr() == PhpType::Iterable)
    {
        lower_iterable_property_write(
            ctx,
            object,
            property,
            Some(index),
            value,
            span,
            key_already_diagnosed,
        );
        return;
    }
    if object_property_type(ctx, object.value, property)
        .is_some_and(|ty| ty.is_php_array() || ty == PhpType::Mixed)
    {
        lower_php_array_property_write(
            ctx,
            object,
            property,
            Some(index),
            value,
            span,
            key_already_diagnosed,
        );
        return;
    }
    if let Some(property_ty) = object_property_type(ctx, object.value, property)
        .filter(|ty| matches!(ty.codegen_repr(), PhpType::Buffer(_)))
    {
        let data = ctx.intern_string(property);
        let property_value = ctx.emit_value(
            Op::PropGet,
            vec![object.value],
            Some(Immediate::Data(data)),
            property_ty.clone(),
            Op::PropGet.default_effects(),
            Some(span),
        );
        let property_value =
            crate::ir_lower::ownership::acquire_if_refcounted(ctx, property_value, Some(span));
        let index = coerce_to_int_at_span(ctx, index, Some(span));
        let value = coerce_buffer_set_value(ctx, &property_ty, value, Some(span));
        ctx.emit_void(
            Op::BufferSet,
            vec![property_value.value, index.value, value.value],
            None,
            Op::BufferSet.default_effects(),
            Some(span),
        );
        crate::ir_lower::ownership::release_if_owned(ctx, property_value, Some(span));
        return;
    }
    if let Some(property_ty) =
        object_property_type(ctx, object.value, property).filter(is_indexed_array_type)
    {
        let value = ctx.retype_value_for_container_element(&property_ty, value, Some(span));
        // PHP reads a plain-variable index at STORE time, after the right-hand side, so
        // `$o->a[$i] = ($i = 1)` writes index 1. The bare-local write already used this
        // rule; sharing the helper is what keeps the two from answering differently for
        // the same source line.
        let index =
            coerce_array_key_to_int_at_span(ctx, index, Some(span), key_already_diagnosed);
        let value = coerce_indexed_array_set_value(ctx, &property_ty, value, Some(span));
        // The key and value conversions can warn, and a warning handler can replace the
        // property, so the container is fetched last, with nothing between it and the write.
        lower_property_element_write(ctx, object, property, &property_ty, value, span, |ctx, container| {
            ctx.emit_void(
                Op::ArraySet,
                vec![container.value, index.value, value.value],
                None,
                Op::ArraySet.default_effects(),
                Some(span),
            );
        });
        return;
    }
    if let Some(property_ty) =
        object_property_type(ctx, object.value, property).filter(is_assoc_array_type)
    {
        let value = ctx.retype_value_for_container_element(&property_ty, value, Some(span));
        // PHP reads a plain-variable index at STORE time, after the right-hand side, so
        // `$o->a[$i] = ($i = 1)` writes index 1. The bare-local write already used this
        // rule; sharing the helper is what keeps the two from answering differently for
        // the same source line.
        lower_property_element_write(ctx, object, property, &property_ty, value, span, |ctx, container| {
            ctx.emit_void(
                Op::HashSet,
                vec![container.value, index.value, value.value],
                key_already_diagnosed.then_some(Immediate::Bool(true)),
                Op::HashSet.default_effects(),
                Some(span),
            );
        });
        return;
    }

    if let Some(property_ty) = object_property_type(ctx, object.value, property)
        .filter(|ty| type_satisfies_array_access_for_ir(ctx, ty))
    {
        let data = ctx.intern_string(property);
        let property_value = ctx.emit_value(
            Op::PropGet,
            vec![object.value],
            Some(Immediate::Data(data)),
            property_ty,
            Op::PropGet.default_effects(),
            Some(span),
        );
        // Object offsetSet borrows its operands just like a local boxed writer.
        // Reuse its evaluation order and unwind roots for fresh keys and values.
        array_write_core::lower_boxed_array_set_values(
            ctx,
            property_value,
            index,
            value,
            span,
            false,
        );
        return;
    }

    // PHP reads a plain-variable index at STORE time, after the right-hand side, so
    // `$o->a[$i] = ($i = 1)` writes index 1. The bare-local write already used this
    // rule; sharing the helper is what keeps the two from answering differently for
    // the same source line.
    runtime_receivers::fallback(ctx, object, property, index, value, span);
}

/// Emits one element write into a typed array or hash property.
///
/// `write` receives the container and emits the set or append. The write is made in place on
/// the property's own container (`fetch_property_container_for_element_write`) whenever
/// nothing between the fetch and the store can run user code.
///
/// One case can: a boxed `mixed` value stored into concrete element storage is converted by the
/// backend inside the write itself, and that conversion can call `__toString` or raise a
/// warning. Either may replace the property, which frees the container the write borrowed.
/// Those writes keep the earlier shape instead: read the property, take a reference of its
/// own, write to that private copy and store it back. It copies the container, but the
/// conversion then runs while the write still owns what it writes to.
fn lower_property_element_write(
    ctx: &mut LoweringContext<'_, '_>,
    object: LoweredValue,
    property: &str,
    property_ty: &PhpType,
    value: LoweredValue,
    span: Span,
    write: impl FnOnce(&mut LoweringContext<'_, '_>, LoweredValue),
) {
    if !element_store_conversion_may_run_user_code(ctx, property_ty, value) {
        let container =
            fetch_property_container_for_element_write(ctx, object, property, property_ty, span);
        write(ctx, container);
        release_property_array_insert_value_after_retain(ctx, property_ty, value, span);
        return;
    }
    let data = ctx.intern_string(property);
    let property_value = ctx.emit_value(
        Op::PropGet,
        vec![object.value],
        Some(Immediate::Data(data)),
        property_ty.clone(),
        Op::PropGet.default_effects(),
        Some(span),
    );
    let property_value =
        crate::ir_lower::ownership::acquire_if_refcounted(ctx, property_value, Some(span));
    write(ctx, property_value);
    release_property_array_insert_value_after_retain(ctx, property_ty, value, span);
    ctx.emit_void(
        Op::PropSet,
        vec![object.value, property_value.value],
        Some(Immediate::Data(data)),
        Op::PropSet.default_effects(),
        Some(span),
    );
    if property_ty.codegen_repr().is_refcounted() {
        crate::ir_lower::ownership::release_if_owned(ctx, property_value, Some(span));
    }
}

/// Returns whether storing `value` as an element of `property_ty` converts it in the backend
/// in a way that can run user code: a boxed value into concrete element storage.
fn element_store_conversion_may_run_user_code(
    ctx: &LoweringContext<'_, '_>,
    property_ty: &PhpType,
    value: LoweredValue,
) -> bool {
    let Some(element_ty) = indexed_property_array_element_type(property_ty) else {
        return false;
    };
    element_ty.codegen_repr() != PhpType::Mixed
        && matches!(
            ctx.builder.value_php_type(value.value).codegen_repr(),
            PhpType::Mixed | PhpType::Union(_)
        )
}

/// Fetches a typed array or hash property as the receiver of one in-place element write.
///
/// `PropGetForWrite` separates the property's container under the `ensure_unique` convention,
/// publishes the unique container into the slot and lends it BORROWED, exactly as
/// `lower_property_array_unset` relies on. The element write then mutates the storage the
/// property owns, and the backend publishes the pointer again only when the write relocated
/// it (an indexed array that grew, or a table a warning handler shared in between).
///
/// The previous shape read the property with `PropGet`, took a reference of its own and
/// stored the result back with `PropSet`. That second reference made every write find a
/// shared container, so each element write copied the whole array or hash and then freed the
/// old one: filling a typed property was quadratic.
///
/// Nothing is stored back here, on purpose. An overwrite releases the replaced element last,
/// and that release can run a destructor which writes or replaces this same property; a
/// `PropSet` of the container fetched earlier would discard what the destructor wrote.
fn fetch_property_container_for_element_write(
    ctx: &mut LoweringContext<'_, '_>,
    object: LoweredValue,
    property: &str,
    property_ty: &PhpType,
    span: Span,
) -> LoweredValue {
    let data = ctx.intern_string(property);
    let container = ctx.emit_value(
        Op::PropGetForWrite,
        vec![object.value],
        Some(Immediate::Data(data)),
        property_ty.clone(),
        Op::PropGetForWrite.default_effects(),
        Some(span),
    );
    ctx.builder.set_value_ownership(container.value, Ownership::Borrowed);
    container
}

/// Lowers `unset($object->prop[$key])` once the receiver and the key have been evaluated.
///
/// PHP evaluates the receiver, then the key, and only then fetches the property for the write,
/// so a key expression that itself mutates the property is seen by the removal. The caller has
/// already lowered both operands in that order; the property is fetched here, last.
///
/// Both storage shapes that reach this function go through `PropGetForWrite`, which splits the
/// property's container under the `ensure_unique` convention, publishes the unique container
/// into the slot, and hands it back BORROWED from the property:
///
/// - A declared PHP `array` property keeps a boxed packed-or-hash cell; `OffsetUnset` promotes
///   the separated cell to hash storage before removing the key, exactly as the declared-array
///   local path does, so surviving keys keep their numbering.
/// - An associative property holds a raw hash; `HashUnset` removes the key from the separated
///   table, which is already unique, so the backend's own split is a no-op.
/// - A boxed `Mixed` property (`property_ty == Mixed`, an untyped slot widened by an earlier
///   `unset($o->prop)` or a `mixed`/`?array` declaration) goes through `OffsetUnset` like the
///   declared-array cell; the backend leaves a null cell alone and refuses a scalar with PHP's
///   `Error`. A removed untyped slot is recreated as null by the fetch, as PHP does.
///
/// No independent PHP array copy is in flight across removal. The backend can retain the same
/// hash in an unwind-visible scope when key conversion can invoke a warning handler.
/// That matters because `__rt_hash_unset`
/// releases the removed value last, and that release can run a destructor which throws or
/// writes the property again. An acquired copy of the property value, as the element WRITE
/// path uses, would leak on the throw (the unwinder cannot see it) and, stored back with
/// `PropSet`, would discard the destructor's write. A `$copy = $o->items` taken earlier still
/// keeps its own container, because the separation happens before the removal.
///
/// A packed indexed `array<T>` property never reaches this function: removing a key leaves a
/// hole, so the storage would have to become a hash, and a property slot's representation is
/// shared by every reader of the class. The caller refuses that shape instead.
///
/// Returns the runtime removal flag, which is set only when the removed value may own a graph
/// that can close a cycle (any value but int, float, bool, string or null).
pub(crate) fn lower_property_array_unset(
    ctx: &mut LoweringContext<'_, '_>,
    object: LoweredValue,
    property: &str,
    property_ty: &PhpType,
    index: LoweredValue,
    span: Span,
) -> LoweredValue {
    let data = ctx.intern_string(property);
    let (container_ty, remove) = if property_ty.is_php_array() {
        (PhpType::php_array(), Op::OffsetUnset)
    } else if *property_ty == PhpType::Mixed {
        (PhpType::Mixed, Op::OffsetUnset)
    } else {
        (property_ty.clone(), Op::HashUnset)
    };
    let container = ctx.emit_value(
        Op::PropGetForWrite,
        vec![object.value],
        Some(Immediate::Data(data)),
        container_ty,
        Op::PropGetForWrite.default_effects(),
        Some(span),
    );
    ctx.builder.set_value_ownership(container.value, Ownership::Borrowed);
    // The runtime flag reports a removed value that may own a cycle-capable graph.
    ctx.emit_value(
        remove,
        vec![container.value, index.value],
        None,
        PhpType::Bool,
        remove.default_effects(),
        Some(span),
    )
}

/// Separates a declared PHP array property before mutating its packed-or-hash boxed payload.
/// `PropGetForWrite` publishes the detached cell and returns a borrow owned by the property.
/// `key_already_diagnosed` lets the boxed writer rebuild a float key its read already reported.
fn lower_php_array_property_write(
    ctx: &mut LoweringContext<'_, '_>,
    object: LoweredValue,
    property: &str,
    index: Option<LoweredValue>,
    value: LoweredValue,
    span: Span,
    key_already_diagnosed: bool,
) {
    // A `mixed` property may hold a scalar or `false`, which the boxed writers reject or
    // convert as PHP does instead of dropping the write.
    let mixed = object_property_type(ctx, object.value, property)
        .is_some_and(|ty| ty == PhpType::Mixed);
    let storage = if mixed { PhpType::Mixed } else { PhpType::php_array() };
    let array = fetch_property_for_write(ctx, object, property, storage, span);
    if mixed {
        let Some(index) = index else {
            lower_mixed_property_append(ctx, array, value, span);
            return;
        };
        array_write_core::lower_boxed_array_set_values(
            ctx, array, index, value, span, key_already_diagnosed,
        );
        return;
    }
    if let Some(index) = index {
        ctx.emit_void(
            Op::RuntimeCall,
            vec![array.value, index.value, value.value],
            key_already_diagnosed.then_some(Immediate::Bool(true)),
            effects_lookup::runtime_effects(),
            Some(span),
        );
        release_persisted_string_operand(ctx, index, span);
    } else {
        ctx.emit_void(
            Op::MixedArrayAppend,
            vec![array.value, value.value],
            None,
            Op::MixedArrayAppend.default_effects(),
            Some(span),
        );
    }
    if ctx.value_is_owning_temporary(value) {
        crate::ir_lower::ownership::release_if_owned(ctx, value, Some(span));
    }
}

/// Borrows a declared property's writable container.
fn fetch_property_for_write(
    ctx: &mut LoweringContext<'_, '_>, object: LoweredValue, property: &str, storage: PhpType, span: Span,
) -> LoweredValue {
    let data = ctx.intern_string(property);
    let array = ctx.emit_value(
        Op::PropGetForWrite,
        vec![object.value], Some(Immediate::Data(data)), storage,
        Op::PropGetForWrite.default_effects(),
        Some(span),
    );
    ctx.builder.set_value_ownership(array.value, Ownership::Borrowed);
    array
}

/// Runs `update` after PHP's write fetch of an unhooked `mixed` property, so `false` converts and
/// scalars throw before the element read. When the deprecation handler replaced the property, PHP
/// drops the update: `detached` runs instead. Other properties run `update` directly.
fn with_mixed_property_fetched_for_update(
    ctx: &mut LoweringContext<'_, '_>, object: LoweredValue, property: &str, span: Span,
    update: impl FnOnce(&mut LoweringContext<'_, '_>), detached: impl FnOnce(&mut LoweringContext<'_, '_>),
) {
    let ty = ctx.builder.value_php_type(object.value);
    let hooked = crate::ir_lower::expr::singular_object_class(&ty)
        .and_then(|(class, _)| ctx.classes.get(class.trim_start_matches('\\')))
        .and_then(|info| info.property_hooks.get(property))
        .is_some_and(|hooks| hooks.any());
    if hooked || object_property_type(ctx, object.value, property) != Some(PhpType::Mixed) {
        update(ctx);
        return;
    }
    let array = fetch_property_for_write(ctx, object, property, PhpType::Mixed, span);
    // The callback may release the property's box: keep one owner across it.
    let (array, owner) = super::nested_array_writes::root_static_update_receiver(ctx, array, span);
    let attached = super::static_false_parent::normalize_for_update(ctx, array, span);
    let initialized = ctx.initialized_slots_snapshot();
    let run = ctx.builder.create_named_block("property.update.attached", Vec::new());
    let skip = ctx.builder.create_named_block("property.update.detached", Vec::new());
    let done = ctx.builder.create_named_block("property.update.done", Vec::new());
    ctx.builder.terminate(Terminator::CondBr {
        cond: attached.value, then_target: run, then_args: Vec::new(),
        else_target: skip, else_args: Vec::new(),
    });
    ctx.builder.position_at_end(run);
    if super::nested_write_guards::guard_scalar_write_parent(ctx, array, span) {
        update(ctx);
        branch_to(ctx, done);
    }
    let updated = ctx.initialized_slots_snapshot();
    ctx.builder.position_at_end(skip);
    ctx.restore_initialized_slots(initialized);
    detached(ctx);
    branch_to(ctx, done);
    ctx.builder.position_at_end(done);
    let skipped = ctx.initialized_slots_snapshot();
    ctx.restore_initialized_slots(updated.intersection(&skipped).copied().collect());
    if let Some(owner) = owner {
        crate::ir_lower::expr::retire_owned_call_operand(ctx, owner, span);
    }
}

/// Appends to a `mixed` property after rejecting scalars and converting `false`.
///
/// The property's box is rooted first: the deprecation handler may replace the property and
/// release it, and the append then lands in the detached box.
fn lower_mixed_property_append(
    ctx: &mut LoweringContext<'_, '_>, array: LoweredValue, value: LoweredValue, span: Span,
) {
    if !super::nested_write_guards::guard_array_push_parent(ctx, array, value, &[], span) {
        return;
    }
    let (array, owner) = super::nested_array_writes::root_static_update_receiver(ctx, array, span);
    let append = |ctx: &mut LoweringContext<'_, '_>| {
        ctx.emit_void(Op::MixedArrayAppend, vec![array.value, value.value], None,
            Op::MixedArrayAppend.default_effects(), Some(span));
        if ctx.value_is_owning_temporary(value) {
            crate::ir_lower::ownership::release_if_owned(ctx, value, Some(span));
        }
    };
    let pending = super::nested_false_errors::capture(ctx, array, span);
    super::nested_false_errors::handle_pending(ctx, pending, None, span, append);
    append(ctx);
    if let Some(owner) = owner {
        crate::ir_lower::expr::retire_owned_call_operand(ctx, owner, span);
    }
}

/// Mutates an erased array-or-Traversable property and publishes any COW replacement.
fn lower_iterable_property_write(
    ctx: &mut LoweringContext<'_, '_>,
    object: LoweredValue,
    property: &str,
    index: Option<LoweredValue>,
    value: LoweredValue,
    span: Span,
    key_already_diagnosed: bool,
) {
    let data = ctx.intern_string(property);
    let current = ctx.emit_owned_value(
        Op::PropGet,
        vec![object.value],
        Some(Immediate::Data(data)),
        PhpType::Iterable,
        Op::PropGet.default_effects(),
        Some(span),
    );
    let boxed = ctx.box_value_as_mixed(current, PhpType::Mixed, Some(span));
    let (boxed, owner) = crate::ir_lower::expr::root_owned_call_operand(ctx, boxed, span);
    let borrowed = ctx.emit_value(
        Op::Borrow,
        vec![boxed.value],
        None,
        PhpType::Mixed,
        Op::Borrow.default_effects(),
        Some(span),
    );
    ctx.builder
        .set_value_ownership(borrowed.value, Ownership::Borrowed);
    if let Some(index) = index {
        string_offset_writes::lower_boxed_set(
            ctx,
            borrowed,
            index,
            value,
            span,
            key_already_diagnosed,
        );
    } else if !native_dimension_append::lower(ctx, borrowed, value, span, |ctx, array, value| {
        ctx.emit_void(
            Op::MixedArrayAppend,
            vec![array.value, value.value],
            None,
            Op::MixedArrayAppend.default_effects(),
            Some(span),
        );
    }) {
        ctx.emit_void(
            Op::MixedArrayAppend,
            vec![borrowed.value, value.value],
            None,
            Op::MixedArrayAppend.default_effects(),
            Some(span),
        );
    }
    ctx.emit_void(
        Op::PropSet,
        vec![object.value, borrowed.value],
        Some(Immediate::Data(data)),
        Op::PropSet.default_effects(),
        Some(span),
    );
    if ctx.value_is_owning_temporary(value) {
        crate::ir_lower::ownership::release_if_owned(ctx, value, Some(span));
    }
    if let Some(owner) = owner {
        crate::ir_lower::expr::retire_owned_call_operand(ctx, owner, span);
    }
}

/// Releases a temporary assigned into an object property after `PropSet` retains or boxes it.
pub(in crate::ir_lower) fn release_property_assignment_source_after_retaining_store(
    ctx: &mut LoweringContext<'_, '_>,
    property_ty: &PhpType,
    value: LoweredValue,
    span: Span,
) {
    if !ctx.value_is_owning_temporary(value) {
        return;
    }
    if !property_store_keeps_independent_ref(property_ty, &ctx.builder.value_php_type(value.value))
    {
        return;
    }
    crate::ir_lower::ownership::release_if_owned(ctx, value, Some(span));
}

/// Releases an element temporary after a property-array write retains it for storage.
pub(super) fn release_property_array_insert_value_after_retain(
    ctx: &mut LoweringContext<'_, '_>,
    property_ty: &PhpType,
    value: LoweredValue,
    span: Span,
) {
    if !property_array_insert_retains_value(ctx, property_ty, value) {
        return;
    }
    if ctx.value_is_owning_temporary(value) {
        crate::ir_lower::ownership::release_if_owned(ctx, value, Some(span));
    }
}

/// Returns true when the backend insert helper takes its own reference to the element value.
///
/// Three disciplines meet here, and only the first needs a release:
///
/// - **Indexed storage** (`__rt_array_set_*`, `__rt_array_push_*`): the value is incref'd into
///   the slot unconditionally, so an owning temporary keeps a reference nobody consumes.
/// - **Mixed-element indexed storage from a concrete value**: codegen boxes the value first,
///   and the boxing path releases the box it made, so releasing here would double-free.
/// - **Assoc storage** (`__rt_hash_set`): the value is only incref'd when it cannot hand over
///   its own reference (`value_can_own_mixed_box_source`), so an owning temporary is moved in
///   and the store consumes it.
///
/// A Mixed-element *indexed* array fed an already-boxed Mixed value therefore falls in the
/// first group, not the second: nothing boxes, the incref still fires, and without the release
/// every `$o->items[0] += 1` / `$o->items[] = f()` leaks one Mixed cell (issue #1041).
fn property_array_insert_retains_value(
    ctx: &LoweringContext<'_, '_>,
    property_ty: &PhpType,
    value: LoweredValue,
) -> bool {
    let Some(elem_ty) = indexed_property_array_element_type(property_ty) else {
        return false;
    };
    if !matches!(elem_ty.codegen_repr(), PhpType::Mixed | PhpType::Callable) {
        return true;
    }
    if !matches!(property_ty.codegen_repr(), PhpType::Array(_)) {
        return false;
    }
    matches!(
        ctx.builder.value_php_type(value.value).codegen_repr(),
        PhpType::Mixed | PhpType::Union(_)
    )
}

/// Returns whether a property store creates a distinct retained/boxed owner for the value.
pub(super) fn property_store_keeps_independent_ref(property_ty: &PhpType, value_ty: &PhpType) -> bool {
    let property_ty = property_ty.codegen_repr();
    let value_ty = value_ty.codegen_repr();
    // Mixed slots retain when EIR owns source cleanup, including a release on a readonly
    // error sibling. Keep a normal-path release and an unwind pin instead of assuming adoption.
    if matches!(value_ty, PhpType::Mixed | PhpType::Union(_))
        && matches!(property_ty, PhpType::Int | PhpType::Bool | PhpType::Float | PhpType::TaggedScalar)
    {
        return true;
    }
    // Callable slots retain through the descriptor ABI, outside is_refcounted().
    if matches!(property_ty, PhpType::Str | PhpType::Callable) {
        return true;
    }
    property_ty.is_refcounted()
}

/// Returns the element type for property arrays that use retaining indexed/hash helpers.
pub(super) fn indexed_property_array_element_type(property_ty: &PhpType) -> Option<PhpType> {
    match property_ty.codegen_repr() {
        PhpType::Array(elem_ty) => Some(elem_ty.codegen_repr()),
        PhpType::AssocArray { value, .. } => Some(value.codegen_repr()),
        _ => None,
    }
}
