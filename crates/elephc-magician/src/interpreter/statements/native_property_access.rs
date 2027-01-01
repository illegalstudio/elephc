//! Purpose:
//! Dispatches authorized native property reads and writes through AOT property hooks.
//!
//! Called from:
//! - Instance property access and the non-raw ReflectionProperty value APIs.
//!
//! Key details:
//! - Caller visibility is checked before entry; accessor calls use their declaring scope.
//! - Initializers and raw reflection APIs bypass these PHP-visible accessors.

use super::*;
use crate::context::EvalPropertyBinding;

/// Invokes a native class's `__set` method with eval and native recursion guards aligned.
pub(in crate::interpreter) fn eval_native_magic_property_set(
    object: RuntimeCellHandle,
    object_class: &str,
    property: &str,
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    let Some(flags) = values.reflection_method_flags(object_class, "__set")? else {
        return Ok(false);
    };
    if flags & (EVAL_REFLECTION_MEMBER_FLAG_STATIC | EVAL_REFLECTION_MEMBER_FLAG_ABSTRACT) != 0 {
        return Err(EvalStatus::RuntimeFatal);
    }
    let identity = values.object_identity(object)?;
    let owner = values
        .reflection_method_declaring_class(object_class, "__set")?
        .unwrap_or_else(|| object_class.to_string());
    let mut native_node = std::pin::pin!([0_u64; 4]);
    if !values.native_magic_set_guard_push(identity, property, native_node.as_mut().get_mut())? {
        return Ok(false);
    }
    let result = (|| {
        let name = values.string(property)?;
        let call = eval_native_method_with_evaluated_args(
            object,
            &owner,
            "__set",
            positional_args(vec![name.borrowed(), value.borrowed()]),
            context,
            values,
        );
        let call = call.and_then(|result| release_expr_result(result, context, values));
        let released = release_expr_result(name, context, values);
        call.and(released)
    })();
    let popped = values.native_magic_set_guard_pop(native_node.as_mut().get_mut());
    result.and(popped).map(|()| true)
}

/// Exports only the native slot selected by ordinary eval visibility and shadow resolution.
pub(in crate::interpreter) fn eval_native_property_reference_for_access(
    object: RuntimeCellHandle, property: &str, context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let Ok(identity) = values.object_identity(object) else { return Ok(None); };
    let metadata = if let Some(class) = context.dynamic_object_class(identity) {
        let class_name = class.name().to_string();
        // Eval-declared properties have their own storage and persistent reference targets.
        if eval_dynamic_property_for_access(&class_name, property, context).is_some() {
            return Ok(None);
        }
        eval_dynamic_class_native_property_metadata(&class_name, property, context, values)?
    } else {
        let class_name = eval_runtime_object_class_name(object, values)?;
        eval_native_instance_property_metadata_for_access(
            &class_name, &class_name, property, context, values,
        )?
    };
    let Some((owner, visibility, _, false)) = metadata else { return Ok(None); };
    if validate_eval_member_access(&owner, visibility, context).is_err() {
        return eval_throw_property_access_error(&owner, property, visibility, context, values);
    }
    let cell = eval_with_native_bridge_scope(&owner, context, values, |values| {
        values.property_reference(object, property, &owner)
    })?;
    if let Some(cell) = cell {
        record_native_property_reference(object, &owner, property, cell, context, values)?;
    }
    Ok(cell)
}

/// Remembers that the declared native property holds the reference `cell`, so every later write
/// through the reference follows the property's type.
fn record_native_property_reference(
    object: RuntimeCellHandle, owner: &str, property: &str, cell: RuntimeCellHandle,
    context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let Some(ty) = context.native_property_type(owner, property) else { return Ok(()); };
    let address = eval_with_native_bridge_scope(owner, context, values, |values| {
        values.property_reference_cell(object, property, owner)
    })?;
    let property = format!("{}::${property}", owner.trim_start_matches('\\'));
    context.bind_reference_property(cell, EvalPropertyBinding { cell: address, property, ty, order: 0 });
    Ok(())
}

