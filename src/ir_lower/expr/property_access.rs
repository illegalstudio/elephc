//! Purpose:
//! Reference assignment and instance or static property reads.
//!
//! Called from:
//! - `crate::ir_lower::expr`.
//!
//! Key details:
//! - Preserves source-order evaluation, EIR typing, effects, and ownership contracts.

use super::*;

mod accessor_references;
pub(super) mod native_xml_reads;
mod runtime_hooks;
mod reference_arguments;
pub(crate) use reference_arguments::lower_runtime_reference_argument;
mod write_dimensions;
pub(crate) use write_dimensions::{lower_native_dimension_write_select, may_have_native_xml_dimensions};
pub(crate) use write_dimensions::lower_native_dimension_incdec_select_from_values;
pub(super) mod write_select;
pub(crate) use write_select::lower_property_write_receiver;
pub(crate) use write_select::lower_property_reference_receiver;
pub(crate) use write_select::defer_native_property_write_receiver;
pub(super) use write_select::lower_property_write_prelude;

/// Borrows guarded XML storage, narrowing opaque object metadata while preserving boxed unions.
pub(crate) fn borrow_native_xml_property_receiver(
    ctx: &mut LoweringContext<'_, '_>, object: LoweredValue, span: Span,
) -> LoweredValue {
    let object_type = ctx.builder.value_php_type(object.value);
    let ty = if object_type.codegen_repr() == PhpType::Mixed {
        PhpType::Mixed
    } else if is_opaque_property_object(ctx, &object_type) {
        PhpType::Object("SimpleXMLElement".into())
    } else {
        object_type
    };
    let receiver = ctx.emit_value(Op::Borrow, vec![object.value], None, ty,
        Op::Borrow.default_effects(), Some(span));
    ctx.builder.set_value_ownership(receiver.value, Ownership::Borrowed);
    receiver
}

/// Tests whether a boxed receiver may require the native XML property protocol.
pub(super) fn needs_native_xml_property_dispatch(
    ctx: &LoweringContext<'_, '_>, object: &Expr, property: &str,
) -> bool {
    !property.starts_with("__elephc_") && ctx.classes.contains_key("SimpleXMLElement")
        && {
            let ty = super::array_cast_source::array_cast_source_type_for_ir(ctx, object);
            matches!(ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_))
                || is_opaque_property_object(ctx, &ty)
        }
}

/// Recognizes raw object storage whose class and properties are resolved at runtime.
pub(super) fn is_opaque_property_object(ctx: &LoweringContext<'_, '_>, ty: &PhpType) -> bool {
    matches!(ty.codegen_repr(), PhpType::Object(class)
        if class.is_empty() || ctx.interfaces.contains_key(&class))
}

/// Uses the existing Mixed property ladders for bare-object and interface storage.
pub(crate) fn box_opaque_property_receiver(ctx: &mut LoweringContext<'_, '_>, object: LoweredValue, span: Span) -> LoweredValue {
    let ty = ctx.builder.value_php_type(object.value);
    if is_opaque_property_object(ctx, &ty) { ctx.box_value_as_mixed(object, PhpType::Mixed, Some(span)) }
    else { object }
}

/// Performs a native-aware isset probe after receiver evaluation.
pub(super) fn lower_boxed_xml_property_isset(
    ctx: &mut LoweringContext<'_, '_>, object: LoweredValue, property: &str, expr: &Expr,
) -> LoweredValue { native_xml_reads::isset(ctx, object, property, expr) }

/// Removes a boxed native XML property or an ordinary runtime object property.
pub(super) fn lower_boxed_xml_property_unset(
    ctx: &mut LoweringContext<'_, '_>, object: LoweredValue, property: &str, expr: &Expr,
) { native_xml_reads::unset(ctx, object, property, expr); }

/// Removes a native XML property selected by an already evaluated runtime name.
pub(super) fn lower_boxed_xml_dynamic_property_unset(
    ctx: &mut LoweringContext<'_, '_>, object: LoweredValue, property: LoweredValue, expr: &Expr,
) { native_xml_reads::dynamic_unset(ctx, object, property, expr); }

/// Resolves a native property method from a lowered receiver's precise class.
pub(super) fn native_property_method_for_value(
    ctx: &LoweringContext<'_, '_>, value: ValueId, property: &str,
    operation: elephc_builtin_contract::ObjectProperty,
) -> Option<&'static str> {
    let ty = ctx.builder.value_php_type(value);
    let (class, _) = singular_object_class(&ty)?;
    crate::types::builtin_classes::native_property_method(class, property, operation, ctx.classes)
}

/// Lowers an object property read.
pub(super) fn lower_property_get(
    ctx: &mut LoweringContext<'_, '_>,
    object: &Expr,
    property: &str,
    op: Op,
    expr: &Expr,
) -> LoweredValue {
    let object = lower_expr(ctx, object);
    lower_property_get_from_value(ctx, object, property, op, expr)
}

/// Lowers `$target = &$obj->prop`: binds the local `$target` to the reference cell
/// stored in the object's reference-property slot, so reads/writes of either side go
/// through the same cell (write-through). The property was promoted to a reference
/// property by the checker, so its slot holds a live cell pointer.
pub(crate) fn lower_ref_assign_property(
    ctx: &mut LoweringContext<'_, '_>,
    target: &str,
    source: &Expr,
    span: Span,
) {
    let ExprKind::PropertyAccess { object, property } = &source.kind else {
        return;
    };
    // Call-boundary rewrites re-read the receiver to write the property back. A plain
    // variable (or `$this`) stays addressable for the alias lifetime; any other receiver is
    // lowered once and not recorded, because re-evaluating it would not name the same object.
    let stable_object = matches!(object.kind, ExprKind::Variable(_) | ExprKind::This)
        .then(|| (**object).clone());
    let this_payload = closure_this_property_payload(ctx, object, property);
    let object = lower_expr(ctx, object);
    if this_payload.is_some() {
        bind_property_reference_cell(
            ctx, target, object, property, source, span, stable_object.as_ref(), this_payload,
        );
        return;
    }
    // SimpleXML properties are views into the document tree, not shared reference cells.
    // PHP seeds the new reference with the (auto-vivified) child view, so writes through
    // `$ref` replace only that independent cell and leave the XML tree untouched.
    if reference_targets_native_xml_property(ctx, object.value, property) {
        lower_native_xml_property_reference(
            ctx, target, object, property, source, span, stable_object.as_ref(),
        );
        return;
    }
    let object = box_opaque_property_receiver(ctx, object, span);
    if accessor_references::lower(
        ctx, target, object, property, source, span, stable_object.as_ref(),
    ) {
        return;
    }
    bind_property_reference_cell(
        ctx, target, object, property, source, span, stable_object.as_ref(), None,
    );
}

/// Returns the concrete cell payload of `$this->property` inside a closure, if it has one.
///
/// A closure's `$this` arrives boxed because `Closure::bind` can replace it, but the checker
/// types the alias from the enclosing class, so that class decides the payload.
fn closure_this_property_payload(
    ctx: &LoweringContext<'_, '_>, object: &Expr, property: &str,
) -> Option<PhpType> {
    if !matches!(object.kind, ExprKind::This)
        || !ctx.has_local_slot("this")
        || ctx.local_type("this").codegen_repr() != PhpType::Mixed
    {
        return None;
    }
    property_access_expr_type_for_ir(ctx, object, property)
        .filter(|ty| ty.codegen_repr() != PhpType::Mixed)
}

/// Returns the payload an alias of a boxed receiver's `$property` cell must be read with.
///
/// The cell holds its class's own representation, so typing the alias `Mixed` because the
/// RECEIVER is boxed would store a box pointer into, say, a string cell. A nullable receiver
/// still names its class. Otherwise the classes that keep the property in a reference cell
/// decide together, and `Mixed` is the answer when they disagree: the checked load then raises
/// for the classes whose cell is not boxed.
fn boxed_receiver_property_payload(
    ctx: &LoweringContext<'_, '_>, object: crate::ir::ValueId, property: &str,
) -> PhpType {
    let cell_payload = |class: &str| {
        let info = ctx.classes.get(class)?;
        let index = scoped_property_index(ctx, class, property)?;
        info.property_slot_is_reference(index, property)
            .then(|| normalize_value_php_type(info.properties[index].1.codegen_repr()))
    };
    if let Some((class, _)) = singular_object_class(&ctx.builder.value_php_type(object)) {
        if let Some(payload) = cell_payload(class.trim_start_matches('\\')) {
            return payload;
        }
    }
    let mut payloads = ctx.classes.keys().filter_map(|class| cell_payload(class));
    let Some(first) = payloads.next() else { return PhpType::Mixed; };
    // Exact agreement: two object classes share a layout, but the alias must not claim either.
    if payloads.all(|payload| payload == first) {
        first
    } else {
        PhpType::Mixed
    }
}

/// Returns whether a property reference must follow the native XML selection protocol.
///
/// A concrete SimpleXML receiver is decided statically. An erased or opaque receiver is
/// decided at run time by `lower_native_xml_property_reference`: ordinary objects keep the
/// shared property cell, while XML views take an independent value cell.
fn reference_targets_native_xml_property(
    ctx: &LoweringContext<'_, '_>, object: crate::ir::ValueId, property: &str,
) -> bool {
    if property.starts_with("__elephc_") || !ctx.classes.contains_key("SimpleXMLElement") {
        return false;
    }
    let ty = ctx.builder.value_php_type(object).codegen_repr();
    if matches!(ty, PhpType::Mixed | PhpType::Union(_)) || is_opaque_property_object(ctx, &ty) {
        return true;
    }
    singular_object_class(&ty).is_some_and(|(class, _)|
        crate::types::builtin_classes::native_property_method(
            class, property, elephc_builtin_contract::ObjectProperty::ReferenceSelect, ctx.classes,
        ).is_some())
}

