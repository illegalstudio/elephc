//! Purpose:
//! Direct unset lowering for locals, arrays, properties, and magic methods.
//!
//! Called from:
//! - `crate::ir_lower::expr`.
//!
//! Key details:
//! - Preserves source-order evaluation, EIR typing, effects, and ownership contracts.

use super::*;
mod mixed_dimension;
mod opaque_property_dimension;

mod property_elements;
use property_elements::*;

/// Lowers supported `unset(...)` targets without evaluating them as ordinary call args.
pub(super) fn lower_unset_locals(
    ctx: &mut LoweringContext<'_, '_>,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    for arg in args {
        if let Some(message) = unset_property_element_refusal(ctx, arg) {
            crate::ir_lower::diagnostics::refuse(arg.span, &message);
        }
    }
    if !args.iter().all(|arg| unset_target_supported(ctx, arg)) {
        return None;
    }
    let null = lower_null(ctx, expr);
    let mut changed = None;
    let mut unconditional = false;
    for arg in args {
        let removal = match &arg.kind {
            ExprKind::Variable(name) => {
                let deferred_intl_iterator = matches!(
                    ctx.local_type(name).codegen_repr(),
                    PhpType::Object(class_name)
                        if crate::ir_lower::expr::class_extends_class(
                            ctx,
                            class_name.trim_start_matches('\\'),
                            "IntlIterator",
                        ) && !object_class_has_destructor(ctx, &class_name)
                );
                if !deferred_intl_iterator {
                    // Every other local keeps the eager safe point: elephc has no
                    // root-buffer threshold collector, so deferring a general object
                    // cycle would retain it until an explicit gc_collect_cycles().
                    unconditional = true;
                }
                ctx.unset_local(name, null, Some(arg.span));
                None
            }
            ExprKind::ArrayAccess { array, index } => {
                lower_unset_array_access(ctx, array, index, arg)
            }
            ExprKind::PropertyAccess { object, property }
            | ExprKind::NullsafePropertyAccess { object, property } => {
                lower_unset_property_access(ctx, object, property, arg);
                None
            }
            ExprKind::DynamicPropertyAccess { object, property } => {
                lower_unset_dynamic_property_access(ctx, object, property, arg);
                None
            }
            _ => None,
        };
        if let Some(removal) = removal {
            changed = Some(super::unset_collection::combine_removals(ctx, changed, removal, arg.span));
        } else if !matches!(arg.kind, ExprKind::Variable(_)) {
            unconditional = true;
        }
    }
    if unconditional || changed.is_some() {
        super::unset_collection::collect_after_unset(ctx, changed, unconditional, expr.span);
    }
    Some(null)
}

/// Returns whether an object class declares or inherits a PHP `__destruct`.
fn object_class_has_destructor(ctx: &LoweringContext<'_, '_>, class_name: &str) -> bool {
    let key = crate::names::php_symbol_key("__destruct");
    let mut current = Some(class_name.trim_start_matches('\\').to_string());
    while let Some(name) = current {
        let Some(info) = ctx.classes.get(name.as_str()) else {
            return false;
        };
        if info
            .methods
            .keys()
            .any(|method| crate::names::php_symbol_key(method) == key)
        {
            return true;
        }
        current = info.parent.clone();
    }
    false
}

/// Returns true when an `unset(...)` target has direct EIR lowering.
pub(super) fn unset_target_supported(ctx: &LoweringContext<'_, '_>, arg: &Expr) -> bool {
    match &arg.kind {
        ExprKind::Variable(_) => true,
        ExprKind::ArrayAccess { array, .. } => {
            globals_nested_unset_target(arg)
                || unset_array_access_has_object_receiver(ctx, array)
                || unset_array_access_has_local_array_receiver(ctx, array)
                || unset_array_access_has_property_array_receiver(ctx, array)
                || mixed_dimension::supports(ctx, array)
                || opaque_property_dimension::supports(ctx, array)
                || unset_array_access_property_array_type(ctx, array).is_some()
                || unset_array_access_has_array_access_property_receiver(ctx, array)
                || unset_array_access_static_php_array_receiver(ctx, array).is_some()
        }
        ExprKind::PropertyAccess { object, property }
        | ExprKind::NullsafePropertyAccess { object, property } => {
            unset_property_access_has_direct_lowering(ctx, object, property, arg)
        }
        // `unset($o->{$k})` lowers to `Op::DynamicPropUnset`, whose backend ladder compares the
        // runtime name against the receiver's declared names and then takes php's answer for the
        // matched name on the receiver's runtime class. The name has to be a string: an integer
        // or a boxed value is the general runtime-name capability, not this one.
        ExprKind::DynamicPropertyAccess { object, property } => {
            unset_dynamic_property_access_has_direct_lowering(ctx, object, property)
        }
        _ => false,
    }
}

