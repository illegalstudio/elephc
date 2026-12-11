//! Purpose:
//! Reads, writes, binds, tests, and unsets eval instance properties.
//!
//! Called from:
//! - Expression and statement dispatch for object property operations.
//!
//! Key details:
//! - Declared, dynamic, magic, hooked, and reference-backed properties share visibility checks.

use super::*;

/// Reads one object property while enforcing eval-declared member visibility.
pub(in crate::interpreter) fn eval_property_get_result(
    object: RuntimeCellHandle,
    property_name: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_property_get_result_with_ownership(object, property_name, context, values, None)
}

/// Reads a property while optionally retaining reference-backed values for a native caller.
pub(in crate::interpreter) fn eval_property_get_result_with_ownership(
    object: RuntimeCellHandle,
    property_name: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
    owned: Option<&mut Vec<RuntimeCellHandle>>,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_property_read_result(object, property_name, context, values, owned, false)
}

/// Fetches an unset container quietly while preserving visibility and direct magic getter calls.
pub(super) fn eval_unset_property_get_result(
    object: RuntimeCellHandle, property_name: &str, context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if super::property_write_receivers::is_unset_closure(object, context, values)? {
        return eval_throw_error(&format!("Cannot create dynamic property Closure::${property_name}"), context, values);
    }
    eval_property_read_result(object, property_name, context, values, None, true)
}

/// Shares ordinary and quiet container reads without using an isset guard before a getter.
pub(super) fn eval_property_read_result(
    object: RuntimeCellHandle, property_name: &str, context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps, owned: Option<&mut Vec<RuntimeCellHandle>>, quiet: bool,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if !quiet { super::super::checked_nullability::require_non_null(object, context, values)?; }
    let Ok(identity) = values.object_identity(object) else {
        return values.property_get(object, property_name);
    };
    if let Some(value) = super::super::runtime_ops::simplexml_properties::invoke(
        values, object, property_name, if quiet { elephc_builtin_contract::ObjectProperty::WriteSelect }
            else { elephc_builtin_contract::ObjectProperty::Get }, None,
    )? { return Ok(value); }
    let Some(class) = context.dynamic_object_class(identity) else {
        let class_name = eval_runtime_object_class_name(object, values)?;
        if let Some((declaring_class, visibility, _, is_static)) =
            eval_native_instance_property_metadata_for_access(
                &class_name,
                &class_name,
                property_name,
                context,
                values,
            )?
        {
            if !is_static && validate_eval_member_access(&declaring_class, visibility, context).is_err() {
                return eval_throw_property_access_error(
                    &declaring_class,
                    property_name,
                    visibility,
                    context,
                    values,
                );
            }
            if !is_static {
                return eval_native_property_get_for_container(
                    object, &declaring_class, property_name, quiet, context, values,
                );
            }
        }
        if (quiet || context.semantic_profile().contains(elephc_semantics::StrictFeature::Initialization))
            && !values.object_dynamic_property_exists(object, property_name)?
            && values.reflection_method_flags(&class_name, "__get")?.is_none()
        {
            if quiet {
                return eval_missing_unset_property(object, &class_name, property_name, context, values);
            }
            return initialization::missing_property(property_name, context, values);
        }
        return values.property_get(object, property_name);
    };
    let object_class_name = class.name().to_string();
    let mut storage_property_name = property_name.to_string();
    let mut declared_property_found = false;
    if let Some((declaring_class, property)) =
        eval_dynamic_property_for_access(&object_class_name, property_name, context)
    {
        declared_property_found = true;
        if validate_eval_member_access(&declaring_class, property.visibility(), context).is_err() {
            if let Some(result) =
                eval_magic_property_get(object, &object_class_name, property_name, context, values)?
            {
                return Ok(result);
            }
            return eval_throw_property_access_error(
                &declaring_class,
                property.name(),
                property.visibility(),
                context,
                values,
            );
        }
        storage_property_name = eval_instance_property_storage_name(&declaring_class, &property);
        if property.has_get_hook()
            && !current_eval_property_hook_is(
                &declaring_class,
                property.name(),
                &property_hook_get_method(property.name()),
                context,
            )
        {
            let (hook_class, hook_method) = context
                .class_method(
                    &declaring_class,
                    &property_hook_get_method(property.name()),
                )
                .ok_or(EvalStatus::RuntimeFatal)?;
            return eval_dynamic_method_with_values(
                &hook_class,
                &object_class_name,
                &hook_method,
                object,
                Vec::new(),
                context,
                values,
            );
        }
        if property.property_type().is_none()
            && context.semantic_profile().contains(elephc_semantics::StrictFeature::Initialization)
            && !context.dynamic_property_is_initialized(identity, &storage_property_name)
        {
            if let Some(result) = eval_magic_property_get(object, &object_class_name, property_name, context, values)? {
                return Ok(result);
            }
            if quiet { return values.null(); }
            return initialization::missing_property(property_name, context, values);
        }
        if property.property_type().is_some()
            && !context.dynamic_property_is_initialized(identity, &storage_property_name)
        {
            if quiet { return values.null(); }
            return eval_throw_uninitialized_property_error(
                &declaring_class,
                property.name(),
                context,
                values,
            );
        }
    }
    if !declared_property_found {
        if let Some((declaring_class, visibility, _, is_static)) =
            eval_dynamic_class_native_property_metadata(
                &object_class_name,
                property_name,
                context,
                values,
            )?
        {
            if !is_static {
                if validate_eval_member_access(&declaring_class, visibility, context).is_err() {
                    if let Some(result) = eval_magic_property_get(
                        object,
                        &object_class_name,
                        property_name,
                        context,
                        values,
                    )? {
                        return Ok(result);
                    }
                    return eval_throw_property_access_error(
                        &declaring_class,
                        property_name,
                        visibility,
                        context,
                        values,
                    );
                }
                return eval_native_property_get_for_container(
                    object, &declaring_class, property_name, quiet, context, values,
                );
            }
        }
    }
    if !declared_property_found
        && eval_object_public_property_exists(object, property_name, values)?
    {
        return values.property_get(object, property_name);
    }
    if !declared_property_found {
        if let Some(result) =
            eval_magic_property_get(object, &object_class_name, property_name, context, values)?
        {
            return Ok(result);
        }
        if !quiet && context.semantic_profile().contains(elephc_semantics::StrictFeature::Initialization) {
            return initialization::missing_property(property_name, context, values);
        }
    }
    if quiet && !declared_property_found {
        return eval_missing_unset_property(object, &object_class_name, property_name, context, values);
    }
    if let Some(target) = context
        .dynamic_property_alias(identity, &storage_property_name)
        .cloned()
    {
        return match owned {
                Some(owners) => eval_owned_reference_target_value(&target, context, values, owners),
                None => eval_reference_target_value(&target, context, values),
            };
    }
    eval_with_native_property_storage_scope(
        &object_class_name, &storage_property_name, context, values,
        |values| values.property_get(object, &storage_property_name),
    )
}