/// Binds the target to the XML reference selection or to the ordinary shared property cell.
fn lower_native_xml_property_reference(
    ctx: &mut LoweringContext<'_, '_>, target: &str, object: LoweredValue,
    property: &str, source: &Expr, span: Span, stable_object: Option<&Expr>,
) {
    let method = elephc_builtin_contract::lookup_class("SimpleXMLElement")
        .and_then(|class| class.operators)
        .and_then(|operators| operators.property_method(
            elephc_builtin_contract::ObjectProperty::ReferenceSelect))
        .expect("native XML reference adapter is catalogued");
    let name = Expr::new(ExprKind::StringLiteral(property.into()), source.span);
    if native_property_method_for_value(
        ctx, object.value, property, elephc_builtin_contract::ObjectProperty::ReferenceSelect,
    ).is_some() {
        let value = lower_method_call_with_receiver_direct(
            ctx, object, method, &[name], Op::MethodCall, source,
        );
        bind_independent_property_reference(ctx, target, value, span);
        return;
    }
    // -- erased receiver: keep ordinary objects on their shared cell and give XML a value cell --
    let (object, owner) = root_owned_call_operand(ctx, object, span);
    let class = ctx.intern_class_name("SimpleXMLElement");
    let condition = ctx.emit_value(Op::InstanceOf, vec![object.value],
        Some(Immediate::Data(class)), PhpType::Bool,
        Op::InstanceOf.default_effects(), Some(span));
    let initial = ctx.initialized_slots_snapshot();
    let native = ctx.builder.create_named_block("xml.property_reference", Vec::new());
    let regular = ctx.builder.create_named_block("xml.property_reference.fallback", Vec::new());
    let merge = ctx.builder.create_named_block("xml.property_reference.merge", Vec::new());
    ctx.builder.terminate(Terminator::CondBr {
        cond: condition.value,
        then_target: native,
        then_args: Vec::new(),
        else_target: regular,
        else_args: Vec::new(),
    });
    ctx.builder.position_at_end(native);
    let receiver = borrow_native_xml_property_receiver(ctx, object, span);
    let value = lower_method_call_with_receiver_direct(
        ctx, receiver, method, &[name], Op::MethodCall, source,
    );
    bind_independent_property_reference(ctx, target, value, span);
    branch_to(ctx, merge);
    let native_initialized = ctx.initialized_slots_snapshot();
    ctx.builder.position_at_end(regular);
    ctx.restore_initialized_slots(initial.clone());
    let receiver = borrow_rooted_receiver(ctx, object, owner.is_some(), span);
    bind_property_reference_cell(ctx, target, receiver, property, source, span, stable_object, None);
    branch_to(ctx, merge);
    let regular_initialized = ctx.initialized_slots_snapshot();
    ctx.builder.position_at_end(merge);
    ctx.restore_initialized_slots(merge_initialized_slots_for_expr(
        &initial, native_initialized, true, regular_initialized, true,
    ));
    if let Some(owner) = owner { retire_owned_call_operand(ctx, owner, span); }
}

/// Lends out a receiver a published operand owner already keeps alive, so that binding its
/// property does not release the owner's reference a second time.
fn borrow_rooted_receiver(
    ctx: &mut LoweringContext<'_, '_>, object: LoweredValue, rooted: bool, span: Span,
) -> LoweredValue {
    if !rooted { return object; }
    let ty = ctx.builder.value_php_type(object.value);
    let receiver = ctx.emit_value(Op::Borrow, vec![object.value], None, ty,
        Op::Borrow.default_effects(), Some(span));
    ctx.builder.set_value_ownership(receiver.value, Ownership::Borrowed);
    receiver
}

/// Seeds an independent managed reference cell with the selected XML view.
fn bind_independent_property_reference(
    ctx: &mut LoweringContext<'_, '_>, target: &str, value: LoweredValue, span: Span,
) {
    store_value_into_temp(ctx, target, PhpType::Mixed, value, span);
    ctx.promote_local_ref_cell(target, Some(span));
}

/// Binds the target to the object's shared reference-property cell.
///
/// A boxed receiver's load checks the runtime class, so one that stores another layout raises
/// instead of being misread. `this_payload` is the payload a closure's `$this` settles.
fn bind_property_reference_cell(
    ctx: &mut LoweringContext<'_, '_>, target: &str, object: LoweredValue,
    property: &str, source: &Expr, span: Span, stable_object: Option<&Expr>,
    this_payload: Option<PhpType>,
) {
    let boxed_receiver = matches!(
        ctx.builder.value_php_type(object.value).codegen_repr(),
        PhpType::Mixed | PhpType::Union(_)
    );
    // The checked load can throw, and only a published owner releases the box then.
    let (object, owner) = if boxed_receiver {
        let (object, owner) = root_owned_call_operand(ctx, object, span);
        (borrow_rooted_receiver(ctx, object, owner.is_some(), span), owner)
    } else {
        (object, None)
    };
    let this_payload_is_none = this_payload.is_none();
    let (op, pointer_type, value_type) = if boxed_receiver {
        let payload = this_payload
            .unwrap_or_else(|| boxed_receiver_property_payload(ctx, object.value, property));
        (Op::LoadPropRefCellChecked, payload.clone(), payload)
    } else {
        (
            Op::LoadPropRefCell,
            PhpType::Pointer(None),
            property_get_result_type(ctx, object.value, property, Op::PropGet, source),
        )
    };
    // The hash entry of a dynamic property always owns its cell.
    let class_owns_cell = |class: &str| ctx.classes.get(class).is_some_and(|info|
        scoped_property_index(ctx, class, property).is_none_or(|index|
            !info.property_slot_is_reference(index, property) || info.property_slot_owns_reference(index)));
    let owns_cell = match ctx.builder.value_php_type(object.value).codegen_repr() {
        PhpType::Object(class) => class_owns_cell(&class),
        _ => this_payload_is_none && ctx.classes.keys().all(|class| class_owns_cell(class)),
    };
    let data = ctx.intern_string(property);
    let cell_ptr = ctx.emit_value(
        op,
        vec![object.value],
        Some(Immediate::Data(data)),
        pointer_type,
        op.default_effects(),
        Some(span),
    );
    // A later write-back re-reads this alias source for a *borrowed* property cell. Snapshot a
    // stable receiver now so a subsequent `$object = ...` cannot redirect the write to a
    // different object's property. An owned cell is written directly through the alias, so it
    // needs no receiver snapshot and must not keep an extra owning local across `eval()`.
    let alias_object = if owns_cell {
        None
    } else {
        stable_object.map(|_| {
            let ty = ctx.builder.value_php_type(object.value).clone();
            let temp = ctx.declare_synthetic_php_local(ty.clone());
            store_value_into_temp(
                ctx,
                &temp,
                ty,
                LoweredValue { value: object.value, ir_type: object.ir_type },
                span,
            );
            temp
        })
    };
    if owns_cell {
        ctx.bind_owned_local_ref_cell_ptr(target, cell_ptr, value_type, Some(span));
        release_owning_receiver_temporary(ctx, object, span);
    } else {
        ctx.bind_local_ref_cell_ptr(target, cell_ptr, value_type, Some(span));
    }
    if let Some(alias_object) = alias_object {
        ctx.property_ref_alias_sources.insert(
            target.to_string(),
            Expr::new(
                ExprKind::PropertyAccess {
                    object: Box::new(Expr::new(
                        ExprKind::Variable(alias_object),
                        source.span,
                    )),
                    property: property.to_string(),
                },
                source.span,
            ),
        );
    }
    if let Some(owner) = owner {
        retire_owned_call_operand(ctx, owner, span);
    }
}

/// Binds a local alias directly to a native static property's process-lifetime storage slot.
///
/// The static symbol owns its payload, so the alias itself is borrowed. Container replacements
/// written through the alias are immediately visible through `C::$property`, and the same alias
/// gives `IterStart` a local origin that can reload the replacement after hash growth.
pub(crate) fn lower_ref_assign_static_property(
    ctx: &mut LoweringContext<'_, '_>,
    target: &str,
    source: &Expr,
    span: Span,
) {
    let ExprKind::StaticPropertyAccess { receiver, property } = &source.kind else {
        return;
    };
    let name = format!("{}::{}", receiver_name(receiver), property);
    let data = ctx.intern_string(&name);
    let value_type = static_property_result_type(ctx, receiver, property, source);
    let cell_ptr = ctx.emit_value(
        Op::LoadStaticPropertyRefCell,
        Vec::new(),
        Some(Immediate::Data(data)),
        PhpType::Pointer(None),
        Op::LoadStaticPropertyRefCell.default_effects(),
        Some(span),
    );
    ctx.bind_local_ref_cell_ptr(target, cell_ptr, value_type, Some(span));
}

/// Lowers `$local = &$GLOBALS['name']`: binds the local to the program global's reference
/// cell.
///
/// The cell is the same storage `global $name` uses, so writes through either name observe
/// each other. An absent global gets the symbol's zero-initialized cell; the first write through
/// the alias creates PHP's global value.
pub(crate) fn lower_ref_assign_program_global(
    ctx: &mut LoweringContext<'_, '_>,
    target: &str,
    name: &str,
    span: Span,
) {
    let data = ctx.intern_global_name(name);
    let cell = ctx.emit_value(
        Op::LoadGlobalRefCell,
        Vec::new(),
        Some(Immediate::GlobalName(data)),
        PhpType::Pointer(None),
        Op::LoadGlobalRefCell.default_effects(),
        Some(span),
    );
    ctx.bind_local_ref_cell_ptr(target, cell, PhpType::Mixed, Some(span));
}

