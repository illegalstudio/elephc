//! Purpose:
//! Selects ordinary property append storage without routing an element write through __set.
//!
//! Called from:
//! - The instance-property dimension writer after native XML selection.
//!
//! Key details:
//! - Existing dynamic entries bypass getters, including null-valued entries.
//! - Missing overloaded getters are explicitly refused rather than storing a value snapshot.
//! - Creation diagnostics precede storage selection so handler-created entries remain visible.

use super::*;

/// Returns whether `property` is an accessible, initialized and unhooked property with a
/// declared type, so reading it back has no side effect and yields what a write stored.
pub(in crate::interpreter) fn stored_typed_property(
    object: RuntimeCellHandle, property: &str, context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    if values.type_tag(object)? != EVAL_TAG_OBJECT { return Ok(false); }
    let identity = values.object_identity(object)?;
    let dynamic = context.dynamic_object_class(identity).map(|class| class.name().to_string());
    let class = match &dynamic {
        Some(class) => class.clone(), None => eval_runtime_object_class_name(object, values)?,
    };
    if let Some((owner, declared)) = eval_dynamic_property_for_access(&class, property, context) {
        if declared.property_type().is_none() || declared.is_static() || declared.has_get_hook()
            || declared.has_set_hook()
            || validate_eval_member_access(&owner, declared.visibility(), context).is_err() {
            return Ok(false);
        }
        let storage = eval_instance_property_storage_name(&owner, &declared);
        return Ok(context.dynamic_property_is_initialized(identity, &storage));
    }
    let native = if dynamic.is_some() {
        eval_dynamic_class_native_property_metadata(&class, property, context, values)?
    } else { eval_native_instance_property_metadata_for_access(&class, &class, property, context, values)? };
    let Some((owner, read, _, false)) = native else { return Ok(false); };
    if validate_eval_member_access(&owner, read, context).is_err()
        || context.native_property_type(&owner, property).is_none()
        || values.reflection_method_flags(&owner, &property_hook_get_method(property))?.is_some()
    {
        return Ok(false);
    }
    eval_with_native_bridge_scope(&owner, context, values, |values| {
        values.property_is_initialized(object, property)
    })
}

/// Reads a property that only `__get()` can provide, for a write PHP drops.
///
/// Returns an owned value, after PHP's notice when the value is not an object a write can reach
/// through. `None` leaves the property to its ordinary path: it is accessible, it exists as a
/// dynamic entry, its class has no getter, or the getter returns by reference.
pub(in crate::interpreter) fn overloaded_value(
    object: RuntimeCellHandle, property: &str, context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    if values.type_tag(object)? != EVAL_TAG_OBJECT { return Ok(None); }
    let identity = values.object_identity(object)?;
    let dynamic = context.dynamic_object_class(identity).map(|class| class.name().to_string());
    let class = match &dynamic {
        Some(class) => class.clone(), None => eval_runtime_object_class_name(object, values)?,
    };
    let mut inaccessible = false;
    if let Some((owner, declared)) = eval_dynamic_property_for_access(&class, property, context) {
        if declared.is_static() || declared.has_get_hook() || declared.has_set_hook()
            || validate_eval_member_access(&owner, declared.visibility(), context).is_ok() {
            return Ok(None);
        }
        inaccessible = true;
    } else {
        let native = if dynamic.is_some() {
            eval_dynamic_class_native_property_metadata(&class, property, context, values)?
        } else { eval_native_instance_property_metadata_for_access(&class, &class, property, context, values)? };
        if let Some((owner, read, _, is_static)) = native {
            if is_static || validate_eval_member_access(&owner, read, context).is_ok() { return Ok(None); }
            inaccessible = true;
        }
    }
    if !inaccessible && values.object_dynamic_property_exists(object, property)? { return Ok(None); }
    let current = if let Some((_, method)) = context.class_method(&class, "__get") {
        if method.returns_by_ref() { return Ok(None); }
        instance_property_access::eval_magic_property_get(object, &class, property, context, values)?
    } else {
        let native = context.class_native_parent_name(&class).unwrap_or_else(|| class.clone());
        match values.reflection_method_flags(&native, "__get")? {
            Some(flags) if flags & EVAL_REFLECTION_METHOD_FLAG_RETURNS_REFERENCE == 0 =>
                Some(eval_property_get_result(object, property, context, values)?),
            _ => None,
        }
    };
    let Some(current) = current else { return Ok(None); };
    let current = if current.is_borrowed() { values.retain(current)? } else { current };
    if values.type_tag(current)? != EVAL_TAG_OBJECT {
        let class = class.trim_start_matches('\\');
        let notice = eval_dispatch_php_error(
            &format!("Indirect modification of overloaded property {class}::${property} has no effect"),
            E_NOTICE, context, values,
        );
        if let Err(status) = notice {
            eval_release_value(context, values, current)?;
            return Err(status);
        }
    }
    Ok(Some(current))
}