/// Rejects null write receivers before a native property bridge can report a runtime fatal.
pub(super) fn validate_property_write_receiver(
    object: RuntimeCellHandle, property: &str, verb: &str,
    context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    if values.type_tag(object)? == EVAL_TAG_NULL {
        return eval_throw_error(&format!("Attempt to {verb} property \"{property}\" on null"), context, values);
    }
    Ok(())
}

/// Writes one object property while enforcing eval-declared member visibility.
pub(crate) fn eval_property_set_result(
    object: RuntimeCellHandle,
    property_name: &str,
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    set_property_with_source(object, property_name, value, MemberWriteSource::Internal, context, values)
}

/// Writes an evaluated user producer without inferring a logical proof from its runtime occupant.
pub(in crate::interpreter) fn eval_sourced_property_set_result(object: RuntimeCellHandle, property: &str,
    value: RuntimeCellHandle, source: Option<&ArgumentSource>, context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    set_property_with_source(object, property, value, MemberWriteSource::Evaluated(source), context, values)
}

/// Publishes an array mutation's data schema without manufacturing an argument proof.
pub(in crate::interpreter) fn eval_array_property_set_result(object: RuntimeCellHandle, property: &str, value: RuntimeCellHandle,
    schema: Option<&elephc_generics::Type>, context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    set_property_with_source(object, property, value, MemberWriteSource::ArrayContents(schema), context, values)
}