/// Lowers `$target = &call()`: binds `$target` to the reference cell returned by a
/// by-reference-returning callee.
///
/// The staging that adopts the transferred cell is declared and PUBLISHED in the unwind chain
/// before the source expression is lowered. That ordering is what makes the lease survive a
/// same-frame catch: the record nests outside every root the call's own arguments publish, so it
/// is still live while the callee's argument temporaries are retired, while an owning receiver is
/// destroyed, and while this function retires whatever `$target` was bound to before. Any of
/// those steps can run a destructor that throws, and none of them may leave the lease held with
/// nothing to release it.
///
/// Only a call whose SELECTED lowering actually returns a raw cell can be bound, which
/// `finish_reference_return_call` reports by adopting into that staging. A statically declared
/// by-reference signature is NOT sufficient on its own, because a call that reaches a dynamic
/// descriptor invoker gets an ordinary owned `Mixed` copy back and the invoker retires the cell
/// (`codegen::runtime_callable_invoker::reference_return`). Binding that value as a cell pointer
/// would dereference a payload word as an address, so an unadopted result is refused with a
/// compile diagnostic instead, and the target is bound to its own managed cell so the remaining
/// lowering stays well formed.
pub(crate) fn lower_ref_assign_call(
    ctx: &mut LoweringContext<'_, '_>,
    target: &str,
    source: &Expr,
    span: Span,
) {
    let (staged, owner) = ctx.predeclare_returned_ref_cell_staging();
    register_owned_call_operand(ctx, owner, span);
    let previous = ctx
        .reference_call_context
        .replace(crate::ir_lower::context::ReferenceCallContext {
            depth: ctx.expression_depth + 1,
            staged: staged.clone(),
            adopted: false,
        });
    let result = lower_expr(ctx, source);
    let adopted = ctx
        .reference_call_context
        .take()
        .is_some_and(|context| context.adopted);
    ctx.reference_call_context = previous;
    if !adopted {
        // The staging slot stayed zero, so detaching its record releases nothing.
        unregister_owned_call_operand(ctx, owner, span);
        crate::ir_lower::diagnostics::refuse(
            span,
            "Unsupported reference assignment: this compiler transfers a reference only from a \
             call it resolves to a by-reference-returning function, method, static method or \
             closure. PHP also allows the reference here, but the selected lowering hands back a \
             copied value rather than the callee's reference cell",
        );
        let value_type = ctx.builder.value_php_type(result.value);
        ctx.store_local(target, result, value_type, Some(span));
        ctx.promote_local_ref_cell(target, Some(span));
        return;
    }
    // Publish the new alias before the old payload's last release can throw. The extra old
    // owner delays that destructor without changing the existing rebinding/owner primitives.
    let previous_owner = super::reference_returns::root_previous_reference_binding(ctx, target, span);
    ctx.alias_local_ref_cell(target, &staged, Some(span));
    if let Some(previous_owner) = previous_owner {
        super::reference_returns::retire_previous_reference_binding(ctx, previous_owner, span);
    }
    // The target now owns the returned cell, including when old-payload retirement threw.
    unregister_owned_call_operand(ctx, owner, span);
    ctx.release_ref_cell_owner(&staged, Some(span));
    // `function &grab(&$x) { return $x; }` transfers the parameter's storage. When that
    // parameter was an object property, the call lowered through a hidden temp, so the
    // returned cell aliases the temp rather than the property. Rebind the target to the
    // property place itself so later writes through `$target` reach `$obj->prop`.
    if let Some(property) = aliased_property_argument(ctx, source) {
        lower_ref_assign_property(ctx, target, &property, span);
    }
}

/// Returns a property argument whose by-reference storage the callee provably returns.
fn aliased_property_argument(
    ctx: &LoweringContext<'_, '_>,
    source: &Expr,
) -> Option<Expr> {
    let ExprKind::FunctionCall { name, args } = &source.kind else {
        return None;
    };
    let signature = ctx.functions.get(name.as_str())?;
    if !signature.by_ref_return {
        return None;
    }
    let alias = ctx.return_alias_summaries.function(name.as_str())?;
    for (index, arg) in args.iter().enumerate() {
        let place = match &arg.kind {
            ExprKind::NamedArg { value, .. } => value.as_ref(),
            _ => arg,
        };
        if matches!(place.kind, ExprKind::PropertyAccess { .. })
            && alias.proven_aliases_parameter(index)
        {
            return Some(place.clone());
        }
    }
    None
}

/// Lowers `$target =& $arr[idx]` using the ownership represented by the container.
///
/// The addressable receiver is first represented by a local alias and normalized to hash storage.
/// Its entry then owns a managed tag-11 cell, so the new local can outlive replacement or
/// destruction of the parent. This also gives copy-on-write and growth a writable place where
/// they can publish a replacement reached through a static property or nested element.
pub(crate) fn lower_ref_assign_array_elem(
    ctx: &mut LoweringContext<'_, '_>,
    target: &str,
    source: &Expr,
    span: Span,
) {
    let ExprKind::ArrayAccess { array, index } = &source.kind else {
        return;
    };
    if instance_object_class_for_ir(ctx, array)
        .is_some_and(|class| class.eq_ignore_ascii_case("WeakMap"))
    {
        let call = Expr::new(ExprKind::MethodCall {
            object: array.clone(), method: "__elephc_reference".into(), args: vec![(**index).clone()],
        }, source.span);
        lower_ref_assign_call(ctx, target, &call, span);
        return;
    }
    let (prepared_array, parents) = match prepare_addressable_ref_array_receiver(ctx, array) {
        Some((receiver, parents)) => (Some(receiver), parents),
        None => (None, Vec::new()),
    };
    let array = prepared_array.as_ref().unwrap_or(array);
    crate::ir_lower::stmt::promote_by_ref_foreach_source(ctx, array, true);
    let array_value = lower_expr(ctx, array);
    let container_type = ctx.builder.value_php_type(array_value.value).codegen_repr();
    let mut index_value = lower_expr(ctx, index);
    let value_type = match container_type {
        PhpType::Array(elem_ty) => {
            if elem_ty.codegen_repr() == PhpType::Mixed {
                PhpType::Mixed
            } else {
                index_value = coerce_array_key_to_int_at_span(ctx, index_value, Some(index.span), false);
                normalize_value_php_type(*elem_ty)
            }
        }
        PhpType::AssocArray { .. } | PhpType::Mixed | PhpType::Union(_) => PhpType::Mixed,
        _ => array_access_result_type(ctx, array_value.value, Op::ArrayGet, source),
    };
    let cell_ptr = ctx.emit_value(
        Op::LoadArrayElemRefCell,
        vec![array_value.value, index_value.value],
        None,
        value_type.clone(),
        Op::LoadArrayElemRefCell.default_effects(),
        Some(span),
    );
    ctx.bind_owned_local_ref_cell_ptr(target, cell_ptr, value_type, Some(span));
    // A property read that is not addressable storage (a `mixed` property, so no synthetic
    // alias was reified above) arrives as an OWNING temporary -- `PropGet` acquires -- and
    // nothing else releases it: the binding above retains the entry's managed cell, not the
    // container, so the container's owner was simply leaked, one boxed array per
    // `$r = &$obj->m[k]`. Only the property reads are released here. A concrete container
    // loaded from a Mixed-widened local also counts as an owning temporary, but that detached
    // owner is what the backend's consuming store-back transfers, and releasing it too freed
    // the table under the local.
    if matches!(
        ctx.builder.value_defining_op(array_value.value),
        Some(Op::PropGet | Op::DynamicPropGet | Op::NullsafePropGet)
    ) && ctx.value_is_owning_temporary(array_value)
    {
        crate::ir_lower::ownership::release_if_owned(ctx, array_value, Some(span));
    }
    // The target holds its own lease on the final cell, so the parents' aliases end here. The
    // records stay published meanwhile: a release can run a destructor that throws.
    for parent in parents.iter().rev() {
        ctx.release_ref_cell_owner(parent, Some(span));
    }
    for parent in parents.iter().rev() {
        let owner = ctx.ref_cell_owner_slot(parent).expect("published alias owner");
        unregister_owned_call_operand(ctx, owner, span);
    }
}

/// Reifies a static property, stable declared property, or nested element as a local receiver.
///
/// Element reference lowering can only republish COW or growth through `ReceiverPlace` when its
/// receiver comes from a local or ref-cell slot. Each synthetic alias names the original storage,
/// and recursively normalizing element parents to hash storage gives every level a managed cell.
/// Also returns the aliases that own a cell, published for unwinding; the caller retires them.
fn prepare_addressable_ref_array_receiver(
    ctx: &mut LoweringContext<'_, '_>,
    source: &Expr,
) -> Option<(Expr, Vec<String>)> {
    let mut aliases = Vec::new();
    let receiver = prepare_addressable_ref_array_receiver_impl(ctx, source, false, &mut aliases)?;
    Some((receiver, aliases))
}

/// Prepares a nested ref-argument receiver and records its managed expression aliases.
pub(crate) fn prepare_scoped_addressable_ref_array_receiver(
    ctx: &mut LoweringContext<'_, '_>,
    source: &Expr,
) -> Option<(Expr, Vec<String>)> {
    let mut aliases = Vec::new();
    let receiver = prepare_addressable_ref_array_receiver_impl(ctx, source, true, &mut aliases)?;
    Some((receiver, aliases))
}

/// Publishes a receiver alias that owns its cell, in the call's ledger or as a bare unwind record.
fn publish_ref_receiver_alias(
    ctx: &mut LoweringContext<'_, '_>,
    alias: &str,
    call_scoped: bool,
    aliases: &mut Vec<String>,
    span: Span,
) {
    let published = if call_scoped {
        publish_scoped_ref_receiver_alias(ctx, alias, span)
    } else {
        ctx.ref_cell_owner_slot(alias).map(|owner| register_owned_call_operand(ctx, owner, span)).is_some()
    };
    if published {
        aliases.push(alias.to_string());
    }
}

/// Creates reference-bound aliases for nested array receivers, preserving COW and optional call-scoped leases.
fn prepare_addressable_ref_array_receiver_impl(
    ctx: &mut LoweringContext<'_, '_>,
    source: &Expr,
    call_scoped: bool,
    aliases: &mut Vec<String>,
) -> Option<Expr> {
    match &source.kind {
        ExprKind::Variable(_) => Some(source.clone()),
        ExprKind::PropertyAccess { object, property }
            if by_ref_foreach_property_source_is_addressable(ctx, object, property) =>
        {
            let alias = ctx.declare_synthetic_php_local(PhpType::Mixed);
            lower_ref_assign_property(ctx, &alias, source, source.span);
            // This alias exists only to make the property's storage addressable for a nested
            // reference. Detach an exact PHP array zval before the child promotion can update it
            // in place, while stores through the ref-bound local still publish into the property.
            crate::ir_lower::stmt::load_array_local_for_write(ctx, &alias, source.span);
            publish_ref_receiver_alias(ctx, &alias, call_scoped, aliases, source.span);
            Some(Expr::new(ExprKind::Variable(alias), source.span))
        }
        ExprKind::StaticPropertyAccess { .. } => {
            let alias = ctx.declare_synthetic_php_local(PhpType::Mixed);
            lower_ref_assign_static_property(ctx, &alias, source, source.span);
            // Static array values are boxed. Clone the zval through the synthetic ref-bound
            // alias so an earlier by-value copy keeps its own cell while nested writes publish
            // the detached cell back into the process-lifetime static slot.
            crate::ir_lower::stmt::load_array_local_for_write(ctx, &alias, source.span);
            publish_ref_receiver_alias(ctx, &alias, call_scoped, aliases, source.span);
            Some(Expr::new(ExprKind::Variable(alias), source.span))
        }
        ExprKind::ArrayAccess { array, index } => {
            let parent = prepare_addressable_ref_array_receiver_impl(
                ctx,
                array,
                call_scoped,
                aliases,
            )?;
            let element = Expr::new(
                ExprKind::ArrayAccess {
                    array: Box::new(parent),
                    index: index.clone(),
                },
                source.span,
            );
            let alias = ctx.declare_synthetic_php_local(PhpType::Mixed);
            lower_ref_assign_array_elem(ctx, &alias, &element, source.span);
            // A persistent `=&` alias must detach a child still shared with a by-value snapshot
            // before a deeper reference binds one of its slots. A call-scoped argument does not:
            // the callee's mutating ref-cell path separates and republishes the payload, while a
            // second argument naming the same element must retain that exact cell. Cloning here
            // would replace the child between the two leases and split one PHP reference set.
            if !call_scoped {
                crate::ir_lower::stmt::load_array_local_for_write(ctx, &alias, source.span);
            }
            publish_ref_receiver_alias(ctx, &alias, call_scoped, aliases, source.span);
            Some(Expr::new(ExprKind::Variable(alias), source.span))
        }
        _ => None,
    }
}