/// Returns true when an unset target is a nested element of `$GLOBALS['literal']`.
///
/// The target is lowered by snapshotting the global array into a temporary, unsetting through it,
/// and publishing the temporary back to program storage. The direct `unset($GLOBALS['name'])`
/// form is handled separately.
fn globals_nested_unset_target(arg: &Expr) -> bool {
    fn root_name(expr: &Expr) -> Option<&str> {
        match &expr.kind {
            ExprKind::ArrayAccess { array, index } => {
                if matches!(&array.kind, ExprKind::Variable(root) if root == "GLOBALS") {
                    if let ExprKind::StringLiteral(name) = &index.kind {
                        return Some(name);
                    }
                }
                root_name(array)
            }
            _ => None,
        }
    }
    let ExprKind::ArrayAccess { array, .. } = &arg.kind else {
        return false;
    };
    root_name(array).is_some()
}

/// Returns true when an array-access unset receiver is a plain array/hash local whose element the
/// EIR backend can remove.
///
/// Associative arrays remove the element directly; packed indexed arrays are converted to a hash at
/// the unset site (PHP `unset()` leaves a sparse array). Declared PHP arrays keep a boxed
/// packed-or-hash representation, so their reference aliases can observe sparse mutation too.
///
/// A raw by-reference local — a `&$param` or a `&$x` binding — is accepted for the ASSOCIATIVE
/// case only. The removal happens in place there, and `lower_hash_unset` publishes the
/// copy-on-write split back through the receiver's ref cell, so the caller sees it and its slot
/// still describes the same representation. It was refused outright until issue #677, which made
/// `function u(array &$a) { unset($a["b"]); }` a backend error although every other write through a
/// by-reference array (`$a["c"] = 3`, `array_unshift`, `sort`) already worked.
///
/// The raw INDEXED case keeps the refusal, deliberately and permanently: `unset()` leaves a key hole,
/// so the local must become a hash, and the caller's slot — still typed `array<T>` — is storage
/// this callee cannot retype. Accepting it would mean a callee silently changing the
/// representation of a caller's local. The refusal and its two workarounds are documented under
/// "Removing elements with unset" in `docs/php/arrays.md` (issues #677, #1090).
pub(super) fn unset_array_access_has_local_array_receiver(
    ctx: &LoweringContext<'_, '_>,
    array: &Expr,
) -> bool {
    let ExprKind::Variable(name) = &array.kind else {
        return false;
    };
    if ctx.local_type(name).is_php_array() {
        return true;
    }
    match ctx.local_type(name).codegen_repr() {
        PhpType::Mixed => ctx.is_ref_bound_local(name),
        PhpType::AssocArray { .. } => true,
        PhpType::Array(_) => !ctx.is_ref_bound_local(name),
        _ => false,
    }
}

/// Returns true when an array-access unset receiver is a PROPERTY holding an array.
///
/// `unset($obj->prop[$k])` had no direct lowering at all, so it fell through to the generic
/// builtin call and the backend refused it: `unset target shape with 1 lowered operands`. That is
/// a compile error on ordinary php, and on the container code that made it worth finding.
///
/// ASSOCIATIVE storage only. A PACKED property would have to become a hash at the unset site,
/// because PHP does not renumber what survives — and a property's type is one value for the whole
/// program rather than a flow-sensitive one, so recording that promotion retroactively refuses the
/// `$obj->prop[] = $v` written ABOVE the unset. A local has no such problem, which is why the
/// local path converts and this one does not. Left exactly as it was: still refused, not silently
/// renumbered.
pub(super) fn unset_array_access_has_property_array_receiver(
    ctx: &LoweringContext<'_, '_>,
    array: &Expr,
) -> bool {
    let ExprKind::PropertyAccess { object, property } = &array.kind else {
        return false;
    };
    let Some((class_name, _)) = isset_object_expr_class(ctx, object) else {
        return false;
    };
    let Some(class_info) = ctx.classes.get(class_name.as_str()) else {
        return false;
    };
    // A property reached through `__get` is not storage this can write back to.
    if !property_is_accessible_for_ir(ctx, &class_name, class_info, property) {
        return false;
    }
    class_info
        .visible_property(property)
        .is_some_and(|(_, (_, property_ty))| {
            matches!(property_ty.codegen_repr(), PhpType::AssocArray { .. })
        })
}

/// Returns true when an array-access unset receiver is a static ArrayAccess object.
pub(super) fn unset_array_access_has_object_receiver(
    ctx: &LoweringContext<'_, '_>,
    array: &Expr,
) -> bool {
    let ty = super::array_cast_source::array_cast_source_type_for_ir(ctx, array);
    type_satisfies_array_access_for_ir(ctx, &ty)
}