/// Shares authorization, hook dispatch and physical publication for internal and source-aware writes.
fn set_property_with_source(object: RuntimeCellHandle, property_name: &str, value: RuntimeCellHandle,
    source: MemberWriteSource<'_>, context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    validate_property_write_receiver(object, property_name, "assign", context, values)?;
    context.invalidate_member_source_views();
    let Ok(identity) = values.object_identity(object) else {
        return values.property_set(object, property_name, value);
    };
    if let Some(result) = super::super::runtime_ops::simplexml_properties::invoke(
        values, object, property_name, elephc_builtin_contract::ObjectProperty::Set, Some(value),
    )? { return values.release(result); }
    let Some(class) = context.dynamic_object_class(identity) else {
        let class_name = eval_runtime_object_class_name(object, values)?;
        if let Some((declaring_class, visibility, write_visibility, is_static)) =
            eval_native_instance_property_metadata_for_access(
                &class_name,
                &class_name,
                property_name,
                context,
                values,
            )?
        {
            if !is_static && validate_eval_member_access(&declaring_class, visibility, context).is_ok() {
                validate_native_readonly_property_access(
                    object, identity, &declaring_class, property_name, write_visibility, context, values,
                )?;
            }
            if !is_static
                && validate_eval_member_access(&declaring_class, write_visibility, context).is_err()
            {
                if eval_object_public_property_exists(object, property_name, values)? {
                    return eval_write_public_dynamic_property(
                        object,
                        identity,
                        &class_name,
                        property_name,
                        value,
                        context,
                        values,
                    );
                }
                if eval_native_magic_property_set(
                    object,
                    &class_name,
                    property_name,
                    value,
                    context,
                    values,
                )? {
                    return Ok(());
                }
                return eval_throw_property_access_error(
                    &declaring_class,
                    property_name,
                    write_visibility,
                    context,
                    values,
                );
            }
            if !is_static {
                validate_native_readonly_property_write(
                    object,
                    identity,
                    &declaring_class,
                    property_name,
                    context,
                    values,
                )?;
                return eval_native_property_set_authorized(
                    object, &declaring_class, property_name, value, context, values,
                );
            }
        }
        if eval_object_public_property_exists(object, property_name, values)? {
            return eval_write_public_dynamic_property(
                object,
                identity,
                &class_name,
                property_name,
                value,
                context,
                values,
            );
        }
        if eval_native_magic_property_set(
            object,
            &class_name,
            property_name,
            value,
            context,
            values,
        )? {
            return Ok(());
        }
        if elephc_builtin_contract::internal_class_forbids_dynamic_properties(&class_name)
            || values.reflection_class_flags(&class_name)?
                .is_some_and(|flags| flags & EVAL_REFLECTION_CLASS_FLAG_READONLY != 0)
        {
            return eval_throw_dynamic_property_creation_error(
                &class_name,
                property_name,
                context,
                values,
            );
        }
        if !eval_object_public_property_exists(object, property_name, values)?
            && !eval_class_allows_dynamic_properties(&class_name, context)
        {
            eval_dispatch_php_error(
                &format!(
                    "Creation of dynamic property {}::${property_name} is deprecated",
                    class_name.trim_start_matches('\\')
                ),
                E_DEPRECATED,
                context,
                values,
            )?;
        }
        return values.property_set(object, property_name, value);
    };
    let object_class_name = class.name().to_string();
    if context.has_enum(&object_class_name) {
        return Err(EvalStatus::RuntimeFatal);
    }
    let class_is_readonly = class.is_readonly_class();
    let mut storage_property_name = property_name.to_string();
    let mut declared_property_found = false;
    let mut declared_type = None;
    if let Some((declaring_class, property)) =
        eval_dynamic_property_for_access(&object_class_name, property_name, context)
    {
        declared_property_found = true;
        if validate_eval_member_access(&declaring_class, property.visibility(), context).is_err() {
            if eval_object_public_property_exists(object, property_name, values)? {
                return eval_write_public_dynamic_property(
                    object,
                    identity,
                    &object_class_name,
                    property_name,
                    value,
                    context,
                    values,
                );
            }
            if eval_magic_property_set(
                object,
                &object_class_name,
                property_name,
                value,
                context,
                values,
            )? {
                return Ok(());
            }
            return eval_throw_property_access_error(
                &declaring_class,
                property.name(),
                property.visibility(),
                context,
                values,
            );
        }
        storage_property_name = eval_instance_property_storage_name(&declaring_class, &property);
        declared_type = property.property_type().cloned();
        // An initialized readonly value rejects an overwrite before implicit protected(set)
        // access is checked. An authorized clone can still consume its one rewrite later.
        if property.is_readonly()
            && context.dynamic_property_is_initialized(identity, &storage_property_name)
            && !context.clone_property_can_be_reinitialized(identity, &storage_property_name)
        {
            return eval_throw_readonly_property_modification_error(
                &declaring_class,
                property.name(),
                context,
                values,
            );
        }
        if validate_eval_property_write_access(&declaring_class, &property, context).is_err() {
            return eval_throw_property_write_access_error(
                &declaring_class,
                &property,
                context,
                values,
            );
        }
        if validate_eval_readonly_property_write(
            &declaring_class,
            &property,
            Some((identity, &storage_property_name)),
            context,
        )
        .is_err()
        {
            return eval_throw_readonly_property_modification_error(
                &declaring_class,
                property.name(),
                context,
                values,
            );
        }
        if property.requires_set_hook() && property.is_readonly() && !property.has_set_hook() {
            // The inherited abstract setter is callable but has no body or backing-slot write.
            return eval_inherited_abstract_setter_write(
                &declaring_class, property.name(), value, context, values,
            );
        }
        if !property.has_set_hook() || current_eval_property_hook_is(&declaring_class, property.name(),
            &property_hook_set_method(property.name()), context) {
            source.validate(property.property_type(), &declaring_class, &object_class_name, value, context, values)?;
        }
        if property.has_set_hook() {
            if !current_eval_property_hook_is(
                &declaring_class,
                property.name(),
                &property_hook_set_method(property.name()),
                context,
            ) {
                let (hook_class, hook_method) = context
                    .class_method(
                        &declaring_class,
                        &property_hook_set_method(property.name()),
                    )
                    .ok_or(EvalStatus::RuntimeFatal)?;
                let hook_result = eval_dynamic_method_with_values(
                    &hook_class,
                    &object_class_name,
                    &hook_method,
                    object,
                    vec![EvaluatedCallArg { source_type: source.argument(),
                        evaluation_owner: None,
                        name: None,
                        value,
                        ref_target: None,
                    }],
                    context,
                    values,
                )?;
                values.release(hook_result)?;
                return Ok(());
            }
        } else if property.has_get_hook() && property.is_virtual() {
            return eval_throw_property_hook_readonly_error(
                &declaring_class,
                property.name(),
                context,
                values,
            );
        }
        eval_validate_property_value(&declaring_class, &property, value, context, values)?;
        if context.dynamic_property_alias(identity,&storage_property_name).is_none() {
            if let Some(candidate)=coerce_property_value_candidate(&declaring_class,&property,value,context,values)? {
                return with_eval_value_lease(candidate,context,values,|candidate,context,values|
                    eval_property_set_result(object,property_name,candidate,context,values));
            }
        }
    }
    if !declared_property_found {
        if let Some((declaring_class, visibility, write_visibility, is_static)) =
            eval_dynamic_class_native_property_metadata(
                &object_class_name,
                property_name,
                context,
                values,
            )?
        {
            if !is_static {
                if validate_eval_member_access(&declaring_class, visibility, context).is_ok() {
                    validate_native_readonly_property_access(
                        object, identity, &declaring_class, property_name, write_visibility, context, values,
                    )?;
                }
                if validate_eval_member_access(&declaring_class, write_visibility, context)
                    .is_err()
                {
                    if eval_object_public_property_exists(object, property_name, values)? {
                        return eval_write_public_dynamic_property(
                            object,
                            identity,
                            &object_class_name,
                            property_name,
                            value,
                            context,
                            values,
                        );
                    }
                    if eval_magic_property_set(
                        object,
                        &object_class_name,
                        property_name,
                        value,
                        context,
                        values,
                    )? {
                        return Ok(());
                    }
                    return eval_throw_property_access_error(
                        &declaring_class,
                        property_name,
                        write_visibility,
                        context,
                        values,
                    );
                }
                validate_native_readonly_property_write(
                    object,
                    identity,
                    &declaring_class,
                    property_name,
                    context,
                    values,
                )?;
                return eval_native_property_set_authorized(
                    object, &declaring_class, property_name, value, context, values,
                );
            }
        }
    }
    let existing_public_dynamic = !declared_property_found
        && eval_object_public_property_exists(object, property_name, values)?;
    if !declared_property_found
        && !existing_public_dynamic
        && eval_magic_property_set(
            object,
            &object_class_name,
            property_name,
            value,
            context,
            values,
        )?
    {
        return Ok(());
    }
    // An internal row factory can seed dynamic keys even on a readonly instance.
    if !declared_property_found && !existing_public_dynamic && class_is_readonly {
        return eval_throw_dynamic_property_creation_error(
            &object_class_name,
            property_name,
            context,
            values,
        );
    }
    if !declared_property_found
        && !existing_public_dynamic
        && !eval_class_allows_dynamic_properties(&object_class_name, context)
    {
        eval_dispatch_php_error(
            &format!(
                "Creation of dynamic property {}::${property_name} is deprecated",
                object_class_name.trim_start_matches('\\')
            ),
            E_DEPRECATED,
            context,
            values,
        )?;
    }
    eval_validate_instance_property_array_value(identity, &storage_property_name, value, context, values)?;
    let existing = context.dynamic_property_array_type(identity, &storage_property_name).cloned();
    let origin = source.array_origin(existing.as_ref(), declared_type.as_ref(), property_name, value, context, values)?;
    if let Some(target) = context
        .dynamic_property_alias(identity, &storage_property_name)
        .cloned()
    {
        let storage = match &target {
            EvalReferenceTarget::Cell { cell } if values.is_reference(*cell)? => *cell,
            _ => value,
        };
        let handled = write_member_reference_origin(&target, value, origin.as_ref(), context, values,
            |context, values, origin, cell| {
                context.set_dynamic_property_array_type(identity, &storage_property_name, origin.clone());
                eval_note_instance_property_array_value(identity, &storage_property_name, cell, context, values)
            })?;
        if !handled {
            eval_reference_target_write(identity, &storage_property_name, target, value, context, values)?;
            if let Some(origin) = origin { context.set_dynamic_property_array_type(identity, &storage_property_name, origin); }
        }
        context.mark_dynamic_property_initialized(identity, &storage_property_name);
        eval_note_instance_property_array_value(identity, &storage_property_name, storage, context, values)?;
        return eval_with_native_property_storage_scope(
            &object_class_name, &storage_property_name, context, values,
            |values| values.property_set(object, &storage_property_name, storage),
        );
    }
    if let Some(origin) = origin { context.set_dynamic_property_array_type(identity, &storage_property_name, origin); }
    eval_note_instance_property_array_value(identity, &storage_property_name, value, context, values)?;
    eval_with_native_property_storage_scope(
        &object_class_name, &storage_property_name, context, values,
        |values| values.property_set(object, &storage_property_name, value),
    )?;
    context.mark_dynamic_property_initialized(identity, &storage_property_name);
    Ok(())
}