/// Binds a synthetic foreach source alias to an element after its receiver was promoted to hash.
///
/// Unlike an ordinary indexed `=&` binding, a promoted hash entry owns a managed reference cell.
/// Retaining that cell gives the synthetic origin a stable writeback address across table growth,
/// source replacement, and destruction of the enclosing container.
pub(crate) fn lower_owned_ref_assign_array_elem(
    ctx: &mut LoweringContext<'_, '_>,
    target: &str,
    source: &Expr,
    span: Span,
) {
    let ExprKind::ArrayAccess { array, index } = &source.kind else {
        return;
    };
    let array_value = lower_expr(ctx, array);
    let index_value = lower_expr(ctx, index);
    let value_type = match ctx.builder.value_php_type(array_value.value).codegen_repr() {
        PhpType::Array(elem_ty) => normalize_value_php_type(*elem_ty),
        PhpType::AssocArray { value, .. } => normalize_value_php_type(*value),
        _ => PhpType::Mixed,
    };
    let cell_ptr = ctx.emit_value(
        Op::LoadArrayElemRefCellExisting,
        vec![array_value.value, index_value.value],
        None,
        value_type.clone(),
        Op::LoadArrayElemRefCellExisting.default_effects(),
        Some(span),
    );
    ctx.bind_owned_local_ref_cell_ptr(target, cell_ptr, value_type, Some(span));
}


/// Materializes a missing XML property for an indirect write while preserving existing selections.
pub(crate) fn lower_native_xml_property_write_fetch(
    ctx: &mut LoweringContext<'_, '_>, object: LoweredValue, property: &str, expr: &Expr,
) -> LoweredValue {
    let name = Expr::new(ExprKind::StringLiteral(property.into()), expr.span);
    // Both callers already selected the native XML protocol by type or runtime guard.
    // Preserve its boxed receiver ABI without planning unrelated ordinary magic calls.
    lower_method_call_with_receiver_direct(ctx, object, "__elephc_property_write_fetch", &[name], Op::MethodCall, expr)
}

/// Lowers a named property read once the receiver is already evaluated.
pub(crate) fn lower_property_get_from_value(
    ctx: &mut LoweringContext<'_, '_>,
    object: LoweredValue,
    property: &str,
    op: Op,
    expr: &Expr,
) -> LoweredValue {
    if let Some(value) = super::reflection_current_statics::lower(ctx, object, property, op, expr) {
        return value;
    }
    let object = refine_member_receiver(ctx, object, expr);
    let object = box_opaque_property_receiver(ctx, object, expr.span);
    let ty = ctx.builder.value_php_type(object.value);
    if matches!(op, Op::PropGet | Op::NullsafePropGet)
        && !property.starts_with("__elephc_")
        && matches!(ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_))
        && ctx.classes.contains_key("SimpleXMLElement")
    {
        return native_xml_reads::lower(ctx, object, property, op, expr);
    }
    lower_property_get_without_native_dispatch(ctx, object, property, op, expr)
}

/// Lowers one property read after optional native-object dispatch has been selected.
fn lower_property_get_without_native_dispatch(
    ctx: &mut LoweringContext<'_, '_>, object: LoweredValue, property: &str, op: Op, expr: &Expr,
) -> LoweredValue {
    if let Some(value) = runtime_hooks::lower(ctx, object, property, op, expr) { return value; }
    lower_property_get_without_runtime_hooks(ctx, object, property, op, expr)
}

/// Reads a concrete getter or physical property after boxed getter candidates are exhausted.
fn lower_property_get_without_runtime_hooks(
    ctx: &mut LoweringContext<'_, '_>, object: LoweredValue, property: &str, op: Op, expr: &Expr,
) -> LoweredValue {
    if op == Op::NullsafePropGet && value_is_definitely_null(ctx, object.value) {
        return lower_boxed_null(ctx, expr);
    }
    let object_type = ctx.builder.value_php_type(object.value);
    let native_getter = singular_object_class(&object_type).and_then(|(class, _)| {
        crate::types::builtin_classes::native_property_method(class, property,
            elephc_builtin_contract::ObjectProperty::Get, ctx.classes)
    });
    if let Some(method) = native_getter.filter(|_| matches!(op, Op::PropGet | Op::NullsafePropGet)) {
        // XML child selection creates a fresh wrapper. Keep that ownership visible as a call.
        let name = Expr::new(ExprKind::StringLiteral(property.into()), expr.span);
        let call = if op == Op::NullsafePropGet { Op::NullsafeMethodCall } else { Op::MethodCall };
        return lower_method_call_with_receiver(ctx, object, method, &[name], call, expr);
    }
    // Route a read of a get-hooked property to its synthetic accessor, except inside that property's
    // own accessor, where `$this->prop` must read the raw backing slot to avoid infinite recursion.
    // A nullsafe read (`$obj?->prop`) routes to a nullsafe call so the null short-circuit is kept.
    if matches!(op, Op::PropGet | Op::NullsafePropGet)
        && class_declares_hook_accessor(ctx, object.value, &property_hook_get_method(property))
        && !ctx.in_own_property_accessor(property)
    {
        let accessor = property_hook_get_method(property);
        let call_op = if op == Op::NullsafePropGet {
            Op::NullsafeMethodCall
        } else {
            Op::MethodCall
        };
        return lower_method_call_with_receiver(ctx, object, &accessor, &[], call_op, expr);
    }
    // A nullable base-class result already uses boxed storage. Preserve that storage while
    // selecting properties from the runtime subclass, including fields absent on the base.
    if object_type.codegen_repr() == PhpType::Mixed
        && singular_object_class(&object_type).is_some_and(|(class, _)| {
        ctx.classes.get(class).is_some_and(|info| {
            !info.properties.iter().any(|(name, _)| name == property)
                && !info.methods.contains_key("__get")
        })
    }) {
        let receiver = ctx.emit_value(Op::Borrow, vec![object.value], None, PhpType::Mixed,
            Op::Borrow.default_effects(), Some(expr.span));
        ctx.builder.set_value_ownership(receiver.value, Ownership::Borrowed);
        let result = lower_property_get_without_native_dispatch(ctx, receiver, property, op, expr);
        return stabilize_borrowed_result_and_release_receiver(ctx, object, result, expr.span);
    }
    let data = ctx.intern_string(property);
    let result_type = property_get_result_type(ctx, object.value, property, op, expr);
    let reads_extern_cstr = op == Op::PropGet
        && result_type == PhpType::Str
        && extern_receiver_class(ctx, &ctx.builder.value_php_type(object.value)).is_some();
    // `__get()` hands its result over, where a slot read only lends the stored value.
    let emit = if Ownership::php_type_needs_lifetime_tracking(&result_type)
        && answered_by_magic_get(ctx, object.value, property)
    {
        LoweringContext::emit_owned_value
    } else {
        LoweringContext::emit_value
    };
    let result = emit(
        ctx,
        op,
        vec![object.value],
        Some(Immediate::Data(data)),
        result_type,
        op.default_effects(),
        Some(expr.span),
    );
    if reads_extern_cstr {
        // A C `char*` field reads as a borrowed view of C memory the program may free or
        // rewrite at any time, so the value PHP keeps is an owned copy taken right here.
        return ctx.emit_owned_value(
            Op::StrPersist,
            vec![result.value],
            None,
            PhpType::Str,
            Op::StrPersist.default_effects(),
            Some(expr.span),
        );
    }
    stabilize_borrowed_result_and_release_receiver(ctx, object, result, expr.span)
}

/// Returns true when value metadata proves the runtime value is PHP null.
pub(super) fn value_is_definitely_null(ctx: &LoweringContext<'_, '_>, value: crate::ir::ValueId) -> bool {
    matches!(ctx.builder.value_php_type(value), PhpType::Void | PhpType::Never)
}

/// Returns true when value metadata permits PHP null at runtime.
pub(super) fn value_is_nullable(ctx: &LoweringContext<'_, '_>, value: crate::ir::ValueId) -> bool {
    match ctx.builder.value_php_type(value) {
        PhpType::Void | PhpType::Never => true,
        PhpType::Union(members) => members.iter().any(|member| matches!(member, PhpType::Void)),
        _ => false,
    }
}

/// Returns precise PHP metadata for a named property read when class metadata is available.
pub(super) fn property_get_result_type(
    ctx: &LoweringContext<'_, '_>,
    object: crate::ir::ValueId,
    property: &str,
    op: Op,
    expr: &Expr,
) -> PhpType {
    property_result_type(ctx, object, property, op, expr, true)
}

/// Returns the property's slot type, IGNORING the null a receiver that may be a container miss
/// would otherwise add.
///
/// The by-reference `foreach` fetch-for-write read uses this because it never produces that
/// null: PHP evaluates such a source in a WRITE context, where a null receiver is a fatal
/// `Error`, and `PropGetForWrite` raises exactly that instead of answering (issue #690).
pub(super) fn property_slot_result_type(
    ctx: &LoweringContext<'_, '_>,
    object: crate::ir::ValueId,
    property: &str,
    op: Op,
    expr: &Expr,
) -> PhpType {
    property_result_type(ctx, object, property, op, expr, false)
}