/// Lowers `unset($array[$key])`, dispatching on the receiver kind.
///
/// A declared PHP array uses boxed sparse storage without changing its reference ABI. An
/// associative-array local removes the element in place through `Op::HashUnset`, whether or not
/// it is by-reference: the backend publishes the copy-on-write split through the receiver's place,
/// so a `&$param` reaches the caller's table. A packed indexed-array local is first converted to a
/// hash (PHP keeps the surviving keys without renumbering) and then removed, which is a
/// representation change and therefore stays limited to a local this function owns. An
/// `ArrayAccess` object dispatches to its `offsetUnset($key)` method like before, and a raw
/// by-reference INDEXED local falls through to that path.
///
/// An element of a declared-array, associative or boxed `Mixed` object property, and of a
/// declared-array static property, is removed through the same storage the element writes mutate
/// (issue #750). A property holding an ArrayAccess object dispatches to its `offsetUnset` after
/// the key, and a readonly array property raises PHP's indirect-modification `Error`.
pub(super) fn lower_unset_array_access(
    ctx: &mut LoweringContext<'_, '_>,
    array: &Expr,
    index: &Expr,
    expr: &Expr,
) -> Option<LoweredValue> {
    let can_gate = super::unset_collection::key_can_gate_removal(ctx, index);
    if matches!(array.kind, ExprKind::Variable(_))
        && unset_array_access_has_object_receiver(ctx, array)
    {
        let (key, key_temp) = evaluate_once(ctx, index, expr);
        let owner = key_temp
            .as_ref()
            .filter(|name| Ownership::php_type_needs_lifetime_tracking(&ctx.local_type(name)))
            .map(|name| ctx.local_slots[name]);
        if let Some(slot) = owner {
            register_owned_call_operand(ctx, slot, expr.span);
        }
        let removed = lower_unset_array_access_from_key(ctx, array, &key, expr, can_gate);
        if let Some(slot) = owner {
            unregister_owned_call_operand(ctx, slot, expr.span);
        }
        release_evaluated_once(ctx, key_temp, expr.span);
        removed
    } else {
        lower_unset_array_access_from_key(ctx, array, index, expr, can_gate)
    }
}

/// Selects storage after object-variable key side effects and returns a safe collection gate.
fn lower_unset_array_access_from_key(
    ctx: &mut LoweringContext<'_, '_>,
    array: &Expr,
    index: &Expr,
    expr: &Expr,
    can_gate: bool,
) -> Option<LoweredValue> {
    // `unset($GLOBALS['a'][...])` mutates the global array in place. Snapshot the global into a
    // temporary, unset through that temporary, then publish it back; unsetting a detached
    // `$GLOBALS` projection would leave the global entry untouched.
    if let Some((temp, rewritten, name)) =
        crate::ir_lower::stmt::capture_globals_array_target(ctx, array, expr.span, false)
    {
        let _ = lower_unset_array_access_from_key(ctx, &rewritten, index, expr, can_gate);
        let updated = ctx.load_local(&temp, Some(expr.span));
        ctx.store_program_global(&name, updated, Some(expr.span));
        return None;
    }
    // `unset($GLOBALS['name'])` removes the program-global binding itself, not an entry in a
    // detached projection. Clearing the written marker is what makes the name answer false to
    // `isset` / `array_key_exists` and warn again on a direct read.
    if matches!(&array.kind, ExprKind::Variable(root) if root == "GLOBALS") {
        if let ExprKind::StringLiteral(name) = &index.kind {
            if ctx.has_program_global_storage(name) {
                let null = lower_null(ctx, expr);
                if ctx.in_main {
                    ctx.unset_local(name, null, Some(expr.span));
                } else {
                    ctx.store_program_global(name, null, Some(expr.span));
                    ctx.clear_global_written(name, Some(expr.span));
                }
                return None;
            }
        }
    }
    if let ExprKind::PropertyAccess { object, property } = &array.kind {
        if let Some(property_ty) = unset_array_access_property_array_type(ctx, array) {
            if let Some(message) = readonly_property_element_unset_message(ctx, object, property) {
                lower_unset_readonly_property_element(ctx, object, property, &message, index, expr);
                return None;
            }
            let removed =
                lower_unset_property_array_element(ctx, object, property, &property_ty, index, expr);
            let reports = can_gate && property_element_unset_reports_removal(ctx, object, property);
            return reports.then_some(removed);
        }
        if unset_array_access_has_array_access_property_receiver(ctx, array) {
            lower_unset_array_access_property_offset(ctx, array, object, property, index, expr);
            return None;
        }
    }
    if let Some((receiver, property)) = unset_array_access_static_php_array_receiver(ctx, array) {
        let removed = lower_unset_static_property_array_element(ctx, receiver, property, index, expr);
        return removed.filter(|_| can_gate);
    }
    if opaque_property_dimension::supports(ctx, array) {
        opaque_property_dimension::lower(ctx, array, index, expr);
        return None;
    }
    if mixed_dimension::supports(ctx, array) {
        mixed_dimension::lower(ctx, array, index, expr);
        return None;
    }
    if let ExprKind::Variable(name) = &array.kind {
        if ctx.local_type(name).is_php_array()
            || (ctx.is_ref_bound_local(name)
                && ctx.local_type(name).codegen_repr() == PhpType::Mixed)
        {
            let removed = lower_unset_boxed_array_element(ctx, name, array.span, index, expr);
            return can_gate.then_some(removed);
        }
        match ctx.local_type(name).codegen_repr() {
            PhpType::AssocArray { .. } => {
                let removed = lower_unset_hash_element(ctx, name, array.span, index, expr);
                return can_gate.then_some(removed);
            }
            PhpType::Array(elem_ty) if !ctx.is_ref_bound_local(name) => {
                let elem_ty = if *elem_ty == PhpType::Never {
                    PhpType::Mixed
                } else {
                    *elem_ty
                };
                let removed = lower_unset_indexed_element(ctx, name, elem_ty, array.span, index, expr);
                return can_gate.then_some(removed);
            }
            _ => {}
        }
    }
    if let ExprKind::PropertyAccess { object, property } = &array.kind {
        if lower_unset_property_element(ctx, object, property, index, expr) {
            return None;
        }
    }
    let ty = array_cast_source::array_cast_source_type_for_ir(ctx, array);
    let object = lower_expr(ctx, array);
    native_dimension_probes::lower(
        ctx,
        object,
        &ty,
        index,
        elephc_builtin_contract::ObjectDimension::Unset,
        expr,
    );
    None
}