/// Returns whether an eval or seeded native class inherits permission for dynamic properties.
pub(super) fn eval_class_allows_dynamic_properties(class_name: &str, context: &ElephcEvalContext) -> bool {
    let mut current = class_name.trim_start_matches('\\').to_string();
    let mut visited = std::collections::HashSet::new();
    while visited.insert(current.to_ascii_lowercase()) {
        if current.eq_ignore_ascii_case("stdClass") {
            return true;
        }
        if let Some(class) = context.class(&current) {
            if eval_class_has_allow_dynamic_properties_attribute(class) {
                return true;
            }
            let Some(parent) = class.parent() else {
                return false;
            };
            current = context
                .resolve_class_name(parent)
                .unwrap_or_else(|| parent.trim_start_matches('\\').to_string());
            continue;
        }
        if eval_attributes_have_global_builtin_attribute(
            &context.native_class_attributes(&current),
            "AllowDynamicProperties",
        ) {
            return true;
        }
        let Some(parent) = context.native_class_parent(&current) else {
            return false;
        };
        current = parent.to_string();
    }
    false
}

/// Writes a public dynamic entry without resolving an inaccessible declared slot of the same name.
pub(super) fn eval_write_public_dynamic_property(
    object: RuntimeCellHandle,
    identity: u64,
    class_name: &str,
    property_name: &str,
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    eval_with_native_property_storage_scope(class_name, property_name, context, values, |values| {
        values.property_set(object, property_name, value)
    })?;
    context.mark_dynamic_property_initialized(identity, property_name);
    Ok(())
}

/// Checks native array kind and structural contents before forwarding a candidate to its setter.
pub(super) fn validate_eval_native_array_property_assignment(
    declaring_class: &str, property_name: &str, value: RuntimeCellHandle,
    context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let Some(property_type) = context.native_property_type(declaring_class, property_name) else { return Ok(()); };
    let requires_array = !property_type.allows_null() && !property_type.is_intersection()
        && !property_type.variants().is_empty() && property_type.variants().iter().all(|variant| match variant {
            EvalParameterTypeVariant::Array => true,
            EvalParameterTypeVariant::Generic(elephc_generics::Type::Apply(name, _)) => name == "array",
            _ => false,
        });
    let array = matches!(values.type_tag(value)?, EVAL_TAG_ARRAY | EVAL_TAG_ASSOC);
    if requires_array && !array {
        return eval_throw_type_error(&format!("Cannot assign value to property {}::{} of type array",
            declaring_class, property_name), context, values);
    }
    if array && context.semantic_profile().checked_property_references() {
        let declared = local_binding_origins::resolve_declared_source_type(&crate::eval_ir::generic_type(&property_type),
            Some(declaring_class), Some(declaring_class), context)?;
        if let Some(schema) = local_binding_origins::array_source_schema(&declared)
            .and_then(crate::eval_ir::array_contents_type) {
            validate_generic_local(&crate::eval_ir::parameter_type(&schema), property_name, value, context, values)?;
        }
    }
    Ok(())
}