/// Shared body of the two property result-type queries.
///
/// `receiver_miss_is_null` says whether a receiver read that can MISS its container -- an array
/// or hash element -- makes the answer nullable. A read does produce null there; a
/// fetch-for-write does not.
fn property_result_type(
    ctx: &LoweringContext<'_, '_>,
    object: crate::ir::ValueId,
    property: &str,
    op: Op,
    expr: &Expr,
    receiver_miss_is_null: bool,
) -> PhpType {
    if op == Op::NullsafePropGet {
        return PhpType::Mixed;
    }
    let object_ty = ctx.builder.value_php_type(object);
    let Some((class_name, nullable)) = singular_object_class(&object_ty) else {
        if matches!(object_ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_)) {
            return PhpType::Mixed;
        }
        if let Some(class_name) = extern_receiver_class(ctx, &object_ty) {
            // A C struct field reads as whatever its declared C type widens to: `int` for every
            // integer width, `float` for both float widths.
            let Some(field) = ctx
                .extern_classes
                .get(&class_name)
                .and_then(|info| info.fields.iter().find(|field| field.name == property))
            else {
                return fallback_expr_type(expr);
            };
            return normalize_value_php_type(field.php_type.clone());
        }
        if let Some(class_name) = packed_receiver_class(ctx, &object_ty) {
            let normalized = class_name.trim_start_matches('\\');
            let Some(class_info) = ctx.packed_classes.get(normalized) else {
                return fallback_expr_type(expr);
            };
            let Some(field) = class_info.fields.iter().find(|field| field.name == property) else {
                return fallback_expr_type(expr);
            };
            return normalize_value_php_type(field.php_type.codegen_repr());
        }
        return fallback_expr_type(expr);
    };
    let nullable =
        nullable || (receiver_miss_is_null && value_may_carry_container_miss(ctx, object));
    let normalized = class_name.trim_start_matches('\\');
    if is_builtin_stdclass_name(normalized) {
        return if nullable {
            nullable_result_type(PhpType::Mixed)
        } else {
            PhpType::Mixed
        };
    }
    let Some(class_info) = ctx.classes.get(normalized) else {
        // An interface has no properties, so a read the checker accepted on one went through a
        // narrowing (`if ($answer instanceof Shape)`). Codegen dispatches it on the runtime
        // class, which hands back a boxed result, as for an untyped receiver.
        // A bare `object` names no class at all.
        if normalized.is_empty() || ctx.interfaces.contains_key(normalized) {
            return PhpType::Mixed;
        }
        return fallback_expr_type(expr);
    };
    if let Some(property_ty) = runtime_property_type_override(ctx, normalized, property) {
        let property_ty = normalize_value_php_type(property_ty);
        return if nullable {
            nullable_result_type(property_ty)
        } else {
            property_ty
        };
    }
    // `visible_property` still answers for a strict ancestor's PRIVATE slot, which php resolves
    // to a dynamic property everywhere but the class that declared it. Typing the read from that
    // slot handed the backend a non-null-capable result for a name whose answer is the dynamic
    // hash, or php `null`.
    if class_info.visible_property(property).is_some()
        && property_name_is_dynamic_in_scope(ctx, normalized, property)
    {
        return if nullable {
            nullable_result_type(PhpType::Mixed)
        } else {
            PhpType::Mixed
        };
    }
    // A declared property the scope cannot reach is answered by `__get()`, not by its slot.
    if class_info.visible_property(property).is_some()
        && !property_is_accessible_for_ir(ctx, normalized, class_info, property)
    {
        if let Some(answer) = magic_get_result_type(ctx, normalized) {
            return if nullable { nullable_result_type(answer) } else { answer };
        }
    }
    let Some((_, (_, property_ty))) = class_info.visible_property(property) else {
        if normalized.eq_ignore_ascii_case("FFI\\CData") && property == "cdata" {
            // php-src returns the scalar payload for a scalar CData and a CData view for
            // aggregate/pointer storage; the prelude's `__get` selects between them.
            return PhpType::Mixed;
        }
        // A stored dynamic entry wins over `__get()` and keeps the type it was assigned. The
        // hash answers an undeclared name exactly like the attribute's or clone override's does,
        // so all of them reserve the same boxed `mixed` result rather than the accessor's type.
        if class_info.dynamic_property_hash_is_name_addressable() {
            return if nullable {
                nullable_result_type(PhpType::Mixed)
            } else {
                PhpType::Mixed
            };
        }
        if let Some(magic_ty) = magic_get_result_type(ctx, normalized) {
            return if nullable {
                nullable_result_type(magic_ty)
            } else {
                magic_ty
            };
        }
        // No slot, accessor or hash answers the name on the static class, so the checker
        // narrowed the receiver to a subclass that declares it, and codegen reads it from the
        // runtime class into a boxed result.
        if class_info.properties.iter().all(|(name, _)| name != property) {
            return if nullable {
                nullable_result_type(PhpType::Mixed)
            } else {
                PhpType::Mixed
            };
        }
        return fallback_expr_type(expr);
    };
    let property_ty = normalize_value_php_type(property_ty.clone());
    if nullable {
        nullable_result_type(property_ty)
    } else {
        property_ty
    }
}

/// Returns the packed class a property receiver addresses, or `None` for any other receiver.
///
/// A packed record is reached either as a `packed` value (a buffer element or a nested record
/// field, both of which are the record's address) or through a `ptr<T>` typed pointer whose
/// target is a packed class. Both carry the same raw address, so field reads and writes use the
/// packed layout for either.
pub(crate) fn packed_receiver_class(
    ctx: &LoweringContext<'_, '_>,
    object_ty: &PhpType,
) -> Option<String> {
    match object_ty.codegen_repr() {
        PhpType::Packed(class_name) => Some(class_name),
        PhpType::Pointer(Some(class_name))
            if ctx
                .packed_classes
                .contains_key(class_name.trim_start_matches('\\')) =>
        {
            Some(class_name)
        }
        _ => None,
    }
}

/// Returns the extern class a `ptr<T>` receiver addresses, or `None` for any other receiver.
///
/// The sibling of `packed_receiver_class` for C structs declared with `extern class`: the
/// receiver is the struct's raw address, and each field is read and written at its natural C
/// offset with its declared width.
pub(crate) fn extern_receiver_class(
    ctx: &LoweringContext<'_, '_>,
    object_ty: &PhpType,
) -> Option<String> {
    let PhpType::Pointer(Some(class_name)) = object_ty.codegen_repr() else {
        return None;
    };
    let normalized = class_name.trim_start_matches('\\');
    ctx.extern_classes
        .contains_key(normalized)
        .then(|| normalized.to_string())
}

/// Returns whether a container read can carry PHP null in a statically non-null pointer type.
pub(super) fn value_may_carry_container_miss(
    ctx: &LoweringContext<'_, '_>,
    value: crate::ir::ValueId,
) -> bool {
    let Some(inst) = ctx.builder.value_defining_instruction(value) else {
        return false;
    };
    match inst.op {
        Op::ArrayGet | Op::ArrayGetSilent | Op::HashGet | Op::HashGetSilent => true,
        Op::Acquire => inst
            .operands
            .first()
            .copied()
            .is_some_and(|source| value_may_carry_container_miss(ctx, source)),
        _ => false,
    }
}

/// Returns whether a read of `property` on the class known for `object` is answered by `__get()`:
/// no slot is visible under the name and no stored dynamic property can answer it first. A subclass
/// may still declare the property; the backend then retains what it reads from that slot.
fn answered_by_magic_get(
    ctx: &LoweringContext<'_, '_>,
    object: crate::ir::ValueId,
    property: &str,
) -> bool {
    let PhpType::Object(class) = ctx.builder.value_php_type(object).codegen_repr() else {
        return false;
    };
    let class = class.trim_start_matches('\\');
    let Some(info) = ctx.classes.get(class) else { return false };
    !is_builtin_stdclass_name(class)
        && !info.dynamic_property_hash_is_name_addressable()
        && info.methods.contains_key(&php_symbol_key("__get"))
        && (info.properties.iter().all(|(name, _)| name != property)
            || info.visible_property(property).is_some()
                && !property_is_accessible_for_ir(ctx, class, info, property))
}

/// Returns the normalized return type for a class `__get` magic property hook.
pub(super) fn magic_get_result_type(ctx: &LoweringContext<'_, '_>, class_name: &str) -> Option<PhpType> {
    class_method_signature(ctx, class_name, &php_symbol_key("__get"))
        .map(|signature| crate::types::magic_read_type(
            ctx.classes, class_name, ctx.current_class.as_deref(), signature.return_type.clone(),
        ))
        .map(normalize_value_php_type)
}

/// Adds nullability to a result type without nesting existing union metadata.
pub(super) fn nullable_result_type(php_type: PhpType) -> PhpType {
    match php_type {
        PhpType::Union(mut members) => {
            if !members.iter().any(|member| matches!(member, PhpType::Void)) {
                members.push(PhpType::Void);
            }
            PhpType::Union(members)
        }
        other => PhpType::Union(vec![other, PhpType::Void]),
    }
}

/// Returns true when the runtime class of `object` declares the synthetic property-hook accessor
/// `accessor_method` (`__propget_<p>` / `__propset_<p>`). Drives the decision to route a property
/// read/write to a hook; inherited (flattened) methods count, so subclasses inherit hooks.
pub(super) fn class_declares_hook_accessor(
    ctx: &LoweringContext<'_, '_>,
    object: crate::ir::ValueId,
    accessor_method: &str,
) -> bool {
    let object_ty = ctx.builder.value_php_type(object);
    let Some((class_name, _nullable)) = singular_object_class(&object_ty) else {
        return false;
    };
    let key = php_symbol_key(accessor_method);
    ctx.classes
        .get(class_name)
        .is_some_and(|info| info.methods.contains_key(&key))
}


/// Returns true when reading `property` on `receiver` can hit PHP's "must not be accessed
/// before initialization" fatal for a STATIC slot.
///
/// The rule is the instance one: a static property is uninitialized only while it is DECLARED
/// WITH A TYPE. `public static $u;` is plain null from the start, and a receiver whose class
/// is not known statically cannot be probed at all.
///
/// Unlike the instance gate there is no defaulted-slot question to settle here: `unset()` does
/// not apply to a static property, so a default really does make the slot live for good — but
/// asking only "is it typed" costs one sentinel compare on a slot that can never carry the
/// sentinel, and keeps the two gates reading the same way.
pub(super) fn static_property_can_be_uninitialized(
    ctx: &LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
    property: &str,
) -> bool {
    let Some(class_name) = static_receiver_class_name(ctx, receiver) else {
        return false;
    };
    let Some(class_info) = ctx.classes.get(class_name.as_str()) else {
        return false;
    };
    if !class_info
        .static_properties
        .iter()
        .any(|(name, _)| name == property)
    {
        return false;
    }
    // Whether the slot was DECLARED with a type, asked of the schema rather than inferred from
    // the stored `PhpType`. `public static mixed $s;` is declared AND stores `Mixed`, so a test
    // on the representation read it as untyped and `S::$s ?? "d"` raised where PHP answers the
    // default — the same confusion the instance predicate above had.
    class_info.declared_static_properties.contains(property)
}