/// Lowers `unset($obj->prop[$key])` on a property that holds an ARRAY.
///
/// The dispatch above only ever recognised a plain LOCAL, so an array held in a property fell
/// through to the `offsetUnset()` synthetic — which a class that does not implement `ArrayAccess`
/// cannot answer, and the backend refused the call outright: `unset target shape with 1 lowered
/// operands`. That refusal is a compile error on ordinary php, and it is the same one
/// `unset($obj->prop[$k])` produces in Symfony's own container code.
///
/// `HashUnset` publishes the possibly-relocated table back through the receiver's PLACE, and a
/// `PropGet` reached through an `Acquire` is one the backend already resolves, so nothing new is
/// needed to make the write land.
///
/// Answers whether it handled the target: an `ArrayAccess` object still belongs to the caller's
/// `offsetUnset()` path below.
fn lower_unset_property_element(
    ctx: &mut LoweringContext<'_, '_>,
    object: &Expr,
    property: &str,
    index: &Expr,
    expr: &Expr,
) -> bool {
    let object_value = lower_expr(ctx, object);
    let Some(property_ty) =
        crate::ir_lower::stmt::static_property_helpers::object_property_type(
            ctx,
            object_value.value,
            property,
        )
    else {
        return false;
    };
    if !matches!(property_ty.codegen_repr(), PhpType::AssocArray { .. }) {
        return false;
    }
    let data = ctx.intern_string(property);
    let loaded = ctx.emit_value(
        Op::PropGet,
        vec![object_value.value],
        Some(Immediate::Data(data)),
        property_ty.codegen_repr(),
        Op::PropGet.default_effects(),
        Some(expr.span),
    );
    let loaded = crate::ir_lower::ownership::acquire_if_refcounted(ctx, loaded, Some(expr.span));
    let index_value = lower_expr(ctx, index);
    ctx.emit_void(
        Op::HashUnset,
        vec![loaded.value, index_value.value],
        None,
        Op::HashUnset.default_effects(),
        Some(expr.span),
    );
    true
}

/// Detaches the declared array cell before sparse removal and roots an owned key across callbacks.
fn lower_unset_boxed_array_element(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    array_span: Span,
    index: &Expr,
    expr: &Expr,
) -> LoweredValue {
    let index_value = lower_expr(ctx, index);
    // Clearing a key temp through a PHP null assignment widens its storage to Mixed.
    // Reloading it as Str then creates an unrooted copy before the destructor can throw.
    // Keep the concrete operand and clear its scoped owner without changing the slot type.
    let (index_value, key_owner) = root_owned_call_operand(ctx, index_value, index.span);
    let array_value = crate::ir_lower::stmt::load_array_local_for_write(ctx, name, array_span);
    let removed = ctx.emit_value(
        Op::OffsetUnset,
        vec![array_value.value, index_value.value],
        None,
        PhpType::Bool,
        Op::OffsetUnset.default_effects(),
        Some(expr.span),
    );
    if let Some(slot) = key_owner {
        retire_owned_call_operand(ctx, slot, expr.span);
    }
    removed
}