/// Binds a writable instance property to a source reference and publishes its initialized storage.
pub(super) fn eval_property_reference_bind_result(
    object: RuntimeCellHandle,
    property_name: &str,
    source_name: &str,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    context.invalidate_member_source_views();
    let identity = values.object_identity(object)?;
    let class = context
        .dynamic_object_class(identity)
        .ok_or(EvalStatus::RuntimeFatal)?;
    let object_class_name = class.name().to_string();
    if context.has_enum(&object_class_name) {
        return Err(EvalStatus::RuntimeFatal);
    }
    let (declaring_class, property) =
        eval_dynamic_property_for_access(&object_class_name, property_name, context)
            .ok_or(EvalStatus::RuntimeFatal)?;
    validate_eval_property_write_access(&declaring_class, &property, context)?;
    if property.is_readonly() {
        return Err(EvalStatus::RuntimeFatal);
    }
    let storage_property_name = eval_instance_property_storage_name(&declaring_class, &property);
    eval_preflight_property_reference_source(&declaring_class, &property, source_name, context, scope, values)?;
    let target = eval_property_reference_target(
        identity,
        &storage_property_name,
        source_name,
        context,
        scope,
        values,
    )?;
    prepare_property_reference_admission(&declaring_class,&property,&target,context,values)?;
    let value = eval_reference_target_value(&target, context, values)?;
    with_eval_value_lease(value, context, values, |value, context, values| {
        eval_validate_property_value(&declaring_class, &property, value, context, values)?;
        eval_validate_instance_property_array_value(identity, &storage_property_name, value, context, values)?;
        context.bind_dynamic_property_alias(identity, &storage_property_name, target);
        eval_note_instance_property_array_value(identity, &storage_property_name, value, context, values)?;
        eval_with_native_property_storage_scope(
            &object_class_name, &storage_property_name, context, values,
            |values| values.property_set(object, &storage_property_name, value),
        )?;
        context.mark_dynamic_property_initialized(identity, &storage_property_name);
        Ok(())
    })
}