/// Reads a static `property` the way `isset()` does: yields null instead of raising when the
/// slot is still uninitialized.
///
/// The instance twin (`lower_initialized_property_value`) branches on `Op::PropInitialized`.
/// The static path had no such operation — its guard is emitted straight into the read — so
/// `S::$s ?? "d"` raised where PHP answers the default. `Op::StaticPropInitialized` is that
/// operation; the probe it lowers to already existed for Reflection and only needed a
/// visibility-enforcing entry point.
///
/// There is no receiver to own or release here, which is the whole difference from the
/// instance form.
pub(super) fn lower_initialized_static_property_value(
    ctx: &mut LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
    property: &str,
    expr: &Expr,
) -> LoweredValue {
    if let Some(error) = crate::ir_lower::property_default_errors::for_receiver(ctx, receiver, expr.span) {
        return error;
    }
    let temp_name = ctx.declare_owned_hidden_temp(PhpType::Mixed);
    let uninitialized_block = ctx
        .builder
        .create_named_block("coalesce.static_property.uninitialized", Vec::new());
    let read_block = ctx
        .builder
        .create_named_block("coalesce.static_property.read", Vec::new());
    let merge = ctx
        .builder
        .create_named_block("coalesce.static_property.merge", Vec::new());
    let name = format!("{}::{}", receiver_name(receiver), property);
    let data = ctx.intern_string(&name);
    let initialized = ctx.emit_value(
        Op::StaticPropInitialized,
        Vec::new(),
        Some(Immediate::Data(data)),
        PhpType::Bool,
        Op::StaticPropInitialized.default_effects(),
        Some(expr.span),
    );
    ctx.builder.terminate(Terminator::CondBr {
        cond: initialized.value,
        then_target: read_block,
        then_args: Vec::new(),
        else_target: uninitialized_block,
        else_args: Vec::new(),
    });

    ctx.builder.position_at_end(uninitialized_block);
    let null_value = lower_boxed_null(ctx, expr);
    store_value_into_temp(ctx, &temp_name, PhpType::Mixed, null_value, expr.span);
    branch_to(ctx, merge);

    ctx.builder.position_at_end(read_block);
    let read_value = lower_static_property_get(ctx, receiver, property, expr);
    // Both arms store into one Mixed temporary, so a slot that is not already boxed has to be.
    let read_value = if matches!(
        ctx.builder.value_php_type(read_value.value).codegen_repr(),
        PhpType::Mixed | PhpType::Union(_)
    ) {
        read_value
    } else {
        ctx.emit_value(
            Op::MixedBox,
            vec![read_value.value],
            None,
            PhpType::Mixed,
            Op::MixedBox.default_effects(),
            Some(expr.span),
        )
    };
    store_value_into_temp(ctx, &temp_name, PhpType::Mixed, read_value, expr.span);
    branch_to(ctx, merge);

    ctx.builder.position_at_end(merge);
    take_owned_temp(ctx, &temp_name, expr.span)
}

/// Returns the class name and nullability if `php_type` is a single object type (optionally
/// nullable). Heterogeneous unions and non-object types return `None`.
pub(crate) fn singular_object_class(php_type: &PhpType) -> Option<(&str, bool)> {
    match php_type {
        PhpType::Object(name) => Some((name.as_str(), false)),
        PhpType::Union(members) => {
            let mut found = None;
            let mut nullable = false;
            for member in members {
                match member {
                    PhpType::Void => nullable = true,
                    PhpType::Object(name) => {
                        if found.is_some_and(|existing| existing != name.as_str()) {
                            return None;
                        }
                        found = Some(name.as_str());
                    }
                    _ => return None,
                }
            }
            found.map(|class_name| (class_name, nullable))
        }
        _ => None,
    }
}

/// Returns precise runtime storage types for inherited SPL callback-filter internals.
pub(super) fn runtime_property_type_override(
    ctx: &LoweringContext<'_, '_>,
    class_name: &str,
    property: &str,
) -> Option<PhpType> {
    if !class_extends_class(ctx, class_name, "CallbackFilterIterator") {
        return None;
    }
    match property {
        "callback" => Some(PhpType::Callable),
        "callbackEnv" => Some(PhpType::Pointer(None)),
        _ => None,
    }
}

/// Returns true when a class is or extends the target class.
pub(crate) fn class_extends_class(
    ctx: &LoweringContext<'_, '_>,
    class_name: &str,
    target_class: &str,
) -> bool {
    let target_key = php_symbol_key(target_class);
    let mut current = Some(class_name.trim_start_matches('\\').to_string());
    while let Some(name) = current {
        if php_symbol_key(&name) == target_key {
            return true;
        }
        current = ctx
            .classes
            .get(name.as_str())
            .and_then(|class_info| class_info.parent.clone());
    }
    false
}

/// Casts a runtime property name to the `Str` pair the backend property ladders index by.
///
/// PHP resolves `$o->{$e}` through a string cast of `$e`, so any scalar name is legal source.
/// The checker cannot always hand the backend a narrowed one: an `eval()` anywhere in a scope
/// widens every local there to `Mixed`, which is how `$o->{$name}` after `eval('...')` reached
/// codegen boxed and was refused outright. Casting here keeps one string-name contract for the
/// get, set and unset ladders, and leaves an already-`Str` name untouched so its producer stays
/// visible to the owned-temporary cleanup.
pub(crate) fn coerce_runtime_property_name(
    ctx: &mut LoweringContext<'_, '_>,
    property: LoweredValue,
    span: Span,
) -> LoweredValue {
    if ctx.builder.value_php_type(property.value).codegen_repr() == PhpType::Str {
        return property;
    }
    let name = ctx.emit_value(
        Op::Cast,
        vec![property.value],
        Some(Immediate::CastTarget(IrType::Str)),
        PhpType::Str,
        Op::Cast.default_effects(),
        Some(span),
    );
    release_coerced_source_if_owned(ctx, property, Some(span));
    name
}

/// Lowers a dynamic property read.
pub(super) fn lower_dynamic_property_get(ctx: &mut LoweringContext<'_, '_>, object: &Expr, property: &Expr, expr: &Expr) -> LoweredValue {
    lower_dynamic_property_fetch(ctx, object, property, PropertyFetchMode::Read, expr)
}

/// Lowers a dynamic property fetch in php's read or silent-probe mode.
pub(super) fn lower_dynamic_property_fetch(
    ctx: &mut LoweringContext<'_, '_>,
    object: &Expr,
    property: &Expr,
    mode: PropertyFetchMode,
    expr: &Expr,
) -> LoweredValue {
    // A runtime name on CData reads a C field through the prelude's place view; the generic
    // dynamic ladder treats CData as an object with no declared slot and answers null.
    if mode == PropertyFetchMode::Read
        && !matches!(property.kind, ExprKind::StringLiteral(_))
        && matches!(
            super::array_cast_source::array_cast_source_type_for_ir(ctx, object).codegen_repr(),
            PhpType::Object(name) if name.trim_start_matches('\\').eq_ignore_ascii_case("FFI\\CData")
        )
    {
        let rewrite = Expr::new(
            ExprKind::StaticMethodCall {
                receiver: crate::parser::ast::StaticReceiver::Named(crate::names::Name::unqualified("FFI")),
                method: "__elephc_read_field".to_string(),
                args: vec![object.clone(), property.clone()],
            },
            expr.span,
        );
        return lower_expr(ctx, &rewrite);
    }
    if matches!(object.kind, ExprKind::Variable(_))
        && !matches!(property.kind, ExprKind::StringLiteral(_))
    {
        let mut known_native = match &object.kind {
            ExprKind::Variable(name) => {
                let ty = ctx.local_type(name);
                singular_object_class(&ty).is_some_and(|(class, nullable)| !nullable
                    && crate::types::builtin_classes::has_native_dimensions(class, ctx.classes))
            }
            _ => false,
        };
        // PHP fetches a variable receiver after the property expression has evaluated.
        let name = super::super::scoped_writes::property_name(ctx, property, expr.span)
            .unwrap_or_else(|| { let name = lower_expr(ctx, property); coerce_runtime_property_name(ctx, name, expr.span) });
        let object = lower_member_receiver(ctx, object, expr);
        let ty = ctx.builder.value_php_type(object.value);
        // A runtime name on an FFI context still reads a C global through the bridge.
        if matches!(
            ctx.builder.value_php_type(object.value).codegen_repr(),
            PhpType::Object(class) if class.trim_start_matches('\\').eq_ignore_ascii_case("FFI")
        ) {
            let method = ctx.intern_string("__elephc_global_cdata");
            return ctx.emit_value(
                Op::MethodCall,
                vec![object.value, name.value],
                Some(Immediate::Data(method)),
                PhpType::Mixed,
                Op::MethodCall.default_effects(),
                Some(expr.span),
            );
        }
        known_native |= singular_object_class(&ty).is_some_and(|(class, nullable)| !nullable
            && crate::types::builtin_classes::has_native_dimensions(class, ctx.classes));
        let result_type = dynamic_property_fetch_result_type(ctx, object.value, property, mode, expr);
        return lower_dynamic_property_fetch_from_operands(
            ctx, object, name, result_type, mode, known_native, expr,
        );
    }
    let object = if mode.is_read() {
        lower_expr(ctx, object)
    } else {
        lower_subscript_receiver_silently(ctx, object)
    };
    if matches!(
        ctx.builder.value_php_type(object.value).codegen_repr(),
        PhpType::Object(class) if class.trim_start_matches('\\').eq_ignore_ascii_case("FFI")
    ) {
        let property_value = lower_expr(ctx, property);
        let method = ctx.intern_string("__elephc_global_cdata");
        return ctx.emit_value(
            Op::MethodCall,
            vec![object.value, property_value.value],
            Some(Immediate::Data(method)),
            PhpType::Mixed,
            Op::MethodCall.default_effects(),
            Some(expr.span),
        );
    }
    lower_dynamic_property_fetch_from_value(ctx, object, property, mode, expr)
}

