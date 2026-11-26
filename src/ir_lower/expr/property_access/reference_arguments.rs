//! Purpose:
//! Selects writable XML arguments without changing ordinary arguments behind erased receivers.
//!
//! Called from:
//! - Runtime-selected callable argument lowering after its passing-mode probe.
//!
//! Key details:
//! - Receiver and name effects run once at their PHP source position.
//! - Only the native receiver arm publishes an independent reference marker.
//! - Ordinary receiver arms retain the existing read and binder behavior.

use super::*;

/// Produces a native reference marker or an ordinary argument value after inspecting the receiver.
///
/// The passing-mode query already said "by reference", so every receiver kind binds a reference
/// to its place: a SimpleXML receiver selects (and creates) the node, any other receiver binds
/// the element or property exactly as `$alias = &<place>` does (element cells, vivification of a
/// missing key to null, copy-on-write separation, typed-property and readonly errors). A program
/// without SimpleXMLElement has no XML arm to dispatch to and binds directly.
pub(crate) fn lower_runtime_reference_argument(
    ctx: &mut LoweringContext<'_, '_>, arg: &Expr, alias: &str, flag: Option<&str>,
) -> LoweredValue {
    match &arg.kind {
        ExprKind::NamedArg { value, .. } => lower_runtime_reference_argument(ctx, value, alias, flag),
        ExprKind::StaticPropertyAccess { .. } if flag.is_some() => copy_in_place(ctx, arg, alias, flag),
        ExprKind::PropertyAccess { .. } | ExprKind::DynamicPropertyAccess { .. }
            if flag.is_some() && !ctx.classes.contains_key("SimpleXMLElement") => copy_in_place(ctx, arg, alias, flag),
        // An ArrayAccess object has no element to reference: php binds the parameter to the
        // `offsetGet` temporary, so the value is read.
        ExprKind::ArrayAccess { array, .. } if statically_array_access_object(ctx, array) => {
            // php's notice for a by-reference use of an `offsetGet` result.
            if let Some(class) = instance_object_class_for_ir(ctx, array) {
                let message = Expr::new(ExprKind::StringLiteral(
                    format!("Indirect modification of overloaded element of {class} has no effect")), arg.span);
                let level = Expr::new(ExprKind::IntLiteral(1024), arg.span);
                let notice = Expr::new(ExprKind::FunctionCall {
                    name: crate::names::Name::unqualified("trigger_error"), args: vec![message, level],
                }, arg.span);
                let done = lower_expr(ctx, &notice);
                if ctx.value_is_owning_temporary(done) {
                    crate::ir_lower::ownership::release_if_owned(ctx, done, Some(arg.span));
                }
            }
            lower_expr(ctx, arg)
        }
        // A typed array whose elements the checker did not widen to `mixed` (the callable has no
        // inferable signature) cannot hold the reference the callee may write: it keeps the
        // by-value read.
        // The element is then bound by copy-in/write-back (see `SelectionWriteBack`) when it can
        // be replayed, so a typed list static property or property still receives the write.
        ExprKind::ArrayAccess { array, .. } if !element_binding_is_safe(ctx, array) => match flag {
            Some(_) => copy_in_place(ctx, arg, alias, flag),
            None => lower_expr(ctx, arg),
        },
        ExprKind::ArrayAccess { .. } if !ctx.classes.contains_key("SimpleXMLElement") => bind_place_reference(ctx, arg, alias),
        ExprKind::PropertyAccess { object, property } => {
            let object = lower_property_write_receiver(ctx, object);
            native_xml_reads::dispatch(ctx, object, arg, PhpType::Mixed, false,
                |ctx, object| {
                    let name = Expr::new(ExprKind::StringLiteral(property.clone()), arg.span);
                    let method = elephc_builtin_contract::lookup_class("SimpleXMLElement")
                        .and_then(|class| class.operators)
                        .and_then(|operators| operators.property_method(elephc_builtin_contract::ObjectProperty::ReferenceSelect))
                        .expect("native XML reference adapter is catalogued");
                    let value = lower_method_call_with_receiver_direct(ctx, object, method, &[name], Op::MethodCall, arg);
                    marker(ctx, alias, value, arg.span)
                },
                |ctx, object| match flag {
                    Some(_) => copy_in_place(ctx, arg, alias, flag),
                    None => lower_property_get_without_native_dispatch(ctx, object, property, Op::PropGet, arg),
                })
        }
        ExprKind::DynamicPropertyAccess { object, property } => {
            let (object, name) = if matches!(object.kind, ExprKind::Variable(_)) {
                let name = lower_name(ctx, property);
                (lower_property_write_receiver(ctx, object), name)
            } else {
                let object = lower_property_write_receiver(ctx, object);
                let (object, owner) = root_method_receiver(ctx, object, arg.span);
                let name = lower_name(ctx, property);
                let object = if let Some(owner) = owner {
                    let ty = ctx.builder.value_php_type(object.value);
                    take_published_container(ctx, owner, ty, arg.span)
                } else { object };
                (object, name)
            };
            native_xml_reads::dynamic_reference_argument(ctx, object, name, alias, arg)
        }
        ExprKind::ArrayAccess { array, index } => {
            let object = lower_property_write_receiver(ctx, array);
            native_xml_reads::dispatch(ctx, object, arg, PhpType::Mixed, false,
                |ctx, object| {
                    let value = lower_native_dimension_write_select(ctx, object, index, arg);
                    marker(ctx, alias, value, arg.span)
                },
                |ctx, object| match replayable_place(array) && element_binding_is_safe(ctx, array) {
                    true => bind_place_reference(ctx, arg, alias),
                    false => array_access::lower_array_access_from_lowered_receiver(ctx, object, index, arg),
                })
        }
        _ => lower_expr(ctx, arg),
    }
}