/// Resolves a local by-reference source into a persistent property alias target.
pub(super) fn eval_property_reference_target(
    object_identity: u64,
    storage_property_name: &str,
    source_name: &str,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<EvalReferenceTarget, EvalStatus> {
    if let Some(target) = owned_property_reference_source(source_name, context, scope, values)? {
        return Ok(target);
    }
    if let Some(target) = scope.reference_target(source_name).cloned() {
        let resolved = persistent_reference_target(target.clone())?;
        if reference_target_has_object_root(&resolved) {
            if let Some(cell) = eval_persistent_variable_reference(source_name, context, scope, values)? {
                return Ok(EvalReferenceTarget::Cell { cell });
            }
        }
        if let Some(detached) = detach_inherited_element_target(&target)? {
            return Ok(detached);
        }
        return Ok(target);
    }
    if context.current_function().is_some() {
        if !generic_local_contracts(scope, source_name, context).is_empty() {
            if let Some(cell) = eval_persistent_variable_reference(source_name, context, scope, values)? {
                return Ok(EvalReferenceTarget::Cell { cell });
            }
        }
        let cell =
            visible_scope_cell(context, scope, source_name).map_or_else(|| values.null(), Ok)?;
        return Ok(EvalReferenceTarget::Cell { cell });
    }
    let alias_name = eval_property_reference_alias_name(object_identity, storage_property_name);
    for replaced in set_reference_alias(context, scope, &alias_name, source_name, values)? {
        values.release(replaced)?;
    }
    Ok(EvalReferenceTarget::Variable {
        scope: scope as *mut ElephcEvalScope,
        name: alias_name,
    })
}

/// Builds the hidden scope variable name that backs one property reference alias.
pub(super) fn eval_property_reference_alias_name(object_identity: u64, storage_property_name: &str) -> String {
    format!("\0elephc_property_ref:{object_identity}:{storage_property_name}")
}

/// Reads the current value from a persistent reference target.
pub(in crate::interpreter) fn eval_reference_target_value(
    target: &EvalReferenceTarget,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match target {
        EvalReferenceTarget::Variable { scope, name } => {
            let Some(scope) = (unsafe { scope.as_mut() }) else {
                return Err(EvalStatus::RuntimeFatal);
            };
            visible_scope_cell(context, scope, name).map_or_else(|| values.null(), Ok)
        }
        EvalReferenceTarget::ArrayElement {
            scope,
            array_name,
            index,
        } => {
            let Some(scope) = (unsafe { scope.as_mut() }) else {
                return Err(EvalStatus::RuntimeFatal);
            };
            let array =
                visible_scope_cell(context, scope, array_name).map_or_else(|| values.null(), Ok)?;
            super::super::reference_keys::read(array, index, context, values)
        }
        EvalReferenceTarget::NestedArrayElement {
            array_target,
            index,
        } => {
            let array = eval_reference_target_value(array_target, context, values)?;
            super::super::reference_keys::read(array, index, context, values)
        }
        EvalReferenceTarget::PersistentArrayElement { array_target, key } => {
            let index = materialize_array_reference_key(key, values)?;
            let result = (|| {
                let array = eval_reference_target_value(array_target, context, values)?;
                values.array_get(array, index)
            })();
            let cleanup = values.release(index);
            match (result, cleanup) {
                (Ok(value), Ok(())) => Ok(value),
                (Err(status), _) => Err(status),
                (Ok(value), Err(status)) => {
                    let _ = release_expr_result(value, context, values);
                    Err(status)
                },
            }
        }
        EvalReferenceTarget::ObjectProperty {
            object,
            property,
            access_scope,
        } => {
            let previous_scope = context.replace_execution_scope(access_scope.clone());
            let result = eval_property_get_result(*object, property, context, values);
            context.replace_execution_scope(previous_scope);
            result
        }
        EvalReferenceTarget::StaticProperty {
            class_name,
            property,
            access_scope,
        } => {
            let previous_scope = context.replace_execution_scope(access_scope.clone());
            let result = eval_static_property_get_result(class_name, property, context, values);
            context.replace_execution_scope(previous_scope);
            result
        }
        EvalReferenceTarget::Cell { cell } => Ok(cell.borrowed()),
        EvalReferenceTarget::InvokerSlot { slot, source_tag } => {
            eval_invoker_slot_ref_target_value(*slot, *source_tag, values)
        }
    }
}

/// Writes a new value to a persistent reference target.
pub(super) fn eval_reference_target_write(
    object_identity: u64,
    storage_property_name: &str,
    target: EvalReferenceTarget,
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    if let EvalReferenceTarget::Variable { scope, name } = &target {
        let scope = unsafe { scope.as_mut() }.ok_or(EvalStatus::RuntimeFatal)?;
        return write_back_owned_variable_ref_target(scope, name, value, context, values);
    }
    if let EvalReferenceTarget::Cell { cell } = target {
        if values.is_reference(cell)? { return write_back_method_ref_target(&EvalReferenceTarget::Cell { cell }, value, context, values); }
        context.bind_dynamic_property_alias(
            object_identity,
            storage_property_name,
            EvalReferenceTarget::Cell { cell: value },
        );
        return Ok(());
    }
    write_back_method_ref_target(&target, value, context, values)
}

/// Evaluates PHP `isset($object->property)` without forcing `__get()` first.
pub(in crate::interpreter) fn eval_property_isset_result(
    object: RuntimeCellHandle,
    property_name: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    if context.semantic_profile().contains(elephc_semantics::StrictFeature::Nullability)
        && values.is_null(object)? { return Ok(false); }
    if let Some(result) = super::super::runtime_ops::simplexml_properties::invoke(
        values, object, property_name, elephc_builtin_contract::ObjectProperty::Isset, None,
    )? {
        let truthy = values.truthy(result);
        let released = values.release(result);
        return truthy.and_then(|value| released.map(|()| value));
    }
    let Ok(identity) = values.object_identity(object) else {
        if context.semantic_profile().contains(elephc_semantics::StrictFeature::Initialization)
            && values.type_tag(object)? != EVAL_TAG_OBJECT { return Ok(false); }
        let value = values.property_get(object, property_name)?;
        return eval_property_probe_value_is_set(value, context, values);
    };
    let Some(class) = context.dynamic_object_class(identity) else {
        // Native typed slots represent unset with an initialization marker.
        // Their ordinary getter deliberately rejects that state, while isset
        // must return false without attempting the read.
        if !values.property_is_initialized(object, property_name)? {
            return Ok(false);
        }
        let value = values.property_get(object, property_name)?;
        return eval_property_probe_value_is_set(value, context, values);
    };
    let object_class_name = class.name().to_string();
    if let Some((declaring_class, property)) =
        eval_dynamic_property_for_access(&object_class_name, property_name, context)
    {
        if validate_eval_member_access(&declaring_class, property.visibility(), context).is_ok() {
            let storage_property_name =
                eval_instance_property_storage_name(&declaring_class, &property);
            if property.property_type().is_none()
                && context.semantic_profile().contains(elephc_semantics::StrictFeature::Initialization)
                && !context.dynamic_property_is_initialized(identity, &storage_property_name)
            {
                return eval_magic_property_isset(object, &object_class_name, property_name, context, values)
                    .map(|result| result.unwrap_or(false));
            }
            if property.property_type().is_some()
                && !context.dynamic_property_is_initialized(identity, &storage_property_name)
            {
                return Ok(false);
            }
            let value = eval_property_get_result(object, property_name, context, values)?;
            return eval_property_probe_value_is_set(value, context, values);
        }
        return eval_magic_property_isset(
            object,
            &object_class_name,
            property_name,
            context,
            values,
        )
        .map(|result| result.unwrap_or(false));
    }
    if eval_object_public_property_exists(object, property_name, values)? {
        let value = values.property_get(object, property_name)?;
        return eval_property_probe_value_is_set(value, context, values);
    }
    if let Some((declaring_class, visibility, _, is_static)) =
        eval_dynamic_class_native_property_metadata(
            &object_class_name,
            property_name,
            context,
            values,
        )?
    {
        if !is_static {
            if validate_eval_member_access(&declaring_class, visibility, context).is_err() {
                return eval_magic_property_isset(
                    object,
                    &object_class_name,
                    property_name,
                    context,
                    values,
                )
                .map(|result| result.unwrap_or(false));
            }
            if !eval_with_native_bridge_scope(&declaring_class, context, values, |values| {
                values.property_is_initialized(object, property_name)
            })? {
                return Ok(false);
            }
            let value = eval_with_native_bridge_scope(&declaring_class, context, values, |values| {
                values.property_get(object, property_name)
            })?;
            return eval_property_probe_value_is_set(value, context, values);
        }
    }
    eval_magic_property_isset(object, &object_class_name, property_name, context, values)
        .map(|result| result.unwrap_or(false))
}

/// Retires an owned probe result while preserving borrowed property-reference cells.
fn eval_property_probe_value_is_set(
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    let is_null = values.is_null(value);
    let released = release_expr_result(value, context, values);
    is_null.and_then(|is_null| released.map(|()| !is_null))
}

/// Evaluates PHP `unset($object->property)` across eval declarations and native storage.
pub(in crate::interpreter) fn eval_property_unset_result(
    object: RuntimeCellHandle,
    property_name: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    if let Some(result) = super::super::runtime_ops::simplexml_properties::invoke(
        values, object, property_name, elephc_builtin_contract::ObjectProperty::Unset, None,
    )? { return values.release(result); }
    let Ok(identity) = values.object_identity(object) else {
        return Ok(());
    };
    let Some(class) = context.dynamic_object_class(identity) else {
        let class_name = eval_runtime_object_class_name(object, values)?;
        if !eval_native_property_unset_result(object, &class_name, property_name, context, values)? {
            eval_magic_property_unset(object, &class_name, property_name, context, values)?;
        }
        return Ok(());
    };
    let object_class_name = class.name().to_string();
    if context.has_enum(&object_class_name) {
        return Err(EvalStatus::RuntimeFatal);
    }
    if eval_native_private_property_unset_scope(&object_class_name, property_name, context, values)?.is_some() {
        return eval_native_property_unset_result(object, &object_class_name, property_name, context, values)
            .map(|_| ());
    }
    if let Some((declaring_class, property)) =
        eval_dynamic_property_for_access(&object_class_name, property_name, context)
    {
        if validate_eval_member_access(&declaring_class, property.visibility(), context).is_ok() {
            if property.has_get_hook() || property.has_set_hook() {
                return eval_throw_hooked_property_unset_error(
                    &object_class_name, property.name(), context, values,
                );
            }
            let storage_property_name =
                eval_instance_property_storage_name(&declaring_class, &property);
            if property.is_readonly()
                && context.dynamic_property_is_initialized(identity, &storage_property_name)
            {
                return eval_throw_readonly_property_unset_error(
                    &declaring_class, property.name(), context, values,
                );
            }
            if property.is_readonly() {
                eval_validate_readonly_unset_scope(
                    &declaring_class, property.name(), property.write_visibility(), context, values,
                )?;
            }
            if validate_eval_property_write_access(&declaring_class, &property, context).is_err() {
                return eval_throw_property_unset_access_error(
                    &declaring_class,
                    &property,
                    context,
                    values,
                );
            }
            context.remove_dynamic_property_alias(identity, &storage_property_name);
            context.mark_dynamic_property_uninitialized(identity, &storage_property_name);
            if eval_with_native_property_storage_scope(
                &object_class_name, &storage_property_name, context, values,
                |values| values.unset_native_typed_property(object, &storage_property_name),
            )? {
                return Ok(());
            }
            let null = values.null()?;
            let written = eval_with_native_property_storage_scope(
                &object_class_name, &storage_property_name, context, values,
                |values| values.property_set(object, &storage_property_name, null),
            );
            let released = release_expr_result(null, context, values);
            return written.and(released);
        }
        if eval_magic_property_unset(object, &object_class_name, property_name, context, values)? {
            return Ok(());
        }
        return eval_throw_property_access_error(
            &declaring_class, property.name(), property.visibility(), context, values,
        );
    }
    if eval_native_property_unset_result(object, &object_class_name, property_name, context, values)? {
        return Ok(());
    }
    if eval_object_public_property_exists(object, property_name, values)? {
        let null = values.null()?;
        let written = values.property_set(object, property_name, null);
        let released = release_expr_result(null, context, values);
        return written.and(released);
    }
    let _ = eval_magic_property_unset(object, &object_class_name, property_name, context, values)?;
    Ok(())
}

/// Dispatches an undefined or inaccessible eval property read through `__get()`.
pub(super) fn eval_magic_property_get(
    object: RuntimeCellHandle,
    object_class_name: &str,
    property_name: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let Some((declaring_class, method)) = context.class_method(object_class_name, "__get") else {
        return Ok(None);
    };
    if method.is_static() || method.is_abstract() {
        return Err(EvalStatus::RuntimeFatal);
    }
    let identity = values.object_identity(object)?;
    let guarded = context.semantic_profile().contains(elephc_semantics::StrictFeature::Initialization)
        && eval_dynamic_property_for_access(object_class_name, property_name, context).is_some_and(|(owner, member)| {
            member.property_type().is_none()
                && validate_eval_member_access(&owner, member.visibility(), context).is_ok()
                && !context.dynamic_property_is_initialized(identity, &eval_instance_property_storage_name(&owner, &member))
        });
    let mut node = std::pin::pin!([0_u64; 4]);
    if guarded && !values.native_magic_get_guard_push(identity, property_name, node.as_mut().get_mut())? {
        return initialization::missing_property(property_name, context, values);
    }
    let result = (|| {
        let property = values.string(property_name)?;
        let result = eval_dynamic_method_with_values(
            &declaring_class,
            object_class_name,
            &method,
            object,
            positional_args(vec![property.borrowed()]),
            context,
            values,
        );
        finish_magic_property_name(result, property, context, values).map(Some)
    })();
    if guarded {
        let popped = values.native_magic_get_guard_pop(node.as_mut().get_mut());
        match (result, popped) {
            (Err(status), _) => Err(status),
            (Ok(Some(value)), Err(status)) => finish_eval_argument_values(Err(status), [value], context, values).map(Some),
            (Ok(None), Err(status)) => Err(status),
            (Ok(value), Ok(())) => Ok(value),
        }
    } else { result }
}

/// Dispatches an undefined or inaccessible eval property write through `__set()`.
pub(super) fn eval_magic_property_set(
    object: RuntimeCellHandle,
    object_class_name: &str,
    property_name: &str,
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    let identity = values.object_identity(object)?;
    let Some((declaring_class, method)) = context.class_method(object_class_name, "__set") else {
        return Ok(false);
    };
    if method.is_static() || method.is_abstract() {
        return Err(EvalStatus::RuntimeFatal);
    }
    let mut native_node = std::pin::pin!([0_u64; 4]);
    if !values.native_magic_set_guard_push(
        identity,
        property_name,
        native_node.as_mut().get_mut(),
    )? {
        return Ok(false);
    }
    let result = (|| {
        let property = values.string(property_name)?;
        let result = eval_dynamic_method_with_values(
            &declaring_class,
            object_class_name,
            &method,
            object,
            positional_args(vec![property.borrowed(), value]),
            context,
            values,
        );
        let result = finish_magic_property_name(result, property, context, values)?;
        release_expr_result(result, context, values)
    })();
    let popped = values.native_magic_set_guard_pop(native_node.as_mut().get_mut());
    result.and(popped).map(|()| true)
}

/// Dispatches an undefined or inaccessible eval property probe through `__isset()`.
pub(super) fn eval_magic_property_isset(
    object: RuntimeCellHandle,
    object_class_name: &str,
    property_name: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<bool>, EvalStatus> {
    let Some((declaring_class, method)) = context.class_method(object_class_name, "__isset") else {
        return Ok(None);
    };
    if method.is_static() || method.is_abstract() {
        return Err(EvalStatus::RuntimeFatal);
    }
    let property = values.string(property_name)?;
    let result = eval_dynamic_method_with_values(
        &declaring_class,
        object_class_name,
        &method,
        object,
        positional_args(vec![property.borrowed()]),
        context,
        values,
    );
    let result = finish_magic_property_name(result, property, context, values)?;
    let truthy = values.truthy(result);
    let released = release_expr_result(result, context, values);
    truthy.and_then(|truthy| released.map(|()| Some(truthy)))
}

/// Retires a synthesized magic-property name while preserving an independently owned result.
fn finish_magic_property_name(
    result: Result<RuntimeCellHandle, EvalStatus>, property: RuntimeCellHandle,
    context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let released = release_expr_result(property, context, values);
    match (result, released) {
        (Err(status), _) => Err(status),
        (Ok(value), Err(status)) => {
            let _ = release_expr_result(value, context, values);
            Err(status)
        }
        (Ok(value), Ok(())) => Ok(value),
    }
}

/// Dispatches an undefined or inaccessible eval property unset through `__unset()`.
pub(super) fn eval_magic_property_unset(
    object: RuntimeCellHandle,
    object_class_name: &str,
    property_name: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    let identity = values.object_identity(object)?;
    let Some(_guard) = EvalPropertyUnsetGuard::enter(identity, property_name) else {
        return Ok(false);
    };
    eval_magic_property_unset_inner(object, object_class_name, property_name, context, values)
}

/// Calls an eval or native magic unsetter while its recursion guard is held by the caller.
fn eval_magic_property_unset_inner(
    object: RuntimeCellHandle,
    object_class_name: &str,
    property_name: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    let Some((declaring_class, method)) = context.class_method(object_class_name, "__unset") else {
        return eval_native_magic_property_unset(object, object_class_name, property_name, context, values);
    };
    if method.is_static() || method.is_abstract() {
        return Err(EvalStatus::RuntimeFatal);
    }
    let property = values.string(property_name)?;
    let result = eval_dynamic_method_with_values(
        &declaring_class,
        object_class_name,
        &method,
        object,
        positional_args(vec![property.borrowed()]),
        context,
        values,
    );
    let result = result.and_then(|result| release_expr_result(result, context, values));
    let released = release_expr_result(property, context, values);
    result.and(released).map(|()| true)
}

/// Returns whether the object already has a public dynamic property with this exact name.
pub(super) fn eval_object_public_property_exists(
    object: RuntimeCellHandle,
    property_name: &str,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    values.object_dynamic_property_exists(object, property_name)
}

/// Validates that an object property may be used as a by-reference method argument.
pub(in crate::interpreter) fn validate_property_ref_target(
    object: RuntimeCellHandle,
    property_name: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let Ok(identity) = values.object_identity(object) else {
        return Ok(());
    };
    let Some(class) = context.dynamic_object_class(identity) else {
        return Ok(());
    };
    let object_class_name = class.name().to_string();
    if context.has_enum(&object_class_name) {
        return Err(EvalStatus::RuntimeFatal);
    }
    if let Some((declaring_class, property)) =
        eval_dynamic_property_for_access(&object_class_name, property_name, context)
    {
        validate_eval_member_access(&declaring_class, property.visibility(), context)?;
        if property.is_readonly() {
            return Err(EvalStatus::RuntimeFatal);
        }
    }
    Ok(())
}

/// Returns true while executing the named hook accessor for one property.
pub(in crate::interpreter) fn current_eval_property_hook_is(
    declaring_class: &str,
    property_name: &str,
    hook_method: &str,
    context: &ElephcEvalContext,
) -> bool {
    let Some(current_class) = context.current_class_scope() else {
        return false;
    };
    let Some((_, method)) = context
        .current_function()
        .and_then(|function| function.rsplit_once("::"))
    else {
        return false;
    };
    let same_property_hook = method.eq_ignore_ascii_case(hook_method)
        || method.eq_ignore_ascii_case(&property_hook_get_method(property_name))
        || method.eq_ignore_ascii_case(&property_hook_set_method(property_name));
    if !same_property_hook {
        return false;
    }
    // A redeclared child property may inherit either concrete accessor independently.
    // Its backing access belongs to that accessor's lexical owner, not to the child.
    context.class_method(declaring_class, method)
        .is_some_and(|(owner, _)| same_eval_class_name(current_class, &owner))
}