/// Lowers a dynamic property fetch, in either mode, once the receiver is already evaluated.
///
/// The mode travels on the instruction because php's answer for a name this scope may not reach,
/// or that has never been created, depends on it and on nothing the backend can recover later:
/// a value read raises `Cannot access private property D::$n` or warns `Undefined property`,
/// while `isset()`, `empty()` and `??` answer `null` in silence.
///
/// The mode is NOT an effect narrowing. It suppresses php's own access and miss diagnostics only;
/// a probe still reaches `__isset`, `__get` and property hooks, which are user code that can throw
/// or warn. php 8.5 propagates an exception thrown from `__isset` straight out of `isset()`, so
/// both modes keep the opcode's conservative contract.
pub(super) fn lower_dynamic_property_fetch_from_value(
    ctx: &mut LoweringContext<'_, '_>,
    object: LoweredValue,
    property: &Expr,
    mode: PropertyFetchMode,
    expr: &Expr,
) -> LoweredValue {
    let object = refine_member_receiver(ctx, object, expr);
    // A literal name on a C struct receiver is the named field read (`$r->{'y'}` is `$r->y`): it
    // keeps the width-aware load and the owned copy of a `char*` field the named read takes. That
    // holds in probe mode too: the checker only admits declared fields, which always exist, so
    // `isset($r->{'y'})`, `empty(...)` and `?? ...` read the field exactly like their named forms.
    if let ExprKind::StringLiteral(name) = &property.kind {
        if extern_receiver_class(ctx, &ctx.builder.value_php_type(object.value)).is_some() {
            return lower_property_get_from_value(ctx, object, name, Op::PropGet, expr);
        }
    }
    let result_type = dynamic_property_fetch_result_type(ctx, object.value, property, mode, expr);
    let property = super::super::scoped_writes::property_name(ctx, property, expr.span)
        .unwrap_or_else(|| { let property = lower_expr(ctx, property); coerce_runtime_property_name(ctx, property, expr.span) });
    lower_dynamic_property_fetch_from_operands(
        ctx, object, property, result_type, mode, false, expr,
    )
}

/// Preserves typed buffer handles while allowing silent property probes to return null.
pub(super) fn dynamic_property_fetch_result_type(
    ctx: &LoweringContext<'_, '_>, object: ValueId, property: &Expr,
    mode: PropertyFetchMode, expr: &Expr,
) -> PhpType {
    let result_type = dynamic_property_get_result_type(ctx, object, property, expr);
    // A silent fetch can answer null for a typed slot that has not been initialized. Buffer
    // handles keep their element type and use the raw missing-value sentinel, like buffer
    // element probes: boxing a buffer loses the descriptor's element layout at a later merge.
    if mode.is_read() || matches!(result_type, PhpType::Buffer(_)) {
        result_type
    } else {
        nullable_result_type(result_type)
    }
}

/// Fetches a property with an already evaluated name, sharing ordinary getter and ownership rules.
///
/// `known_native` records a non-null native class fact from the source variable when its global
/// storage is physically boxed and the lowered value can no longer carry that fact itself.
pub(crate) fn lower_dynamic_property_fetch_from_operands(
    ctx: &mut LoweringContext<'_, '_>,
    object: LoweredValue,
    property: LoweredValue,
    result_type: PhpType,
    mode: PropertyFetchMode,
    known_native: bool,
    expr: &Expr,
) -> LoweredValue {
    lower_dynamic_property_fetch_or_select(ctx, object, property, result_type, mode, known_native, false, expr)
}

/// Shares dynamic receiver dispatch while distinguishing non-materializing write selections.
pub(super) fn lower_dynamic_property_fetch_or_select(
    ctx: &mut LoweringContext<'_, '_>, object: LoweredValue, property: LoweredValue,
    result_type: PhpType, mode: PropertyFetchMode, known_native: bool, write_select: bool, expr: &Expr,
) -> LoweredValue {
    let object = box_opaque_property_receiver(ctx, object, expr.span);
    let ty = ctx.builder.value_php_type(object.value);
    let may_be_native = matches!(ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_))
        || singular_object_class(&ty).is_some_and(|(class, _)|
            crate::types::builtin_classes::has_native_dimensions(class, ctx.classes));
    if ctx.classes.contains_key("SimpleXMLElement") && may_be_native {
        return native_xml_reads::dynamic(ctx, object, property, mode, known_native,
            write_select.then_some(elephc_builtin_contract::ObjectProperty::WriteSelect), expr);
    }
    lower_dynamic_property_fetch_without_native(ctx, object, property, result_type, mode, expr)
}

/// Emits the existing runtime-name property operation after native XML dispatch is excluded.
fn lower_dynamic_property_fetch_without_native(
    ctx: &mut LoweringContext<'_, '_>, object: LoweredValue, property: LoweredValue,
    result_type: PhpType, mode: PropertyFetchMode, expr: &Expr,
) -> LoweredValue {
    if mode == PropertyFetchMode::Read {
        if let Some(value) = runtime_hooks::lower_dynamic(ctx, object, property, expr) { return value; }
    }
    lower_dynamic_property_fetch_without_runtime_hooks(ctx, object, property, result_type, mode, expr)
}

/// Returns whether an object of a known class, or of one of its subclasses, can answer a property
/// it does not have through `__get` or `__isset`.
fn receiver_may_answer_by_accessor(ctx: &LoweringContext<'_, '_>, object: ValueId) -> bool {
    let PhpType::Object(class) = ctx.builder.value_php_type(object).codegen_repr() else {
        return false;
    };
    let class = class.trim_start_matches('\\');
    let accessors = [php_symbol_key("__get"), php_symbol_key("__isset")];
    ctx.classes.iter().any(|(name, info)| {
        accessors.iter().any(|accessor| info.methods.contains_key(accessor))
            && (name == class || crate::types::class_inherits_from(ctx.classes, name, class))
    })
}

/// Emits the physical runtime-name read after ordinary getter dispatch has been exhausted.
fn lower_dynamic_property_fetch_without_runtime_hooks(
    ctx: &mut LoweringContext<'_, '_>, object: LoweredValue, property: LoweredValue,
    result_type: PhpType, mode: PropertyFetchMode, expr: &Expr,
) -> LoweredValue {
    if !mode.is_read() && scalar_property_probe_receiver(ctx, object.value) {
        crate::ir_lower::ownership::release_if_owned(ctx, property, Some(expr.span));
        release_owning_receiver_temporary(ctx, object, expr.span);
        return lower_null(ctx, expr);
    }
    // The boxed receiver's ladder is the one that calls accessors for a name known at run time.
    let runtime_name = ctx.builder.value_defining_op(property.value) != Some(Op::ConstStr);
    let (object, result_type) = if runtime_name && receiver_may_answer_by_accessor(ctx, object.value) {
        (ctx.box_value_as_mixed(object, PhpType::Mixed, Some(expr.span)), PhpType::Mixed)
    } else {
        (object, result_type)
    };
    let result = ctx.emit_value(
        Op::DynamicPropGet,
        vec![object.value, property.value],
        Some(Immediate::PropertyFetchMode(mode)),
        result_type,
        Op::DynamicPropGet.default_effects() | if mode == PropertyFetchMode::QuietRead {
            crate::ir::Effects::WRITES_HEAP | crate::ir::Effects::ALLOC_HEAP | crate::ir::Effects::REFCOUNT_OP
        } else { crate::ir::Effects::PURE },
        Some(expr.span),
    );
    // A name computed for this read (`$o->{(string) $mixed}`) is a temporary the
    // lookup only reads; the result borrows from the object, never from it.
    if ctx.value_is_owning_temporary(property) {
        crate::ir_lower::ownership::release_if_owned(ctx, property, Some(expr.span));
    }
    stabilize_borrowed_result_and_release_receiver(ctx, object, result, expr.span)
}

/// Lowers `$object->name` as a silent probe by reusing the runtime-name fetch with a literal name.
///
/// `Op::PropGet` already spends its immediate on the property name, so the probe distinction
/// cannot ride along with it. A literal-name `DynamicPropGet` reaches exactly the same backend
/// ladders (`lower_const_dynamic_prop_get` dispatches to the same stdClass, magic, hash and
/// declared-slot lowerings `lower_prop_get_nonnull` does) with the same result type, ownership
/// and effects, so routing the probe through it keeps one set of read semantics.
pub(super) fn lower_property_probe_from_value(
    ctx: &mut LoweringContext<'_, '_>,
    object: LoweredValue,
    property: &str,
    expr: &Expr,
) -> LoweredValue {
    let object = refine_member_receiver(ctx, object, expr);
    let object = box_opaque_property_receiver(ctx, object, expr.span);
    if let Some(method) = native_property_method_for_value(ctx, object.value, property,
        elephc_builtin_contract::ObjectProperty::Probe)
    {
        let name = Expr::new(ExprKind::StringLiteral(property.into()), expr.span);
        if value_is_nullable(ctx, object.value) || value_may_carry_container_miss(ctx, object.value) {
            return lower_nullsafe_method_call_from_receiver(ctx, object, method, &[name], expr);
        }
        return lower_method_call_with_receiver(ctx, object, method, &[name], Op::MethodCall, expr);
    }
    if !property.starts_with("__elephc_") && ctx.classes.contains_key("SimpleXMLElement")
        && matches!(ctx.builder.value_php_type(object.value).codegen_repr(), PhpType::Mixed | PhpType::Union(_))
    { return native_xml_reads::probe(ctx, object, property, expr); }
    lower_property_probe_without_native(ctx, object, property, PropertyFetchMode::Probe, expr)
}

/// Probes ordinary property storage without re-entering a native XML presence branch.
fn lower_property_probe_without_native(
    ctx: &mut LoweringContext<'_, '_>, object: LoweredValue, property: &str,
    mode: PropertyFetchMode, expr: &Expr,
) -> LoweredValue {
    // Runtime-name probes must suppress typed uninitialized reads just like coalesce.
    // In particular, isset() on the C|false receiver after a rejected readonly fallback
    // must answer false rather than take DynamicPropGet's ordinary typed-slot guard.
    if property_can_be_uninitialized(ctx, object.value, property)
        || union_hook_probe_class(ctx, object.value, property).is_some() {
        return lower_initialized_property_value(ctx, object, property, expr);
    }
    let name = Expr::new(ExprKind::StringLiteral(property.to_string()), expr.span);
    // `__isset` can answer no, and the probe is then null whatever `__get` is declared to return.
    let result_type = if receiver_may_answer_by_accessor(ctx, object.value) {
        dynamic_property_fetch_result_type(ctx, object.value, &name, mode, expr)
    } else {
        dynamic_property_get_result_type(ctx, object.value, &name, expr)
    };
    let name = lower_expr(ctx, &name);
    lower_dynamic_property_fetch_without_native(ctx, object, name, result_type, mode, expr)
}

/// Like `lower_property_probe_from_value`, for `empty()`: a receiver with `__get` but no
/// `__isset` reports the name absent without calling `__get` (`PropertyFetchMode::Empty`).
pub(super) fn lower_property_empty_probe_from_value(
    ctx: &mut LoweringContext<'_, '_>,
    object: LoweredValue,
    property: &str,
    expr: &Expr,
) -> LoweredValue {
    if property_can_be_uninitialized(ctx, object.value, property)
        || union_hook_probe_class(ctx, object.value, property).is_some() {
        return lower_initialized_property_value(ctx, object, property, expr);
    }
    let name = Expr::new(ExprKind::StringLiteral(property.to_string()), expr.span);
    lower_dynamic_property_fetch_from_value(ctx, object, &name, PropertyFetchMode::Empty, expr)
}

