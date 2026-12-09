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
                crate::ir_lower::local_definedness::note_unset(ctx, name);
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
                || mixed_dimension::supports(ctx, array)
                || opaque_property_dimension::supports(ctx, array)
                || unset_array_access_property_array_type(ctx, array).is_some()
                || unset_array_access_has_array_access_property_receiver(ctx, array)
                || unset_array_access_static_php_array_receiver(ctx, array).is_some()
                || unset_array_access_has_property_array_receiver(ctx, array)
                || unset_array_access_has_generic_object_property_receiver(ctx, array)
                || unset_array_access_has_static_property_receiver(ctx, array)
                || crate::ir_lower::stmt::nested_local_hash_unset_supported(ctx, arg)
                || crate::ir_lower::stmt::nested_property_hash_unset_supported(ctx, arg)
                || crate::ir_lower::stmt::nested_static_property_hash_unset_supported(ctx, arg)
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

/// Returns true when an array-access unset receiver is a declared static property whose storage
/// can be converted to a sparse hash and written back through the static-property slot.
fn unset_array_access_has_static_property_receiver(
    ctx: &LoweringContext<'_, '_>,
    array: &Expr,
) -> bool {
    let ExprKind::StaticPropertyAccess { receiver, property } = &array.kind else {
        return false;
    };
    matches!(
        static_property_result_type(ctx, receiver, property, array).codegen_repr(),
        PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Mixed | PhpType::Union(_)
    )
}

/// Returns true when an array-access unset receiver is a declared instance property with concrete
/// array storage that can be loaded, sparsified, mutated, and written back directly in EIR.
fn unset_array_access_has_property_array_receiver(
    ctx: &LoweringContext<'_, '_>,
    array: &Expr,
) -> bool {
    let ExprKind::PropertyAccess { object, property } = &array.kind else {
        return false;
    };
    matches!(
        property_access_expr_type_for_ir(ctx, object, property)
            .map(|ty| ty.codegen_repr()),
        Some(PhpType::Array(_) | PhpType::AssocArray { .. })
    )
}

/// Whether `class_name` keeps `property` in no slot of its own and no `__set` intercepts it, so
/// an element unset has to find the property on the run-time object: in a descendant's slot, or
/// in the per-instance hash of `#[AllowDynamicProperties]` and of every class under `eval`.
fn unset_property_has_no_slot(
    ctx: &LoweringContext<'_, '_>,
    class_name: &str,
    property: &str,
) -> bool {
    ctx.classes.get(class_name).is_some_and(|info| {
        info.visible_property(property).is_none() && !info.methods.contains_key("__set")
    })
}