/// Whether evaluating `place` a second time repeats no side effect: variables, `$this`, constants,
/// literals and property/dimension chains over them. The XML-or-ordinary dispatch has already
/// evaluated the receiver once, and binding the place re-evaluates it from the source.
pub(crate) fn replayable_place(place: &Expr) -> bool {
    match &place.kind {
        ExprKind::Variable(_) | ExprKind::This | ExprKind::IntLiteral(_) | ExprKind::StringLiteral(_)
        | ExprKind::BoolLiteral(_) | ExprKind::Null | ExprKind::ConstRef(_) => true,
        ExprKind::PropertyAccess { object, .. } => replayable_place(object),
        ExprKind::DynamicPropertyAccess { object, property } => replayable_place(object) && replayable_place(property),
        ExprKind::ArrayAccess { array, index } => replayable_place(array) && replayable_place(index),
        ExprKind::StaticPropertyAccess { .. } => true,
        _ => false,
    }
}

/// Copies the property `place` (null when it does not exist, without php's undefined-property
/// warning) into `alias`, returns the invoker marker over it and raises `flag`: the call site
/// assigns the cell back to the place afterwards, through the ordinary assignment.
fn copy_in_place(ctx: &mut LoweringContext<'_, '_>, place: &Expr, alias: &str, flag: Option<&str>) -> LoweredValue {
    // A readonly or hooked property cannot be bound by reference: php throws when the argument
    // is bound. Inside the property's own accessor the backing slot stays addressable.
    if let ExprKind::PropertyAccess { object, property } = &place.kind {
        let class = instance_object_class_for_ir(ctx, object);
        let rejection = class.as_ref().and_then(|class| ctx.classes.get(class)).and_then(|info| {
            let get = crate::names::php_symbol_key(&crate::names::property_hook_get_method(property));
            let set = crate::names::php_symbol_key(&crate::names::property_hook_set_method(property));
            let in_accessor = ctx.owner_name().ends_with(&get) || ctx.owner_name().ends_with(&set);
            let denied_hook = !in_accessor
                && (info.methods.contains_key(&set)
                    || info.methods.get(&get).is_some_and(|sig| !sig.by_ref_return));
            if denied_hook {
                Some(format!("Indirect modification of {}::${} is not allowed", class.clone().unwrap_or_default(), property))
            } else if info.readonly_properties.contains(property) {
                Some(format!("Cannot indirectly modify readonly property {}::${}", class.clone().unwrap_or_default(), property))
            } else {
                None
            }
        });
        if let Some(message) = rejection {
            let error = Expr::new(ExprKind::NewObject {
                class_name: crate::names::Name::unqualified("Error"),
                args: vec![Expr::new(ExprKind::StringLiteral(message), place.span)],
            }, place.span);
            lower_expr(ctx, &Expr::new(ExprKind::Throw(Box::new(error)), place.span));
        }
    }
    if let ExprKind::DynamicPropertyAccess { object, property } = &place.kind {
        reject_dynamic_rejected_property(ctx, object, property, place.span);
    }
    // `@` rather than `??`: the null-coalescing read answers the default for a dynamic property
    // of a statically known stdClass, and by-reference binding must not warn on a missing one.
    let read = Expr::new(ExprKind::ErrorSuppress(Box::new(place.clone())), place.span);
    let value = lower_expr(ctx, &read);
    let marker = marker(ctx, alias, value, place.span);
    if let Some(flag) = flag {
        let yes = ctx.builder.emit_const_bool(true);
        ctx.store_local(flag, LoweredValue { value: yes, ir_type: IrType::I64 }, PhpType::Bool, Some(place.span));
    }
    marker
}