/// Lowers `unset($hash[$key])` for an associative-array local as a `HashUnset` instruction.
///
/// Loads the array local, lowers the key, and emits the removal. The backend (`lower_hash_unset`)
/// copy-on-write splits the table, releases the removed key/value payloads, and stores the unique
/// table pointer back into the local slot, so no explicit store-back is needed here. Owned key
/// temporaries remain unwind-visible across destructors and are retired before collection.
pub(super) fn lower_unset_hash_element(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    array_span: Span,
    index: &Expr,
    expr: &Expr,
) -> LoweredValue {
    let array_value = ctx.load_local(name, Some(array_span));
    let index_value = lower_expr(ctx, index);
    let (index_value, key_owner) = root_owned_call_operand(ctx, index_value, index.span);
    let removed = ctx.emit_value(
        Op::HashUnset,
        vec![array_value.value, index_value.value],
        None,
        PhpType::Bool,
        Op::HashUnset.default_effects(),
        Some(expr.span),
    );
    if let Some(slot) = key_owner {
        retire_owned_call_operand(ctx, slot, index.span);
    }
    removed
}

/// Lowers `unset($arr[$key])` for a packed indexed-array local.
///
/// PHP's `unset()` removes a key without renumbering, so the array can no longer be a contiguous
/// packed list (e.g. `unset([1,2,3][1])` leaves keys `0` and `2`). The local is converted to a hash
/// (`Op::ArrayToHash`) and retyped as `AssocArray<Int, T>`, after which the element is removed
/// through `HashUnset`. Subsequent uses of the local therefore see the associative representation.
pub(super) fn lower_unset_indexed_element(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    elem_ty: PhpType,
    array_span: Span,
    index: &Expr,
    expr: &Expr,
) -> LoweredValue {
    let array_value = ctx.load_local(name, Some(array_span));
    let assoc_ty = PhpType::AssocArray {
        key: Box::new(PhpType::Int),
        value: Box::new(elem_ty),
    };
    let hash = ctx.emit_value(
        Op::ArrayToHash,
        vec![array_value.value],
        None,
        assoc_ty.clone(),
        Op::ArrayToHash.default_effects(),
        Some(array_span),
    );
    ctx.store_mutated_local(name, hash, assoc_ty, Some(array_span));
    lower_unset_hash_element(ctx, name, array_span, index, expr)
}

/// Returns true when a property unset target can be lowered without normal property storage support.
pub(super) fn unset_property_access_has_direct_lowering(
    ctx: &LoweringContext<'_, '_>,
    object: &Expr,
    property: &str,
    member: &Expr,
) -> bool {
    if needs_native_xml_property_dispatch(ctx, object, property) { return true; }
    if checked_object_expr_class(ctx, object, member).is_none()
        && matches!(unset_operand_type(ctx, object).codegen_repr(), PhpType::Mixed | PhpType::Union(_))
    {
        return true;
    }
    matches!(
        property_unset_action(ctx, object, property, member),
        Some(
            UnsetPropertyAction::Magic
                | UnsetPropertyAction::Noop
                | UnsetPropertyAction::ClearSlot
                | UnsetPropertyAction::RemoveDynamic
                | UnsetPropertyAction::RuntimeClass
        )
    )
}

/// Lowers `unset($object->property)` for magic, no-op, fixed-slot and dynamic property targets.
pub(crate) fn lower_unset_property_access(
    ctx: &mut LoweringContext<'_, '_>,
    object: &Expr,
    property: &str,
    expr: &Expr,
) {
    if needs_native_xml_property_dispatch(ctx, object, property) {
        let object = lower_member_receiver(ctx, object, expr);
        lower_boxed_xml_property_unset(ctx, object, property, expr);
        return;
    }
    // An eval barrier can widen a named receiver to Mixed. The runtime-name ladder
    // still resolves its physical slot and access rights on the current object.
    if checked_object_expr_class(ctx, object, expr).is_none()
        && matches!(unset_operand_type(ctx, object).codegen_repr(), PhpType::Mixed | PhpType::Union(_))
    {
        let name = Expr::new(ExprKind::StringLiteral(property.to_string()), expr.span);
        lower_unset_dynamic_property_access(ctx, object, &name, expr);
        return;
    }
    let action = property_unset_action(ctx, object, property, expr);
    match action {
        Some(UnsetPropertyAction::Magic) => {
            let object = lower_member_receiver(ctx, object, expr);
            lower_magic_property_unset(ctx, object, property, expr);
        }
        Some(UnsetPropertyAction::Noop) => {
            let object = lower_member_receiver(ctx, object, expr);
            // A runtime SUBCLASS can declare `__unset` where the static class does not, and php
            // calls it on such an instance instead of doing nothing. The receiver is lowered once,
            // before the guard, so php's evaluation order is unchanged either way.
            lower_guarded_magic_property_unset(ctx, object, property, expr, |_, _| {});
        }
        // Both storage shapes share `Op::PropUnset`: the backend already resolves the
        // receiver's property storage, so it picks the fixed-slot marker or the
        // dynamic-hash removal from the same instruction.
        Some(UnsetPropertyAction::ClearSlot | UnsetPropertyAction::RemoveDynamic) => {
            let object = lower_member_receiver(ctx, object, expr);
            lower_guarded_magic_property_unset(ctx, object, property, expr, |ctx, object| {
                let data = ctx.intern_string(property);
                ctx.emit_void(
                    Op::PropUnset,
                    vec![object.value],
                    Some(Immediate::Data(data)),
                    Op::PropUnset.default_effects(),
                    Some(expr.span),
                );
            });
        }
        Some(UnsetPropertyAction::RuntimeClass) => {
            let name = Expr::new(ExprKind::StringLiteral(property.to_string()), expr.span);
            lower_unset_dynamic_property_access(ctx, object, &name, expr);
        }
        Some(UnsetPropertyAction::Fallback) | None => {}
    }
}