/// Returns the reference cell of a declared native property for `&$object->name`.
///
/// `None` means the object's class declares no compiled property of that name. An uninitialized
/// property that accepts `null` takes it first, as PHP does.
pub(super) fn eval_native_property_reference_of(
    object: RuntimeCellHandle, property: &str, context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let identity = values.object_identity(object)?;
    let metadata = if let Some(class) = context.dynamic_object_class(identity) {
        let class_name = class.name().to_string();
        if eval_dynamic_property_for_access(&class_name, property, context).is_some() {
            return Ok(None);
        }
        eval_dynamic_class_native_property_metadata(&class_name, property, context, values)?
    } else {
        let class_name = eval_runtime_object_class_name(object, values)?;
        eval_native_instance_property_metadata_for_access(&class_name, &class_name, property, context, values)?
    };
    let Some((owner, visibility, write_visibility, false)) = metadata else { return Ok(None); };
    if validate_eval_member_access(&owner, visibility, context).is_err() {
        return eval_throw_property_access_error(&owner, property, visibility, context, values);
    }
    if let Some(class) = super::reference_places::compiled_readonly_class(object, property, context, values)? {
        return eval_throw_error(&format!("Cannot modify readonly property {class}::${property}"), context, values);
    }
    require_reference_write_access(&owner, property, write_visibility, context, values)?;
    let class = owner.trim_start_matches('\\').to_string();
    let nullable = context.native_property_type(&owner, property).is_none_or(|ty| ty.allows_null());
    let cell = eval_with_native_bridge_scope(&owner, context, values, |values| {
        if !values.property_is_initialized(object, property)? {
            if !nullable {
                return Ok(None);
            }
            let null = values.null()?;
            let stored = values.property_set(object, property, null);
            values.release(null)?;
            stored?;
        }
        values.property_reference(object, property, &owner).map(Some)
    })?;
    match cell {
        Some(Some(cell)) => {
            record_native_property_reference(object, &owner, property, cell, context, values)?;
            Ok(Some(cell))
        }
        Some(None) => Err(EvalStatus::UnsupportedConstruct),
        None => eval_throw_error(
            &format!("Cannot access uninitialized non-nullable property {class}::${property} by reference"),
            context, values,
        ),
    }
}

/// Throws PHP's `Error` for a reference to a property the current scope may read but not write.
fn require_reference_write_access(
    owner: &str, property: &str, visibility: EvalVisibility, context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    if validate_eval_member_access(owner, visibility, context).is_ok() {
        return Ok(());
    }
    let label = eval_visibility_label(visibility);
    let scope = eval_native_constructor_scope_label(context);
    let owner = owner.trim_start_matches('\\');
    eval_throw_error(
        &format!("Cannot indirectly modify {label}(set) property {owner}::${property} from {scope}"),
        context, values,
    )
}

/// Points a declared native property at the reference `cell`, as `$object->name = &$value` does.
///
/// Returns `false` when the object's class declares no property of that name, which leaves it to
/// the dynamic properties.
pub(super) fn eval_native_property_reference_bind(
    object: RuntimeCellHandle, property: &str, cell: RuntimeCellHandle,
    context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    let class_name = match context.dynamic_object_class(values.object_identity(object)?) {
        Some(class) => class.name().to_string(),
        None => eval_runtime_object_class_name(object, values)?,
    };
    let metadata = if context.dynamic_object_class(values.object_identity(object)?).is_some() {
        eval_dynamic_class_native_property_metadata(&class_name, property, context, values)?
    } else {
        eval_native_instance_property_metadata_for_access(&class_name, &class_name, property, context, values)?
    };
    let Some((owner, visibility, write_visibility, false)) = metadata else { return Ok(false); };
    if validate_eval_member_access(&owner, visibility, context).is_err() {
        return eval_throw_property_access_error(&owner, property, visibility, context, values);
    }
    if let Some(class) = super::reference_places::compiled_readonly_class(object, property, context, values)? {
        return eval_throw_error(&format!("Cannot modify readonly property {class}::${property}"), context, values);
    }
    require_reference_write_access(&owner, property, write_visibility, context, values)?;
    // The variable joins the property's type: its value converts first, as PHP does.
    let mut bound = false;
    if let Some(ty) = context.native_property_type(&owner, property) {
        let name = format!("{}::${property}", owner.trim_start_matches('\\'));
        let held = live_reference_sources(context, cell, values)?;
        require_compatible_reference(&held, &name, &ty, cell, context, values)?;
        if let Some(converted) = coerce_typed_property_value(&name, false, &ty, cell, context, values)? {
            let previous = values.reference_replace(cell, converted)?;
            eval_release_value(context, values, previous)?;
            eval_release_value(context, values, converted)?;
        }
        bound = true;
    }
    let previous = eval_with_native_bridge_scope(&owner, context, values, |values| {
        values.property_rebind_declared(object, property, &owner, cell)
    })?;
    // The cell exists only once the slot took the reference.
    if bound && previous.is_some() {
        record_native_property_reference(object, &owner, property, cell, context, values)?;
    }
    match previous {
        None => Err(EvalStatus::RuntimeFatal),
        Some(Some(previous)) => eval_release_value(context, values, previous).map(|()| true),
        Some(None) => Ok(true),
    }
}