/// Whether an element of `receiver` can be bound by reference without changing the receiver's
/// storage: a boxed (`mixed`-element) array, an erased value, or anything not a concrete array.
fn element_binding_is_safe(ctx: &LoweringContext<'_, '_>, receiver: &Expr) -> bool {
    match super::array_cast_source::array_cast_source_type_for_ir(ctx, receiver).codegen_repr() {
        PhpType::Array(element) => element.codegen_repr() == PhpType::Mixed,
        PhpType::AssocArray { value, .. } => value.codegen_repr() == PhpType::Mixed,
        _ => true,
    }
}

/// Whether the element `place` of a typed array (one the checker did not widen to `mixed`
/// elements, so it cannot hold a reference) is bound by copy-in/write-back instead.
pub(crate) fn element_needs_copy_in(ctx: &LoweringContext<'_, '_>, place: &Expr) -> bool {
    let ExprKind::ArrayAccess { array, .. } = &place.kind else { return false; };
    replayable_place(place) && !statically_array_access_object(ctx, array) && !element_binding_is_safe(ctx, array)
}

/// Whether `receiver` is statically an object other than a native XML family.
fn statically_array_access_object(ctx: &LoweringContext<'_, '_>, receiver: &Expr) -> bool {
    let ty = super::array_cast_source::array_cast_source_type_for_ir(ctx, receiver);
    singular_object_class(&ty).is_some_and(|(class, _)|
        !crate::types::builtin_classes::has_native_dimensions(class, ctx.classes))
}

/// Binds `alias` to a reference to the element or property `place` and returns the invoker marker.
fn bind_place_reference(ctx: &mut LoweringContext<'_, '_>, place: &Expr, alias: &str) -> LoweredValue {
    crate::ir_lower::stmt::lower_ref_assign(ctx, alias, place, place.span);
    lower_invoker_ref_variadic_arg_marker(ctx, alias, place.span)
}

/// Coerces a name once before the shared dynamic selector publishes its lifetime.
fn lower_name(ctx: &mut LoweringContext<'_, '_>, property: &Expr) -> LoweredValue {
    let value = lower_expr(ctx, property);
    coerce_runtime_property_name(ctx, value, property.span)
}

/// Publishes a native selection in the caller-owned cell before constructing its binder marker.
pub(super) fn marker(ctx: &mut LoweringContext<'_, '_>, alias: &str, value: LoweredValue, span: Span) -> LoweredValue {
    store_value_into_temp(ctx, alias, PhpType::Mixed, value, span);
    lower_invoker_ref_variadic_arg_marker(ctx, alias, span)
}