/// Returns true when `unset($object->{$name})` has a direct EIR lowering.
///
/// The receiver must be an object whose class the module knows, or a boxed `Mixed`, and the name
/// expression must be a string. Everything else keeps the shared unsupported diagnostic rather
/// than a lowering that would have to guess which storage the name addresses.
pub(super) fn unset_dynamic_property_access_has_direct_lowering(
    ctx: &LoweringContext<'_, '_>,
    object: &Expr,
    property: &Expr,
) -> bool {
    // `unset($o->$k)` almost always spells the name as a LOCAL, and `infer_expr_type_syntactic`
    // has no `Variable` arm at all: it answers from the expression's own shape. Asking it alone
    // therefore rejected the ordinary form and kept only a literal or a concatenation, so the
    // whole runtime-name lowering was unreachable from the syntax php programs actually use.
    if !matches!(unset_operand_type(ctx, property).codegen_repr(), PhpType::Str) {
        return false;
    }
    if isset_object_expr_class(ctx, object).is_some() {
        return true;
    }
    // A boxed receiver and a union both reach the Mixed ladder in the backend, which unboxes,
    // keeps non-objects out and then dispatches on the runtime class id, so both are lowerable.
    matches!(
        unset_operand_type(ctx, object).codegen_repr(),
        PhpType::Mixed | PhpType::Union(_)
    )
}

/// Predicts unset receiver/member results while preserving narrow builtin name hints.
fn unset_operand_type(ctx: &LoweringContext<'_, '_>, expr: &Expr) -> PhpType {
    match &expr.kind {
        ExprKind::Variable(name) => ctx.local_types.get(name).cloned()
            .unwrap_or_else(|| infer_expr_type_syntactic(expr)),
        ExprKind::FunctionCall { name, .. }
            if ctx.functions.contains_key(name.as_str()) || ctx.extern_functions.contains_key(name.as_str()) =>
        {
            call_return_type(ctx, name.as_str(), &[])
        }
        ExprKind::FunctionCall { .. } => infer_expr_type_syntactic(expr),
        _ => super::array_cast_source::array_cast_source_type_for_ir(ctx, expr),
    }
}

/// Lowers `unset($object->{$name})` for a property name only known at run time.
///
/// The receiver and the name are evaluated once, in source order, exactly as php does, and the
/// backend decides the rest: it is the only place that can compare the runtime name against the
/// receiver's declared names and then ask php's answer for the RUNTIME class.
pub(super) fn lower_unset_dynamic_property_access(
    ctx: &mut LoweringContext<'_, '_>,
    object: &Expr,
    property: &Expr,
    expr: &Expr,
) {
    let object = lower_member_receiver(ctx, object, expr);
    let property = lower_expr(ctx, property);
    let property = crate::ir_lower::expr::property_access::coerce_runtime_property_name(
        ctx, property, expr.span,
    );
    let ty = ctx.builder.value_php_type(object.value);
    if ctx.classes.contains_key("SimpleXMLElement")
        && (matches!(ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_))
            || matches!(ty.codegen_repr(), PhpType::Object(ref class)
                if class.is_empty() || ctx.interfaces.contains_key(class))
            || singular_object_class(&ty).is_some_and(|(class, _)|
                crate::types::builtin_classes::has_native_dimensions(class, ctx.classes)))
    {
        lower_boxed_xml_dynamic_property_unset(ctx, object, property, expr);
        return;
    }
    // The removal CAN THROW: a name this scope may not reach raises php's catchable access
    // `Error`. Retiring the owning temporaries only afterwards meant a caught refusal skipped
    // both releases and leaked the receiver and the key. Pinning parks them for the window the
    // throwing instruction occupies, so the unwind path retires them through the record, and the
    // normal path unpins and retires them exactly once as before. Same contract call lowering
    // uses for every throwing instruction that holds owned operands.
    let pins = crate::ir_lower::expr::pin_in_flight_owners(
        ctx,
        &[object.value, property.value],
        expr.span,
    );
    ctx.emit_void(
        Op::DynamicPropUnset,
        vec![object.value, property.value],
        None,
        Op::DynamicPropUnset.default_effects(),
        Some(expr.span),
    );
    crate::ir_lower::expr::unpin_in_flight_owners(ctx, pins, expr.span);
    if ctx.value_needs_release_after_use(property) {
        crate::ir_lower::ownership::release_if_owned(ctx, property, Some(expr.span));
    }
    stabilize_unset_receiver(ctx, object, expr.span);
}