/// Handles dynamic and overloaded names while leaving accessible declarations on their normal path.
pub(super) fn select(
    object: RuntimeCellHandle, property: &str, context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let Ok(identity) = values.object_identity(object) else { return Ok(None); };
    let dynamic = context.dynamic_object_class(identity).map(|class| class.name().to_string());
    let class = match &dynamic {
        Some(class) => class.clone(), None => eval_runtime_object_class_name(object, values)?,
    };
    let mut inaccessible = false;
    if let Some((owner, declared)) = eval_dynamic_property_for_access(&class, property, context) {
        if declared.is_static() || declared.has_get_hook() || declared.has_set_hook()
            || validate_eval_member_access(&owner, declared.visibility(), context).is_ok() {
            return Ok(None);
        }
        inaccessible = true;
    } else {
        let native = if dynamic.is_some() {
            eval_dynamic_class_native_property_metadata(&class, property, context, values)?
        } else { eval_native_instance_property_metadata_for_access(&class, &class, property, context, values)? };
        if let Some((owner, read, _, is_static)) = native {
            if is_static || validate_eval_member_access(&owner, read, context).is_ok() { return Ok(None); }
            inaccessible = true;
        }
    }
    if !inaccessible && values.object_dynamic_property_exists(object, property)? {
        return Ok(Some(values.property_get(object, property)?));
    }
    let native = context.class_native_parent_name(&class).unwrap_or_else(|| class.clone());
    let getter = context.class_method(&class, "__get");
    let native_flags = if getter.is_none() { values.reflection_method_flags(&native, "__get")? } else { None };
    if getter.is_some() || native_flags.is_some() {
        return eval_throw_error("Unsupported property append through an overloaded __get()", context, values);
    }
    if inaccessible { return Ok(None); }
    prepare_creation(&class, property, context, values)?;
    let current = if values.object_dynamic_property_exists(object, property)? {
        values.property_get(object, property)?
    } else { values.null()? };
    Ok(Some(current))
}

/// Checks creation before reading a possibly handler-created dynamic entry.
fn prepare_creation(
    class: &str, property: &str,
    context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let readonly = match context.class(class) {
        Some(class) => class.is_readonly_class(),
        None => elephc_builtin_contract::internal_class_forbids_dynamic_properties(class)
            || values.reflection_class_flags(class)?.is_some_and(|flags|
                flags & EVAL_REFLECTION_CLASS_FLAG_READONLY != 0),
    };
    if readonly || context.has_enum(class) || class.eq_ignore_ascii_case("Closure") {
        return eval_throw_error(&format!("Cannot create dynamic property {class}::${property}"), context, values);
    }
    if !instance_property_access::eval_class_allows_dynamic_properties(class, context) {
        eval_dispatch_php_error(&format!("Creation of dynamic property {class}::${property} is deprecated"),
            E_DEPRECATED, context, values)?;
    }
    Ok(())
}

/// Publishes a copied dynamic array directly, preserving the decision to bypass __set.
pub(super) fn write(
    object: RuntimeCellHandle, property: &str, value: RuntimeCellHandle,
    context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let identity = values.object_identity(object)?;
    let class = match context.dynamic_object_class(identity) {
        Some(class) => class.name().to_string(), None => eval_runtime_object_class_name(object, values)?,
    };
    instance_property_access::eval_write_public_dynamic_property(
        object, identity, &class, property, value, context, values,
    )
}

/// Stores the reference cell itself in a dynamic property, creating the property when missing.
///
/// PHP takes a slot for a reference without calling `__set()` or `__unset()`; a missing property
/// of a class with `__get()` has no slot to give, which is an `Error`.
pub(super) fn bind_cell(
    object: RuntimeCellHandle, property: &str, cell: RuntimeCellHandle,
    context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let identity = values.object_identity(object)?;
    let class = match context.dynamic_object_class(identity) {
        Some(class) => class.name().to_string(), None => eval_runtime_object_class_name(object, values)?,
    };
    if instance_property_access::eval_object_public_property_exists(object, property, values)? {
        // Writing over a slot that already is a reference would write through its old cell,
        // so its entry is pointed at the new one instead.
        let held = values.property_get(object, property)?;
        let shared = values.is_reference(held)?;
        if !held.is_borrowed() {
            eval_release_value(context, values, held)?;
        }
        if shared && values.property_rebind(object, property, cell)? {
            return Ok(());
        }
    } else {
        let magic = instance_property_access::eval_magic_property_get(object, &class, property, context, values)?;
        if let Some(result) = magic {
            eval_release_value(context, values, result)?;
            let class = class.trim_start_matches('\\');
            values.warning(&format!(
                "Notice: Indirect modification of overloaded property {class}::${property} has no effect\n"
            ))?;
            return eval_throw_error("Cannot assign by reference to overloaded object", context, values);
        }
        prepare_creation(&class, property, context, values)?;
    }
    write(object, property, cell, context, values)
}