/// Like `lower_property_probe_from_value`, for `isset()`: only the answer's nullness is used,
/// so a receiver answering through magic is asked `__isset` alone (`PropertyFetchMode::Isset`).
pub(super) fn lower_property_isset_probe_from_value(
    ctx: &mut LoweringContext<'_, '_>,
    object: LoweredValue,
    property: &str,
    expr: &Expr,
) -> LoweredValue {
    // As for `??`: a typed slot that may still be uninitialized is probed, never read.
    if property_can_be_uninitialized(ctx, object.value, property)
        || union_hook_probe_class(ctx, object.value, property).is_some() {
        return lower_initialized_property_value(ctx, object, property, expr);
    }
    let name = Expr::new(ExprKind::StringLiteral(property.to_string()), expr.span);
    lower_dynamic_property_fetch_from_value(ctx, object, &name, PropertyFetchMode::Isset, expr)
}

/// Returns whether `$object->name` must be probed through the runtime-name form.
///
/// Only a receiver whose class is unknown at compile time needs it: `property_isset_action`
/// answers for every singular object class, and a name the checker refused never reaches
/// lowering. A boxed `Mixed` receiver has neither, so its declared-slot ladder is the one place
/// where a probe would otherwise take the raising value-read arm.
pub(super) fn property_probe_needs_runtime_name_form(
    ctx: &LoweringContext<'_, '_>,
    object: &Expr,
) -> bool {
    if let Some((class_name, _)) = isset_object_expr_class(ctx, object) {
        // Interfaces and other non-concrete declarations do not identify the runtime class.
        // Their implementations can supply `__isset`, so probing through a statically named
        // slot would skip PHP's magic-property precedence and eagerly invoke `__get` instead.
        return !ctx.classes.contains_key(&class_name);
    }
    property_probe_needs_runtime_name_form_for_type(&expr_receiver_type_for_probe(ctx, object))
}

/// The receiver-TYPE half of the decision above, for a receiver already lowered to a value.
///
/// A nullable or union receiver that still resolves to one object class keeps the ordinary named
/// read: its declared slot is known and the checker has already ruled on the name.
pub(super) fn property_probe_needs_runtime_name_form_for_type(receiver_ty: &PhpType) -> bool {
    matches!(receiver_ty.codegen_repr(), PhpType::Object(ref name) if normalized_class_name(name).is_none())
        || (singular_object_class(receiver_ty).is_none()
            && matches!(
            receiver_ty.codegen_repr(),
            PhpType::Mixed | PhpType::Union(_) | PhpType::Int | PhpType::Float | PhpType::Bool
                | PhpType::Str | PhpType::Void | PhpType::Never | PhpType::TaggedScalar
        ))
}

/// Scalar quiet property probes miss without interpreting raw words as object pointers.
fn scalar_property_probe_receiver(ctx: &LoweringContext<'_, '_>, value: ValueId) -> bool {
    matches!(ctx.builder.value_php_type(value).codegen_repr(),
        PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::Str | PhpType::Void
            | PhpType::Never | PhpType::TaggedScalar)
}

/// Returns the lowering-visible PHP type of a probe receiver expression.
fn expr_receiver_type_for_probe(ctx: &LoweringContext<'_, '_>, object: &Expr) -> PhpType {
    match &object.kind {
        ExprKind::Variable(name) => ctx.local_type(name),
        _ => infer_expr_type_syntactic(object),
    }
}

/// Returns precise metadata for dynamic property reads when class slots are statically known.
pub(super) fn dynamic_property_get_result_type(
    ctx: &LoweringContext<'_, '_>,
    object: crate::ir::ValueId,
    property: &Expr,
    expr: &Expr,
) -> PhpType {
    if let ExprKind::StringLiteral(name) = &property.kind {
        return property_get_result_type(ctx, object, name, Op::DynamicPropGet, expr);
    }
    let object_ty = ctx.builder.value_php_type(object);
    if matches!(object_ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_))
        || is_opaque_property_object(ctx, &object_ty)
    {
        return PhpType::Mixed;
    }
    let Some((class_name, nullable)) = singular_object_class(&object_ty) else {
        return fallback_expr_type(expr);
    };
    let nullable = nullable || value_may_carry_container_miss(ctx, object);
    let normalized = class_name.trim_start_matches('\\');
    if is_builtin_stdclass_name(normalized) {
        return if nullable {
            nullable_result_type(PhpType::Mixed)
        } else {
            PhpType::Mixed
        };
    }
    let Some(class_info) = ctx.classes.get(normalized) else {
        return fallback_expr_type(expr);
    };
    // A name known only at run time can miss every slot, and the answer is then PHP null, a stored
    // dynamic entry or whatever `__get` returns. Only a buffer keeps its slot type: boxing would
    // lose its element layout, and it has a missing-value sentinel of its own.
    let buffers = class_info
        .properties
        .iter()
        .map(|(_, property_ty)| normalize_value_php_type(property_ty.clone()))
        .collect::<Vec<_>>();
    let result = match normalize_union_members(buffers) {
        Some(buffer @ PhpType::Buffer(_)) => buffer,
        _ => PhpType::Mixed,
    };
    if nullable { nullable_result_type(result) } else { result }
}

/// Returns whether php resolves `property` on `class_name` to a DYNAMIC property in this scope.
///
/// `crate::types::resolve_property_name` is the authority: `ClassInfo::properties` is the
/// PHYSICAL slot table, so it still carries a strict ancestor's private slot under its plain
/// name even though php 7.4 removed shadow properties and the child's by-name table no longer
/// contains it. The lowering scope is the same one `ir_can_access_member` uses.
pub(super) fn property_name_is_dynamic_in_scope(
    ctx: &LoweringContext<'_, '_>,
    class_name: &str,
    property: &str,
) -> bool {
    crate::types::resolve_property_name(
        ctx.classes,
        class_name.trim_start_matches('\\'),
        property,
        ctx.current_class.as_deref(),
    ) == crate::types::PropertyNameResolution::Dynamic
}

/// Returns true when the normalized class name refers to PHP's builtin stdClass.
pub(super) fn is_builtin_stdclass_name(class_name: &str) -> bool {
    crate::types::checker::builtin_stdclass::is_stdclass(class_name)
}

/// Flattens and deduplicates union candidates, with `Mixed` absorbing all members.
pub(super) fn normalize_union_members(members: Vec<PhpType>) -> Option<PhpType> {
    let mut deduped = Vec::new();
    for member in members {
        match member {
            PhpType::Union(inner) => {
                for inner_member in inner {
                    if inner_member == PhpType::Mixed {
                        return Some(PhpType::Mixed);
                    }
                    if !deduped.iter().any(|existing| existing == &inner_member) {
                        deduped.push(inner_member);
                    }
                }
            }
            PhpType::Mixed => return Some(PhpType::Mixed),
            other => {
                if !deduped.iter().any(|existing| existing == &other) {
                    deduped.push(other);
                }
            }
        }
    }
    match deduped.len() {
        0 => None,
        1 => deduped.pop(),
        _ => Some(PhpType::Union(deduped)),
    }
}

/// Lowers a static property read.
pub(super) fn lower_static_property_get(ctx: &mut LoweringContext<'_, '_>, receiver: &StaticReceiver, property: &str, expr: &Expr) -> LoweredValue {
    if let Some(error) = crate::ir_lower::property_default_errors::for_receiver(ctx, receiver, expr.span) {
        return error;
    }
    let name = format!("{}::{}", receiver_name(receiver), property);
    let data = ctx.intern_string(&name);
    let result_type = static_property_result_type(ctx, receiver, property, expr);
    // Unknown classes with an eval context take the retained eval getter ABI.
    // Ordinary native static slots lend their storage instead.
    let retained_eval_read = static_receiver_class_name(ctx, receiver)
        .is_some_and(|class| !ctx.classes.contains_key(class.as_str()))
        && ctx.builder.function().locals.iter().any(|local| local.kind == crate::ir::LocalKind::EvalContext);
    if retained_eval_read {
        return ctx.emit_owned_value(
            Op::LoadStaticProperty, Vec::new(), Some(Immediate::Data(data)), result_type,
            Op::LoadStaticProperty.default_effects(), Some(expr.span),
        );
    }
    ctx.emit_value(
        Op::LoadStaticProperty,
        Vec::new(),
        Some(Immediate::Data(data)),
        result_type,
        Op::LoadStaticProperty.default_effects(),
        Some(expr.span),
    )
}

/// Returns precise PHP metadata for a static property read when class metadata is available.
pub(crate) fn static_property_result_type(
    ctx: &LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
    property: &str,
    _expr: &Expr,
) -> PhpType {
    let Some(class_name) = static_receiver_class_name(ctx, receiver) else {
        return PhpType::Mixed;
    };
    let Some(class_info) = ctx.classes.get(class_name.as_str()) else {
        return PhpType::Mixed;
    };
    let Some((_, property_ty)) = class_info
        .static_properties
        .iter()
        .find(|(name, _)| name == property)
    else {
        return PhpType::Mixed;
    };
    // Preserve a nullable concrete class for fixed-slot property writes. Interface unions keep
    // their boxed runtime dispatch: an instanceof guard can expose another interface's method,
    // which the original declared interface does not own (Store::name, for example).
    let result_type = if singular_object_class(property_ty).is_some_and(|(name, nullable)| {
        nullable && ctx.classes.contains_key(name.trim_start_matches('\\'))
    }) {
        property_ty.clone()
    } else {
        crate::types::eir_value_php_type(property_ty)
    };
    normalize_value_php_type(result_type)
}

/// Returns the slot type of a static property that holds one raw word: a `buffer<T>` handle,
/// a `ptr` or `ptr<T>` address, or a `?ptr<T>` word where null is address 0.
///
/// Merge temps and literal element stamps are predicted before the read is lowered, and the
/// syntactic fallback types every static read `int`, which cast a buffer handle or pointer
/// into an integer slot (a ternary of two static buffers then indexed an `int`). Other static
/// reads answer `None` and keep the typing their callers already had.
pub(crate) fn static_property_word_type(
    ctx: &LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
    property: &str,
    expr: &Expr,
) -> Option<PhpType> {
    let loaded = static_property_result_type(ctx, receiver, property, expr);
    matches!(loaded.codegen_repr(), PhpType::Buffer(_) | PhpType::Pointer(_)).then_some(loaded)
}