/// Returns true when the receiver is a property of a GENERIC object — one whose class the compiler
/// cannot name, so there is no declared slot to walk, only a boxed cell to read and write back.
///
/// Symfony's generated container is written this way throughout: `getXService($container, …)`
/// takes an UNTYPED parameter and mutates `$container->services[$id]`. The element WRITE already
/// has this path (`lower_generic_object_mixed_property_array_write`); this is what lets the UNSET
/// reach its counterpart instead of the fallback whose only job is to refuse.
///
/// Restricted to a plain variable receiver, which is the shape that occurs and the shape the
/// lowering handles; anything else keeps its existing treatment.
fn unset_array_access_has_generic_object_property_receiver(
    ctx: &LoweringContext<'_, '_>,
    array: &Expr,
) -> bool {
    let ExprKind::PropertyAccess { object, property } = &array.kind else {
        return false;
    };
    if matches!(
        property_access_expr_type_for_ir(ctx, object, property)
            .map(|ty| ty.codegen_repr()),
        Some(PhpType::Mixed | PhpType::Union(_))
    ) {
        return true;
    }
    // A receiver class with no `$property` slot resolves the property on the run-time object,
    // like a gradual receiver: a descendant may declare it (symfony/http-client's
    // `unset($multi->hosts[$host])` on a `ClientState`) or its dynamic hash may hold it.
    let receiver_ty = match &object.kind {
        ExprKind::Variable(name) => ctx.local_type(name),
        _ => unset_operand_type(ctx, object),
    };
    if let PhpType::Object(class_name) = &receiver_ty {
        if unset_property_has_no_slot(ctx, class_name.trim_start_matches('\\'), property) {
            return true;
        }
    }
    let ExprKind::Variable(name) = &object.kind else {
        // A chained receiver whose own type is gradual (`unset($this->store->locks[$name])` over an
        // untyped `$store`, illuminate/cache's `ArrayLock::forceRelease()`) is read and written
        // back exactly like the plain-variable one.
        return matches!(
            unset_operand_type(ctx, object).codegen_repr(),
            PhpType::Mixed | PhpType::Union(_)
        );
    };
    let ty = ctx.local_type(name);
    matches!(ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_))
        || matches!(&ty, PhpType::Object(class_name) if class_name.trim_start_matches('\\').is_empty())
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
        PhpType::Mixed | PhpType::Union(_) => true,
        PhpType::AssocArray { .. } => true,
        PhpType::Array(_) => !ctx.is_ref_bound_local(name) || ctx.is_raw_reference_variadic(name),
        _ => false,
    }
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
    // An OBJECT offset is never an array key, so only an `ArrayAccess` receiver (`WeakMap`,
    // `SplObjectStorage`, a user class) can honour the unset, and it does so through
    // `offsetUnset()`. Laravel's exception handler forgets reported exceptions with
    // `unset($this->reportedExceptionMap[$e])`; the hash paths below would materialize the
    // object as a hash key and refuse the program.
    if matches!(
        crate::ir_lower::expr::array_access::index_expr_key_type(ctx, index),
        PhpType::Object(_)
    ) {
        // A native array has no `offsetUnset()`: php throws "Cannot unset offset of type C on
        // array" naming the key's run-time class.
        if matches!(
            materialized_expr_type_for_merge(ctx, array).codegen_repr(),
            PhpType::Array(_) | PhpType::AssocArray { .. }
        ) {
            use crate::synthetic_class::{e_binop, e_bool, e_call, e_new, e_str, s_if, s_throw};
            let message = e_binop(
                e_binop(
                    e_str("Cannot unset offset of type "),
                    BinOp::Concat,
                    e_call("get_class", vec![index.clone()]),
                ),
                BinOp::Concat,
                e_str(" on array"),
            );
            // Guarded by a constant condition so the code after the unset keeps a live block.
            let throw = s_if(
                e_bool(true),
                vec![s_throw(e_new("TypeError", vec![message]))],
                vec![],
                None,
            );
            crate::ir_lower::stmt::lower_stmt(ctx, &throw);
            return None;
        }
        let synthetic = Expr::new(
            ExprKind::MethodCall {
                object: Box::new(array.clone()),
                method: "offsetUnset".to_string(),
                args: vec![index.clone()],
            },
            expr.span,
        );
        let result = lower_expr(ctx, &synthetic);
        // The call's boxed `null` answer is a temporary of its own; nothing else consumes it.
        if ctx.value_is_owning_temporary(result) {
            crate::ir_lower::ownership::release_if_owned(ctx, result, Some(expr.span));
        }
        return None;
    }
    if crate::ir_lower::stmt::lower_nested_local_hash_unset(ctx, expr) {
        return None;
    }
    if crate::ir_lower::stmt::lower_nested_property_hash_unset(ctx, expr) {
        return None;
    }
    if crate::ir_lower::stmt::lower_nested_static_property_hash_unset(ctx, expr) {
        return None;
    }
    // Shapes the declared-array paths above do not take: gradual (`mixed`) static properties,
    // and instance properties of a receiver whose class the compiler cannot name.
    if let ExprKind::StaticPropertyAccess { receiver, property } = &array.kind {
        if lower_unset_gradual_static_property_element(ctx, receiver, property, index, expr) {
            return None;
        }
    }
    if let ExprKind::PropertyAccess { object, property } = &array.kind {
        if lower_unset_gradual_property_array_element(ctx, object, property, index, expr) {
            return None;
        }
    }
    if let ExprKind::Variable(name) = &array.kind {
        // A gradual (`mixed`, union) local goes through `OffsetUnset` too: the backend branches
        // on the runtime payload, so a boxed ArrayAccess object has its `offsetUnset()` called,
        // null is a no-op and a scalar raises PHP's `Error`.
        if ctx.local_type(name).is_php_array()
            || ctx.local_type(name).codegen_repr() == PhpType::Mixed
        {
            let removed = lower_unset_boxed_array_element(ctx, name, array.span, index, expr);
            return can_gate.then_some(removed);
        }
        match ctx.local_type(name).codegen_repr() {
            PhpType::AssocArray { .. } => {
                let removed = lower_unset_hash_element(ctx, name, array.span, index, expr);
                return can_gate.then_some(removed);
            }
            PhpType::Array(elem_ty) if !ctx.is_ref_bound_local(name) || ctx.is_raw_reference_variadic(name) => {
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

/// Lowers `unset(Class::$property[$key])` by promoting the static array to sparse hash storage,
/// deleting the key, and publishing the possibly relocated container back to the static slot.
fn lower_unset_gradual_static_property_element(
    ctx: &mut LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
    property: &str,
    index: &Expr,
    expr: &Expr,
) -> bool {
    let property_expr = Expr::new(
        ExprKind::StaticPropertyAccess {
            receiver: receiver.clone(),
            property: property.to_string(),
        },
        expr.span,
    );
    let property_ty = static_property_result_type(ctx, receiver, property, &property_expr)
        .codegen_repr();
    if !matches!(
        property_ty,
        PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Mixed | PhpType::Union(_)
    ) {
        return false;
    }
    let property_value = lower_static_property_get(ctx, receiver, property, &property_expr);
    // A gradual static that still holds null -- the default of an untyped `static $cache;` --
    // makes this unset a silent no-op in PHP, where `MixedToHash` would raise the array TypeError.
    // The dimension is evaluated either way, as PHP does.
    let gradual = matches!(property_ty, PhpType::Mixed | PhpType::Union(_));
    let null_guard = if gradual {
        let key = lower_expr(ctx, index);
        let is_null = ctx.emit_value(
            Op::IsNull,
            vec![property_value.value],
            None,
            PhpType::Bool,
            Op::IsNull.default_effects(),
            Some(expr.span),
        );
        let delete = ctx
            .builder
            .create_named_block("unset.static_element.delete", Vec::new());
        let merge = ctx
            .builder
            .create_named_block("unset.static_element.merge", Vec::new());
        ctx.builder.terminate(Terminator::CondBr {
            cond: is_null.value,
            then_target: merge,
            then_args: Vec::new(),
            else_target: delete,
            else_args: Vec::new(),
        });
        ctx.builder.position_at_end(delete);
        Some((key, merge))
    } else {
        None
    };
    let hash_ty = match &property_ty {
        PhpType::Array(element) => PhpType::AssocArray {
            key: Box::new(PhpType::Mixed),
            value: Box::new(element.codegen_repr()),
        },
        PhpType::AssocArray { .. } => property_ty.clone(),
        PhpType::Mixed | PhpType::Union(_) => PhpType::AssocArray {
            key: Box::new(PhpType::Mixed),
            value: Box::new(PhpType::Mixed),
        },
        _ => return false,
    };
    let hash = match property_ty {
        PhpType::Array(_) => ctx.emit_value(
            Op::ArrayToHash,
            vec![property_value.value],
            None,
            hash_ty,
            Op::ArrayToHash.default_effects(),
            Some(expr.span),
        ),
        PhpType::Mixed | PhpType::Union(_) => ctx.emit_value(
            Op::MixedToHash,
            vec![property_value.value],
            None,
            hash_ty,
            Op::MixedToHash.default_effects(),
            Some(expr.span),
        ),
        PhpType::AssocArray { .. } => property_value,
        _ => return false,
    };
    let key = match &null_guard {
        Some((key, _)) => *key,
        None => lower_expr(ctx, index),
    };
    ctx.emit_void(
        Op::HashUnset,
        vec![hash.value, key.value],
        None,
        Op::HashUnset.default_effects(),
        Some(expr.span),
    );
    let stored = if gradual {
        ctx.box_value_as_mixed(hash, PhpType::Mixed, Some(expr.span))
    } else {
        hash
    };
    let data = crate::ir_lower::stmt::static_property_ref_data(ctx, receiver, property);
    ctx.emit_void(
        Op::StoreStaticProperty,
        vec![stored.value],
        Some(Immediate::Data(data)),
        Op::StoreStaticProperty.default_effects(),
        Some(expr.span),
    );
    if let Some((_, merge)) = null_guard {
        branch_to(ctx, merge);
        ctx.builder.position_at_end(merge);
    }
    if ctx.value_is_owning_temporary(key) {
        crate::ir_lower::ownership::release_if_owned(ctx, key, Some(expr.span));
    } else {
        crate::ir_lower::stmt::release_persisted_string_operand(ctx, key, expr.span);
    }
    true
}

/// Lowers `unset($object->property[$key])` by separating the declared array property, promoting
/// indexed storage to a sparse hash when needed, deleting the key, and publishing the possibly
/// relocated container back through the ordinary retaining property store.
fn lower_unset_gradual_property_array_element(
    ctx: &mut LoweringContext<'_, '_>,
    object: &Expr,
    property: &str,
    index: &Expr,
    expr: &Expr,
) -> bool {
    let object = lower_expr(ctx, object);
    let handled = lower_unset_property_array_element_on(ctx, &object, property, index, expr);
    // A chained receiver (`unset($ast->selectClause->selectExpressions[$k])`) is a property read
    // the lowering acquired; neither path below gave it back, so the intermediate object outlived
    // its owner. A fallback (`false`) lowers the receiver again, so this one is released too.
    if ctx.value_is_owning_temporary(object) {
        crate::ir_lower::ownership::release_if_owned(ctx, object, Some(expr.span));
    }
    handled
}

/// Lowers `unset($object->property[$index])` on an already lowered receiver.
fn lower_unset_property_array_element_on(
    ctx: &mut LoweringContext<'_, '_>,
    object: &LoweredValue,
    property: &str,
    index: &Expr,
    expr: &Expr,
) -> bool {
    let object = *object;
    // A receiver class that holds no `$property` itself while a descendant declares it has no
    // slot to walk: the property is resolved on the run-time object (the generic path below).
    let declared_array_property = (!crate::ir_lower::stmt::property_array_writes::is_generic_object_receiver(
        ctx,
        object.value,
        property,
    ))
    .then(|| crate::ir_lower::stmt::object_property_type(ctx, object.value, property))
    .flatten()
    .map(|ty| ty.codegen_repr())
    .filter(|ty| matches!(ty, PhpType::Array(_) | PhpType::AssocArray { .. }));
    let Some(property_ty) = declared_array_property else {
        // No declared ARRAY slot to walk, but the property may still be one boxed cell — either
        // because the receiver's class is unknown (Symfony's generated container) or because the
        // property is declared without a type (Twig's `Node::$attributes`). Both read, modify and
        // write that cell back; anything else keeps falling through to `offsetUnset()`.
        return lower_unset_gradual_property_element(ctx, &object, property, index, expr);
    };
    let data = ctx.intern_string(property);
    // PHP evaluates the dimension even when the property is uninitialized and the unset itself
    // becomes a no-op. Lower it before the initialization branch, then release it once at the
    // merge shared by the present and absent paths.
    let key = lower_expr(ctx, index);
    // The CONTAINER of an `unset` is fetched QUIETLY, like the container of an `isset`/`empty`
    // operand: measured with `php -n` 8.5.6, `unset($o->p['k'])` on an uninitialized typed
    // property neither raises nor initializes it. Over an EVAL-OWNED receiver this fetch leaves
    // compiled code through the bridge, which raises unless the mode is on.
    //
    // This is the ONE-level path. The two- and three-level chains are lowered by
    // `lower_nested_property_hash_unset`, whose gate is `(2..=3).contains(&chain.len())`, so
    // wrapping only that one left exactly this shape uncovered -- and it is the shape Symfony
    // writes: `unset($this->checkedLazyNodes[$id])` in `CheckCircularReferencesPass`.
    // An UNINITIALIZED typed property makes the whole `unset` a no-op, so the slot is probed
    // BEFORE the fetch. Doing it after is not enough: the fetch itself is what raises on the
    // native path, through the compiled typed-property read guard, which no interpreter-side
    // mode can reach. Measured under `php -n` 8.5.6, `unset($o->p['k'])` on `public array $p;`
    // left unassigned neither raises nor initializes it -- `isset($o->p)` is still `false`
    // afterwards -- while the same unset on a written property really does delete the element
    // and leaves the (now empty) array initialized.
    //
    // The probe reads the object's own initialization marker, which is the right store on both
    // routes: an AOT class keeps its property values in native slots even when the INSTANCE is
    // eval-owned. An eval-DECLARED class never reaches this lowering, because
    // `object_property_type` above would not have resolved a declared array type for it.
    let absent_block = ctx
        .builder
        .create_named_block("unset.property_element.absent", Vec::new());
    let fetch_block = ctx
        .builder
        .create_named_block("unset.property_element.fetch", Vec::new());
    let delete_block = ctx
        .builder
        .create_named_block("unset.property_element.delete", Vec::new());
    let merge = ctx
        .builder
        .create_named_block("unset.property_element.merge", Vec::new());
    let initialized = ctx.emit_value(
        Op::PropInitialized,
        vec![object.value],
        Some(Immediate::Data(data)),
        PhpType::Bool,
        Op::PropInitialized.default_effects(),
        Some(expr.span),
    );
    ctx.builder.terminate(Terminator::CondBr {
        cond: initialized.value,
        then_target: fetch_block,
        then_args: Vec::new(),
        else_target: absent_block,
        else_args: Vec::new(),
    });

    ctx.builder.position_at_end(absent_block);
    branch_to(ctx, merge);

    ctx.builder.position_at_end(fetch_block);
    crate::ir_lower::expr::emit_quiet_property_fetch(ctx, true, expr.span);
    let property_value = ctx.emit_value(
        Op::PropGet,
        vec![object.value],
        Some(Immediate::Data(data)),
        property_ty.clone(),
        Op::PropGet.default_effects(),
        Some(expr.span),
    );
    crate::ir_lower::expr::emit_quiet_property_fetch(ctx, false, expr.span);
    // A container that still comes back absent is skipped as well. `ArrayToHash` of a null
    // container is what segfaulted the Symfony worker once the fetch stopped raising, so the
    // second guard stays even though the probe above should already have branched away.
    let is_absent = ctx.emit_value(
        Op::IsNull,
        vec![property_value.value],
        None,
        PhpType::Bool,
        Op::IsNull.default_effects(),
        Some(expr.span),
    );
    ctx.builder.terminate(Terminator::CondBr {
        cond: is_absent.value,
        then_target: absent_block,
        then_args: Vec::new(),
        else_target: delete_block,
        else_args: Vec::new(),
    });

    ctx.builder.position_at_end(delete_block);
    let property_value =
        crate::ir_lower::ownership::acquire_if_refcounted(ctx, property_value, Some(expr.span));
    let hash_ty = match &property_ty {
        PhpType::Array(element) => PhpType::AssocArray {
            key: Box::new(PhpType::Mixed),
            value: Box::new(element.codegen_repr()),
        },
        PhpType::AssocArray { .. } => property_ty.clone(),
        _ => unreachable!("array property type checked above"),
    };
    let hash = if matches!(property_ty, PhpType::Array(_)) {
        ctx.emit_value(
            Op::ArrayToHash,
            vec![property_value.value],
            None,
            hash_ty.clone(),
            Op::ArrayToHash.default_effects(),
            Some(expr.span),
        )
    } else {
        property_value
    };
    ctx.emit_void(
        Op::HashUnset,
        vec![hash.value, key.value],
        None,
        Op::HashUnset.default_effects(),
        Some(expr.span),
    );
    ctx.emit_void(
        Op::PropSet,
        vec![object.value, hash.value],
        Some(Immediate::Data(data)),
        Op::PropSet.default_effects(),
        Some(expr.span),
    );
    crate::ir_lower::stmt::release_rewritten_property_value_after_retaining_store(
        ctx,
        &hash_ty,
        hash,
        expr.span,
    );
    branch_to(ctx, merge);

    ctx.builder.position_at_end(merge);
    if ctx.value_is_owning_temporary(key) {
        crate::ir_lower::ownership::release_if_owned(ctx, key, Some(expr.span));
    } else {
        crate::ir_lower::stmt::release_persisted_string_operand(ctx, key, expr.span);
    }
    true
}

/// Lowers `unset($obj->prop[$key])` when the receiver is a GENERIC object, not a known class.
///
/// The element WRITE through the same shape already exists
/// (`lower_generic_object_mixed_property_array_write`) and exists because Symfony's generated
/// container passes itself as an UNTYPED parameter — `getXService($container, …)` mutating
/// `$container->services[$id]` — so the declared-property ladder has no class to walk. The unset
/// in the container's own `catch` block is the same shape and used to be refused outright.
///
/// Read, modify, write back: the property is one boxed cell, `MixedToHash` makes an independently
/// owned sparse hash of it (so removing a key cannot mutate an alias of the original boxed array,
/// and PHP's non-renumbering `unset()` holds for an indexed source too), the key goes, and the
/// result is boxed back into the same property.
///
/// `PropInitialized` guards the absent property: `unset($o->missing['k'])` is a silent no-op in
/// PHP, while `MixedToHash` of a null raises the gradual array `TypeError`.
///
/// The new box is NOT released after the store: `property_store_keeps_independent_ref(Mixed,
/// Mixed)` is false, so the `PropSet` takes the reference. That is the one place this differs from
/// the typed path above, which stores back the very pointer it retained and therefore releases it.
fn lower_unset_gradual_property_element(
    ctx: &mut LoweringContext<'_, '_>,
    object: &LoweredValue,
    property: &str,
    index: &Expr,
    expr: &Expr,
) -> bool {
    let receiver_is_generic =
        crate::ir_lower::stmt::property_array_writes::is_generic_object_receiver(
            ctx,
            object.value,
            property,
        );
    let property_is_gradual = matches!(
        crate::ir_lower::stmt::object_property_type(ctx, object.value, property)
            .map(|ty| ty.codegen_repr()),
        Some(PhpType::Mixed | PhpType::Union(_))
    );
    if !receiver_is_generic && !property_is_gradual {
        return false;
    }
    // A receiver whose class holds the name only through a descendant is read and written back
    // through a boxed `Mixed` view, as an untyped receiver is: the property ops resolve the slot
    // from the run-time class. The box is this site's own temporary, retired at the merge.
    let descendant_box = match ctx.builder.value_php_type(object.value) {
        PhpType::Object(class_name)
            if unset_property_has_no_slot(ctx, class_name.trim_start_matches('\\'), property) =>
        {
            Some(ctx.box_value_as_mixed(*object, PhpType::Mixed, Some(expr.span)))
        }
        _ => None,
    };
    let object = descendant_box.as_ref().unwrap_or(object);
    let data = ctx.intern_string(property);
    // PHP evaluates the dimension even when the unset turns out to be a no-op.
    let key = lower_expr(ctx, index);
    let absent_block = ctx
        .builder
        .create_named_block("unset.generic_property_element.absent", Vec::new());
    let delete_block = ctx
        .builder
        .create_named_block("unset.generic_property_element.delete", Vec::new());
    let merge = ctx
        .builder
        .create_named_block("unset.generic_property_element.merge", Vec::new());
    let initialized = ctx.emit_value(
        Op::PropInitialized,
        vec![object.value],
        Some(Immediate::Data(data)),
        PhpType::Bool,
        Op::PropInitialized.default_effects(),
        Some(expr.span),
    );
    ctx.builder.terminate(Terminator::CondBr {
        cond: initialized.value,
        then_target: delete_block,
        then_args: Vec::new(),
        else_target: absent_block,
        else_args: Vec::new(),
    });

    ctx.builder.position_at_end(absent_block);
    branch_to(ctx, merge);

    ctx.builder.position_at_end(delete_block);
    let property_value = ctx.emit_value(
        Op::PropGet,
        vec![object.value],
        Some(Immediate::Data(data)),
        PhpType::Mixed,
        Op::PropGet.default_effects(),
        Some(expr.span),
    );
    // An ArrayAccess OBJECT held by the gradual property has its `offsetUnset()` called, as PHP
    // does; the array reading below would raise the gradual array TypeError for it.
    let is_object = ctx.emit_value(
        Op::TypePredicate,
        vec![property_value.value],
        Some(Immediate::TypePredicate(crate::ir::PhpTypePredicate::Object)),
        PhpType::Bool,
        Op::TypePredicate.default_effects(),
        Some(expr.span),
    );
    let object_block = ctx
        .builder
        .create_named_block("unset.generic_property_element.object", Vec::new());
    let array_block = ctx
        .builder
        .create_named_block("unset.generic_property_element.array", Vec::new());
    ctx.builder.terminate(Terminator::CondBr {
        cond: is_object.value,
        then_target: object_block,
        then_args: Vec::new(),
        else_target: array_block,
        else_args: Vec::new(),
    });
    ctx.builder.position_at_end(object_block);
    ctx.emit_void(
        Op::OffsetUnset,
        vec![property_value.value, key.value],
        None,
        Op::OffsetUnset.default_effects(),
        Some(expr.span),
    );
    if ctx.value_is_owning_temporary(property_value) {
        crate::ir_lower::ownership::release_if_owned(ctx, property_value, Some(expr.span));
    }
    branch_to(ctx, merge);
    ctx.builder.position_at_end(array_block);
    let assoc_ty = PhpType::AssocArray {
        key: Box::new(PhpType::Mixed),
        value: Box::new(PhpType::Mixed),
    };
    let hash = ctx.emit_value(
        Op::MixedToHash,
        vec![property_value.value],
        None,
        assoc_ty,
        Op::MixedToHash.default_effects(),
        Some(expr.span),
    );
    // `MixedToHash` builds an independent hash and only BORROWS its source, so the retained
    // property read is retired here. Leaving it made every `unset($o->arr[$k])` keep the whole
    // property value (and each object in it) alive for the rest of the program.
    if ctx.value_is_owning_temporary(property_value) {
        crate::ir_lower::ownership::release_if_owned(ctx, property_value, Some(expr.span));
    }
    ctx.emit_void(
        Op::HashUnset,
        vec![hash.value, key.value],
        None,
        Op::HashUnset.default_effects(),
        Some(expr.span),
    );
    let boxed = ctx.box_value_as_mixed(hash, PhpType::Mixed, Some(expr.span));
    ctx.emit_void(
        Op::PropSet,
        vec![object.value, boxed.value],
        Some(Immediate::Data(data)),
        Op::PropSet.default_effects(),
        Some(expr.span),
    );
    branch_to(ctx, merge);

    ctx.builder.position_at_end(merge);
    if ctx.value_is_owning_temporary(key) {
        crate::ir_lower::ownership::release_if_owned(ctx, key, Some(expr.span));
    } else {
        crate::ir_lower::stmt::release_persisted_string_operand(ctx, key, expr.span);
    }
    if let Some(boxed) = descendant_box {
        crate::ir_lower::ownership::release_if_owned(ctx, boxed, Some(expr.span));
    }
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
        key: Box::new(super::array_builtin_args::promoted_hash_key_type(&elem_ty)),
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
    if unset_receiver_class_is_unknown(ctx, object, member)
        && unset_receiver_resolves_at_runtime(ctx, object)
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
                | UnsetPropertyAction::Fallback
        )
    ) || unset_property_receiver_is_gradual(ctx, object, property, member)
}

/// Whether the checked class of an `unset()` receiver names no class with a slot layout: nothing
/// was proved, or the proof is an interface (a property declared `Root` whose `instanceof` guard
/// was invalidated by a rewrite), which has no declared slot to clear.
fn unset_receiver_class_is_unknown(ctx: &LoweringContext<'_, '_>, object: &Expr, member: &Expr) -> bool {
    match checked_unset_receiver_class(ctx, object, member) {
        None => true,
        Some((class, _)) => {
            let class = class.trim_start_matches('\\');
            ctx.interfaces.contains_key(class) && !ctx.classes.contains_key(class)
        }
    }
}

/// Whether the receiver of an `unset()` whose class is not statically known is resolved on its
/// runtime class: a boxed value, a union, or an object typed only by an INTERFACE (a property
/// declared `Root`, rewritten between its `instanceof` guard and the unset, so the guard no longer
/// names a class). php removes the slot of whatever class the object really has.
fn unset_receiver_resolves_at_runtime(ctx: &LoweringContext<'_, '_>, object: &Expr) -> bool {
    let ty = match &object.kind {
        ExprKind::PropertyAccess { object: inner, property } => {
            property_access_expr_type_for_ir(ctx, inner, property)
                .unwrap_or_else(|| unset_operand_type(ctx, object))
        }
        _ => unset_operand_type(ctx, object),
    };
    match ty.codegen_repr() {
        PhpType::Mixed | PhpType::Union(_) => true,
        PhpType::Object(class) => ctx.interfaces.contains_key(class.trim_start_matches('\\')),
        _ => false,
    }
}

/// Returns true when `unset($object->name)` has no statically known class to ask, but the receiver
/// is a boxed value the runtime-name ladder dispatches on its class id (laravel's
/// `DatabaseUuidFailedJobProvider::all()` unsets `$record->uuid` on a closure parameter).
fn unset_property_receiver_is_gradual(
    ctx: &LoweringContext<'_, '_>,
    object: &Expr,
    property: &str,
    member: &Expr,
) -> bool {
    matches!(
        property_unset_action(ctx, object, property, member),
        Some(UnsetPropertyAction::RuntimeClass)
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
        let object = lower_unset_member_receiver(ctx, object, expr);
        lower_boxed_xml_property_unset(ctx, object, property, expr);
        return;
    }
    // An eval barrier can widen a named receiver to Mixed. The runtime-name ladder
    // still resolves its physical slot and access rights on the current object.
    if unset_receiver_class_is_unknown(ctx, object, expr)
        && unset_receiver_resolves_at_runtime(ctx, object)
    {
        // A class declaring `__unset` may be the runtime class: the entry is removed when the
        // hash holds it and the accessor answers otherwise, which the ladder alone cannot do.
        if !crate::ir_lower::class_scans::classes_with_method(ctx, "__unset").is_empty() {
            lower_hash_or_magic_unset(ctx, object, property, expr, true);
            return;
        }
        let name = Expr::new(ExprKind::StringLiteral(property.to_string()), expr.span);
        lower_unset_dynamic_property_access(ctx, object, &name, expr);
        return;
    }
    let action = property_unset_action(ctx, object, property, expr);
    match action {
        Some(UnsetPropertyAction::Magic) => {
            let object = lower_unset_member_receiver(ctx, object, expr);
            lower_magic_property_unset(ctx, object, property, expr);
        }
        Some(UnsetPropertyAction::Noop) => {
            let object = lower_unset_member_receiver(ctx, object, expr);
            // A runtime SUBCLASS can declare `__unset` where the static class does not, and php
            // calls it on such an instance instead of doing nothing. The receiver is lowered once,
            // before the guard, so php's evaluation order is unchanged either way.
            lower_guarded_magic_property_unset(ctx, object, property, expr, |_, _| {});
        }
        // Both storage shapes share `Op::PropUnset`: the backend already resolves the
        // receiver's property storage, so it picks the fixed-slot marker or the
        // dynamic-hash removal from the same instruction.
        Some(UnsetPropertyAction::ClearSlot | UnsetPropertyAction::RemoveDynamic) => {
            let object = lower_unset_member_receiver(ctx, object, expr);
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
        // A class that keeps undeclared names in a per-instance hash AND declares `__unset`: php
        // removes a name the hash holds and only asks `__unset` for one it does not. The runtime
        // name ladder cannot reach the accessor, so the presence probe decides here. A receiver
        // that is not a plain local is not evaluated twice: it goes straight to the accessor.
        Some(UnsetPropertyAction::Fallback) => {
            lower_hash_or_magic_unset(ctx, object, property, expr, false);
        }
        Some(UnsetPropertyAction::RuntimeClass) => {
            // A receiver whose class is only known at run time may be a class with `__unset`
            // beside a dynamic hash: php removes the entry when the hash holds it and asks
            // `__unset` otherwise, which the runtime-name ladder alone cannot do.
            if crate::ir_lower::class_scans::classes_with_method(ctx, "__unset").is_empty() {
                let name = Expr::new(ExprKind::StringLiteral(property.to_string()), expr.span);
                lower_unset_dynamic_property_access(ctx, object, &name, expr);
            } else {
                lower_hash_or_magic_unset(ctx, object, property, expr, true);
            }
        }
        None => {}
    }
}

/// Lowers `unset($receiver->name)` on a class that keeps undeclared names in a per-instance hash
/// AND declares `__unset`: php removes the entry the hash holds and only asks `__unset` for a
/// name it does not hold, whatever the receiver expression is.
///
/// The receiver is evaluated ONCE: a plain local is read again by each branch, any other
/// expression is held in a hidden temp the branches share. `runtime_class` is set when the class
/// is only known at run time, so the `__unset` call is dispatched on the runtime class.
fn lower_hash_or_magic_unset(
    ctx: &mut LoweringContext<'_, '_>,
    object: &Expr,
    property: &str,
    expr: &Expr,
    runtime_class: bool,
) {
    let (receiver_expr, held) = if matches!(object.kind, ExprKind::Variable(_)) {
        (object.clone(), None)
    } else {
        let receiver = lower_unset_member_receiver(ctx, object, expr);
        let ty = ctx.builder.value_php_type(receiver.value).clone();
        let temp = ctx.declare_hidden_temp(ty.clone());
        let receiver = super::nullable_method_calls::acquire_borrowed_for_hidden_temp(
            ctx, receiver, expr.span,
        );
        ctx.store_local(&temp, receiver, ty, Some(expr.span));
        (Expr::new(ExprKind::Variable(temp.clone()), object.span), Some(temp))
    };
    let object = &receiver_expr;
    let name = Expr::new(ExprKind::StringLiteral(property.to_string()), expr.span);
    let probed = super::property_access::lower_dynamic_property_fetch(
        ctx, object, &name, PropertyFetchMode::Isset, expr,
    );
    let present = super::lazy_isset::probe_value_is_set(ctx, probed, expr);
    let remove = ctx.builder.create_named_block("unset.hash_or_magic.remove", Vec::new());
    let magic = ctx.builder.create_named_block("unset.hash_or_magic.magic", Vec::new());
    let merge = ctx.builder.create_named_block("unset.hash_or_magic.merge", Vec::new());
    ctx.builder.terminate(Terminator::CondBr {
        cond: present.value,
        then_target: remove,
        then_args: Vec::new(),
        else_target: magic,
        else_args: Vec::new(),
    });
    ctx.builder.position_at_end(remove);
    // The runtime-name ladder removes a hash entry; `PropUnset` on a class with `__unset` is the
    // accessor's own route and would not.
    lower_unset_dynamic_property_access(ctx, object, &name, expr);
    branch_to(ctx, merge);
    ctx.builder.position_at_end(magic);
    if runtime_class {
        let guard = Expr::new(
            ExprKind::FunctionCall {
                name: crate::names::Name::from_parts(
                    crate::names::NameKind::FullyQualified,
                    vec!["method_exists".to_string()],
                ),
                args: vec![
                    object.clone(),
                    Expr::new(ExprKind::StringLiteral("__unset".to_string()), expr.span),
                ],
            },
            expr.span,
        );
        let call = Expr::new(
            ExprKind::MethodCall {
                object: Box::new(object.clone()),
                method: "__unset".to_string(),
                args: vec![name.clone()],
            },
            expr.span,
        );
        let guarded = Expr::new(
            ExprKind::Ternary {
                condition: Box::new(guard),
                then_expr: Box::new(call),
                else_expr: Box::new(Expr::new(ExprKind::Null, expr.span)),
            },
            expr.span,
        );
        let value = lower_expr(ctx, &guarded);
        crate::ir_lower::ownership::release_if_owned(ctx, value, Some(expr.span));
    } else {
        let receiver = lower_unset_member_receiver(ctx, object, expr);
        lower_magic_property_unset(ctx, receiver, property, expr);
    }
    branch_to(ctx, merge);
    ctx.builder.position_at_end(merge);
    super::lazy_isset::release_evaluated_once(ctx, held, expr.span);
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
    // A non-string name is cast by `coerce_runtime_property_name`, as a read's is: the key of
    // `foreach ($props as $name => $key) unset($instance->$name);` is a boxed Mixed.
    if !matches!(
        unset_operand_type(ctx, property).codegen_repr(),
        PhpType::Str | PhpType::Int | PhpType::Mixed | PhpType::Union(_)
    ) {
        return false;
    }
    if isset_object_expr_class(ctx, object).is_some() {
        return true;
    }
    // A boxed receiver and a union both reach the Mixed ladder in the backend, which unboxes,
    // keeps non-objects out and then dispatches on the runtime class id, so both are lowerable.
    // So does a receiver typed only `object`: its class is unknown, and the backend dispatches it
    // on the runtime class id like a boxed one (`function f(object $o, string $n) { unset($o->$n); }`).
    let receiver_ty = unset_operand_type(ctx, object).codegen_repr();
    // An untyped property holding the default null (`public $resource;`) reads as `null` here, yet
    // its runtime value is whatever was stored: `unset($this->resource->{$key})` dispatches on it
    // like a boxed receiver.
    let untyped_property_receiver = receiver_ty == PhpType::Void
        && matches!(
            object.kind,
            ExprKind::PropertyAccess { .. } | ExprKind::NullsafePropertyAccess { .. }
        );
    untyped_property_receiver
        || matches!(receiver_ty, PhpType::Mixed | PhpType::Union(_) | PhpType::Object(_))
}

/// Predicts unset receiver/member results while preserving narrow builtin name hints.
fn unset_operand_type(ctx: &LoweringContext<'_, '_>, expr: &Expr) -> PhpType {
    match &expr.kind {
        // `$this` of a closure written outside any class is bound at run time
        // (`Closure::bind`), so its class is whatever object that bind names.
        ExprKind::This if ctx.current_class.is_none() => PhpType::Mixed,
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
    // An object typed only by an interface has no class for the backend to read slots from: box it
    // so the runtime-name ladder dispatches on the class the value really has.
    let object = match ctx.builder.value_php_type(object.value) {
        PhpType::Object(class) if ctx.interfaces.contains_key(class.trim_start_matches('\\')) => {
            coerce_value_for_temp(ctx, object, &PhpType::Mixed, expr.span)
        }
        _ => object,
    };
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
    let Some((class_name, _)) = checked_unset_receiver_class(ctx, object, member) else {
        // A receiver class the single-class probes cannot name, whose value is boxed: the
        // literal name still dispatches through the runtime class ladder.
        return (isset_object_expr_class(ctx, object).is_none()
            && matches!(
                unset_operand_type(ctx, object).codegen_repr(),
                PhpType::Mixed | PhpType::Union(_)
            ))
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