/// Reads a native property through its getter, or its backing storage when no getter exists.
pub(in crate::interpreter) fn eval_native_property_get_authorized(
    object: RuntimeCellHandle,
    declaring_class: &str,
    property: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_native_property_get_for_container(object, declaring_class, property, false, context, values)
}

/// Allows unset container reads to skip uninitialized backing storage after getter hooks run.
pub(super) fn eval_native_property_get_for_container(
    object: RuntimeCellHandle, declaring_class: &str, property: &str, quiet: bool,
    context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if let Some(result) = eval_native_property_hook(
        object, declaring_class, property, None, context, values,
    )? {
        return Ok(result);
    }
    if native_property_is_virtual(declaring_class, property, values)? {
        return eval_throw_error(
            &format!("Cannot read write-only property {}::${property}", declaring_class.trim_start_matches('\\')),
            context, values,
        );
    }
    let initialized = eval_with_native_bridge_scope(declaring_class, context, values, |values| {
        values.property_is_initialized(object, property)
    })?;
    if !initialized && quiet { return values.null(); }
    if !initialized && context.native_property_type(declaring_class, property).is_some() {
        return eval_throw_uninitialized_property_error(
            declaring_class,
            property,
            context,
            values,
        );
    }
    eval_with_native_bridge_scope(declaring_class, context, values, |values| {
        values.property_get(object, property)
    })
}

/// Writes a native property through its setter, preserving raw storage for backed properties without one.
pub(in crate::interpreter) fn eval_native_property_set_authorized(
    object: RuntimeCellHandle,
    declaring_class: &str,
    property: &str,
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    validate_eval_native_array_property_assignment(
        declaring_class, property, value, context, values,
    )?;
    if let Some(result) = eval_native_property_hook(
        object, declaring_class, property, Some(value), context, values,
    )? {
        return release_expr_result(result, context, values);
    }
    if native_property_is_virtual(declaring_class, property, values)? {
        return eval_throw_property_hook_readonly_error(declaring_class, property, context, values);
    }
    let converted = match context.native_property_type(declaring_class, property) {
        Some(ty) => {
            let name = format!("{}::${property}", declaring_class.trim_start_matches('\\'));
            coerce_typed_property_value(&name, false, &ty, value, context, values)?
        }
        // An untyped property may still share the reference a typed one holds.
        None => super::instance_property_access::coerce_held_property_reference(
            object, Some(declaring_class), property, value, context, values,
        )?,
    };
    let stored = eval_with_native_bridge_scope(declaring_class, context, values, |values| {
        values.property_set(object, property, converted.unwrap_or(value))
    });
    let released = converted.map_or(Ok(()), |converted| eval_release_value(context, values, converted));
    stored.and(released)
}

/// Invokes only metadata-marked hook methods, keeping inherited accessor scope and receiver identity.
fn eval_native_property_hook(
    object: RuntimeCellHandle,
    property_owner: &str,
    property: &str,
    assigned: Option<RuntimeCellHandle>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let method = if assigned.is_some() {
        property_hook_set_method(property)
    } else {
        property_hook_get_method(property)
    };
    let Some(flags) = values.reflection_method_flags(property_owner, &method)? else {
        return Ok(None);
    };
    if flags & EVAL_REFLECTION_METHOD_FLAG_PROPERTY_HOOK == 0 {
        return Ok(None);
    }
    if flags & (EVAL_REFLECTION_MEMBER_FLAG_STATIC | EVAL_REFLECTION_MEMBER_FLAG_ABSTRACT) != 0 {
        return Err(EvalStatus::RuntimeFatal);
    }
    let hook_owner = values.reflection_method_declaring_class(property_owner, &method)?
        .unwrap_or_else(|| property_owner.to_string());
    let identity = values.object_identity(object)?;
    let called_class = if let Some(class) = context.dynamic_object_class(identity) {
        class.name().to_string()
    } else {
        eval_runtime_object_class_name(object, values)?
    };
    let arguments = positional_args(assigned.into_iter().map(RuntimeCellHandle::borrowed).collect());
    eval_native_method_with_evaluated_args_unchecked_bridge_scope(
        object, &hook_owner, &method, arguments, Some(&hook_owner), Some(&called_class), context, values,
    ).map(Some)
}

/// Returns whether the requested native property has no physical backing storage.
fn native_property_is_virtual(
    declaring_class: &str,
    property: &str,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    Ok(values.reflection_property_flags(declaring_class, property)?
        .is_some_and(|flags| flags & EVAL_REFLECTION_MEMBER_FLAG_VIRTUAL != 0))
}