/// Throws php's Error when a property named at run time (`$h->$name`) is hooked or readonly and
/// is bound by reference, using a data table of the names the receiver's class (or a subclass)
/// declares with their declaring class.
///
/// A receiver whose class is not statically known has no table to consult and binds as before.
fn reject_dynamic_rejected_property(
    ctx: &mut LoweringContext<'_, '_>, object: &Expr, name: &Expr, span: crate::span::Span,
) {
    let Some(class) = instance_object_class_for_ir(ctx, object) else { return; };
    let class = class.trim_start_matches('\\').to_string();
    let mut hooked: std::collections::BTreeMap<String, String> = Default::default();
    let mut readonly: std::collections::BTreeMap<String, String> = Default::default();
    for (key, info) in ctx.classes.iter() {
        // The receiver may be any subclass: walk the parent chain up to the receiver's class.
        let mut reaches = key.trim_start_matches('\\').eq_ignore_ascii_case(&class);
        let mut parent = info.parent.clone();
        while let (false, Some(name)) = (reaches, parent) {
            reaches = name.trim_start_matches('\\').eq_ignore_ascii_case(&class);
            parent = ctx.classes.get(name.as_str()).and_then(|next| next.parent.clone());
        }
        if !reaches { continue; }
        let declaring = |property: &String| info.property_declaring_classes.get(property).cloned()
            .unwrap_or_else(|| key.to_string());
        for property in info.property_hooks.iter().filter(|(_, hooks)| hooks.any()).map(|(property, _)| property) {
            hooked.entry(property.clone()).or_insert_with(|| declaring(property));
        }
        for property in &info.readonly_properties {
            readonly.entry(property.clone()).or_insert_with(|| declaring(property));
        }
    }
    for (table, prefix, suffix) in [
        (hooked, "Indirect modification of ", " is not allowed"),
        (readonly, "Cannot indirectly modify readonly property ", ""),
    ] {
        if table.is_empty() { continue; }
        let at = |kind| Expr::new(kind, span);
        let literal = |text: &str| at(ExprKind::StringLiteral(text.to_string()));
        let entries = || at(ExprKind::ArrayLiteralAssoc(table.iter()
            .map(|(property, owner)| (literal(property), literal(owner))).collect()));
        let lookup = || at(ExprKind::ArrayAccess { array: Box::new(entries()), index: Box::new(name.clone()) });
        // The names are tested against one string literal (`|a|b|`), which has no heap table to
        // retire on the by-reference edge of every call; the owner table is built only once a
        // name is known to be rejected, on the throwing path.
        let names = format!("|{}|", table.keys().cloned().collect::<Vec<_>>().join("|"));
        let needle = {
            let bar = || literal("|");
            let joined = at(ExprKind::BinaryOp { left: Box::new(bar()), op: crate::parser::ast::BinOp::Concat, right: Box::new(name.clone()) });
            at(ExprKind::BinaryOp { left: Box::new(joined), op: crate::parser::ast::BinOp::Concat, right: Box::new(bar()) })
        };
        let found = at(ExprKind::FunctionCall {
            name: crate::names::Name::unqualified("str_contains"), args: vec![literal(&names), needle] });
        let concat = |left: Expr, right: Expr| at(ExprKind::BinaryOp {
            left: Box::new(left), op: crate::parser::ast::BinOp::Concat, right: Box::new(right) });
        let message = concat(concat(concat(literal(prefix), lookup()), concat(literal("::$"), name.clone())),
            literal(suffix));
        // A plain branch whose rejecting arm throws through the shared access-violation helper,
        // which restores the lowering state of the exits it leaves: the accepted edge continues
        // with exactly the state it had.
        let rejected = lower_expr(ctx, &found);
        let reject = ctx.builder.create_named_block("property.bind.rejected", Vec::new());
        let accept = ctx.builder.create_named_block("property.bind.accepted", Vec::new());
        ctx.builder.terminate(Terminator::CondBr { cond: rejected.value,
            then_target: reject, then_args: Vec::new(), else_target: accept, else_args: Vec::new() });
        ctx.builder.position_at_end(reject);
        crate::ir_lower::stmt::lower_throw_access_error_message(ctx, &message, span);
        ctx.builder.position_at_end(accept);
    }
}