/// Releases an owning receiver temporary once the removal has run.
fn stabilize_unset_receiver(
    ctx: &mut LoweringContext<'_, '_>,
    object: LoweredValue,
    span: Span,
) {
    if ctx.value_is_owning_temporary(object) {
        crate::ir_lower::ownership::release_if_owned(ctx, object, Some(span));
    }
}

/// Wraps an `unset()` lowering in the `instanceof` chain a runtime subclass's `__unset` needs.
///
/// The receiver is already lowered, so the guard adds no evaluation and every branch converges on
/// one merge block. When no subclass adds the accessor the chain is empty and `lower_ordinary`
/// runs exactly where it ran before, with no extra block at all.
/// An owned receiver stays unwind-visible across removal or magic callbacks and is retired once.
fn lower_guarded_magic_property_unset(
    ctx: &mut LoweringContext<'_, '_>,
    object: LoweredValue,
    property: &str,
    expr: &Expr,
    lower_ordinary: impl FnOnce(&mut LoweringContext<'_, '_>, LoweredValue),
) {
    let pins = pin_in_flight_owners(ctx, &[object.value], expr.span);
    let magic_classes =
        crate::ir_lower::stmt::magic_accessor_subclasses(ctx, object.value, property, "__unset");
    if magic_classes.is_empty() {
        lower_ordinary(ctx, object);
        unpin_in_flight_owners(ctx, pins, expr.span);
        stabilize_unset_receiver(ctx, object, expr.span);
        return;
    }
    let merge = ctx
        .builder
        .create_named_block("unset.property.magic.merge", Vec::new());
    for class_name in &magic_classes {
        let magic_block = ctx
            .builder
            .create_named_block("unset.property.magic.call", Vec::new());
        let next_block = ctx
            .builder
            .create_named_block("unset.property.magic.next", Vec::new());
        let matched = crate::ir_lower::stmt::emit_receiver_instanceof(
            ctx,
            object.value,
            class_name,
            expr.span,
        );
        ctx.builder.terminate(Terminator::CondBr {
            cond: matched,
            then_target: magic_block,
            then_args: Vec::new(),
            else_target: next_block,
            else_args: Vec::new(),
        });
        ctx.builder.position_at_end(magic_block);
        // Resolved against the class the guard proved: the receiver's static type does not
        // declare `__unset`, which is the whole reason this branch exists.
        let guarded = crate::ir_lower::stmt::borrow_receiver_as_runtime_class(
            ctx, object, class_name, expr.span,
        );
        lower_magic_property_unset(ctx, guarded, property, expr);
        branch_to(ctx, merge);
        ctx.builder.position_at_end(next_block);
    }
    lower_ordinary(ctx, object);
    branch_to(ctx, merge);
    ctx.builder.position_at_end(merge);
    unpin_in_flight_owners(ctx, pins, expr.span);
    stabilize_unset_receiver(ctx, object, expr.span);
}

/// Describes how `unset($object->property)` should be lowered for a known receiver class.
pub(super) enum UnsetPropertyAction {
    Fallback,
    Magic,
    Noop,
    /// The property has a fixed value slot, so PHP's `unset()` leaves an observable removed state.
    /// Typed slots use the uninitialized-property error state. Untyped slots selected during type
    /// checking use boxed `Mixed` storage and answer a later read with PHP null plus a warning.
    ClearSlot,
    /// The property lives in the receiver's dynamic-property hash (`stdClass`, or an
    /// undeclared name on an `#[AllowDynamicProperties]` class), where PHP's `unset()`
    /// really is a key removal.
    RemoveDynamic,
    /// The receiver's runtime class is only known through a boxed `Mixed`/union value, so the
    /// literal name still dispatches through the runtime class ladder.
    RuntimeClass,
}

/// Selects the PHP-visible `unset()` behavior for a statically known object property operand.
pub(super) fn property_unset_action(
    ctx: &LoweringContext<'_, '_>,
    object: &Expr,
    property: &str,
    member: &Expr,
) -> Option<UnsetPropertyAction> {
    let Some((class_name, _)) = checked_object_expr_class(ctx, object, member) else {
        return matches!(
            unset_operand_type(ctx, object).codegen_repr(),
            PhpType::Mixed | PhpType::Union(_)
        )
        .then_some(UnsetPropertyAction::RuntimeClass);
    };
    // Every `stdClass` property is a hash entry, so `unset()` is a plain key removal and
    // `stdClass` declares no magic methods that could intercept it.
    if is_builtin_stdclass_name(&class_name) {
        return Some(UnsetPropertyAction::RemoveDynamic);
    }
    let class_info = ctx.classes.get(class_name.as_str())?;
    if crate::types::builtin_classes::native_property_method(&class_name, property,
        elephc_builtin_contract::ObjectProperty::Unset, ctx.classes).is_some()
    { return Some(UnsetPropertyAction::Magic); }
    // php 7.4 removed shadow properties: a strict ancestor's `private $p` is not in this class's
    // by-name table, so `unset($child->p)` removes the DISTINCT dynamic entry of that name and
    // leaves the ancestor's slot alone. The accessibility ladder below still answers for that
    // slot under its plain name and would have chosen `__unset` or a no-op, so this arm comes
    // first. Without reserved hash storage there is no entry to remove and php's answer really
    // is a no-op, which is what `dynamic_property_unset_action` falls back to.
    if crate::types::property_name_shadows_ancestor_private_slot(
        ctx.classes,
        &class_name,
        property,
        ctx.current_class.as_deref(),
    ) {
        // php consults `__unset` for such a name exactly as it does for one the class never
        // declared, measured on php 8.5.10 from the child scope and from global scope alike.
        if class_method_signature(ctx, &class_name, &php_symbol_key("__unset")).is_some() {
            return Some(UnsetPropertyAction::Magic);
        }
        return Some(UnsetPropertyAction::RemoveDynamic);
    }
    if class_info.dynamic_property_hash_is_name_addressable()
        && class_info.visible_property(property).is_none()
    {
        return Some(dynamic_property_unset_action(ctx, &class_name));
    }
    if property_is_accessible_for_ir(ctx, &class_name, class_info, property) {
        // PHP does NOT consult `__unset` for a property it can see: it removes the property
        // itself. Type checking widens an untyped slot this operation can reach to boxed `Mixed`,
        // while typed slots already own an uninitialized marker, so both can now preserve the
        // removed state in their fixed storage.
        return Some(UnsetPropertyAction::ClearSlot);
    }
    if class_method_signature(ctx, &class_name, &php_symbol_key("__unset")).is_some() {
        Some(UnsetPropertyAction::Magic)
    } else {
        Some(UnsetPropertyAction::Noop)
    }
}

/// Lowers a magic `__unset($name)` call, guarding nullable receivers as a no-op.
pub(super) fn lower_magic_property_unset(
    ctx: &mut LoweringContext<'_, '_>,
    object: LoweredValue,
    property: &str,
    expr: &Expr,
) {
    if value_is_nullable(ctx, object.value) {
        lower_nullable_magic_property_unset(ctx, object, property, expr);
        return;
    }
    let args = vec![Expr::new(
        ExprKind::StringLiteral(property.to_string()),
        expr.span,
    )];
    let method = native_property_method_for_value(ctx, object.value, property,
        elephc_builtin_contract::ObjectProperty::Unset).unwrap_or("__unset");
    // Preserve the receiver selected by the runtime-subclass or native-property guard.
    lower_method_call_with_receiver_direct(ctx, object, method, &args, Op::MethodCall, expr);
}

/// Lowers `__unset` for nullable receivers, doing nothing when the receiver is null.
pub(super) fn lower_nullable_magic_property_unset(
    ctx: &mut LoweringContext<'_, '_>,
    object: LoweredValue,
    property: &str,
    expr: &Expr,
) {
    let null_block = ctx
        .builder
        .create_named_block("unset.property.null", Vec::new());
    let call_block = ctx
        .builder
        .create_named_block("unset.property.call", Vec::new());
    let merge = ctx
        .builder
        .create_named_block("unset.property.merge", Vec::new());
    let is_null = ctx.emit_value(
        Op::IsNull,
        vec![object.value],
        None,
        PhpType::Bool,
        Op::IsNull.default_effects(),
        Some(expr.span),
    );
    ctx.builder.terminate(Terminator::CondBr {
        cond: is_null.value,
        then_target: null_block,
        then_args: Vec::new(),
        else_target: call_block,
        else_args: Vec::new(),
    });

    ctx.builder.position_at_end(null_block);
    branch_to(ctx, merge);

    ctx.builder.position_at_end(call_block);
    let args = vec![Expr::new(
        ExprKind::StringLiteral(property.to_string()),
        expr.span,
    )];
    let method = native_property_method_for_value(ctx, object.value, property,
        elephc_builtin_contract::ObjectProperty::Unset).unwrap_or("__unset");
    // Preserve the receiver selected by the runtime-subclass or native-property guard.
    lower_method_call_with_receiver_direct(ctx, object, method, &args, Op::MethodCall, expr);
    branch_to(ctx, merge);

    ctx.builder.position_at_end(merge);
}
