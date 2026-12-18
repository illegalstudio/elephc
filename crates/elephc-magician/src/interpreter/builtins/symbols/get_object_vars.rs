//! Purpose:
//! Eval registry entry and implementation for `get_object_vars`.
//!
//! Called from:
//! - `crate::interpreter::builtins::symbols`.
//!
//! Key details:
//! - Declared eval properties use storage-name filtering so inaccessible
//!   protected/private slots do not leak as public dynamic properties.

eval_builtin! {
    contract: "get_object_vars",
    area: Symbols,
    direct: Symbols,
    values: Symbols,
}

use super::super::super::*;
use super::super::collection_builder::{EvalArrayBuilder, with_collection_cells};
use super::super::{
    eval_object_class_metadata_name, eval_owned_runtime_string_array_to_vec,
    eval_runtime_property_access_metadata,
};
use std::collections::HashSet;

/// Dispatches direct eval calls for the `get_object_vars` symbol builtin.
pub(in crate::interpreter) fn eval_get_object_vars_declared_call(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_builtin_get_object_vars(args, context, scope, values)
}

/// Dispatches evaluated-argument calls for the `get_object_vars` symbol builtin.
pub(in crate::interpreter) fn eval_get_object_vars_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_get_object_vars_result(evaluated_args, context, values)
}

/// Evaluates `get_object_vars()` from eval expressions.
pub(in crate::interpreter) fn eval_builtin_get_object_vars(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [object] = args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    let object = eval_expr(object, context, scope, values)?;
    eval_get_object_vars_result(&[object], context, values)
}

/// Evaluates materialized `get_object_vars()` arguments.
pub(in crate::interpreter) fn eval_get_object_vars_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [object] = evaluated_args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    if values.type_tag(*object)? != EVAL_TAG_OBJECT {
        return Err(EvalStatus::RuntimeFatal);
    }
    if runtime_ops::simplexml_properties::is_native(values, *object, "")? {
        if let Some(result) = runtime_ops::object_operators::numeric_cast(
            values, *object, elephc_builtin_contract::ObjectCast::Array,
        )? { return Ok(result); }
    }
    let Ok(identity) = values.object_identity(*object) else {
        return eval_public_object_vars_result(*object, values);
    };
    let Some(class) = context.dynamic_object_class(identity) else {
        let class_name = eval_object_class_metadata_name(*object, context, values)?;
        return eval_runtime_object_vars_result(*object, &class_name, context, values);
    };
    let class_name = class.name().to_string();
    eval_dynamic_object_vars_result(*object, &class_name, context, values)
}

/// Builds `get_object_vars()` for an eval-declared object.
fn eval_dynamic_object_vars_result(
    object: RuntimeCellHandle,
    class_name: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let property_count = values.object_property_len(object)?;
    let mut result = EvalArrayBuilder::assoc(values, property_count)?;
    let mut emitted_keys = HashSet::new();
    let storage_keys = eval_declared_object_storage_names(class_name, context);
    eval_add_enum_object_vars(
        &mut result,
        object,
        class_name,
        &mut emitted_keys,
        context,
    )?;
    eval_add_declared_object_vars(
        &mut result,
        object,
        class_name,
        &mut emitted_keys,
        context,
    )?;
    eval_add_dynamic_object_vars(&mut result, object, &mut emitted_keys, &storage_keys)?;
    Ok(result.finish())
}

/// Builds `get_object_vars()` for generated/AOT objects from reflection metadata.
fn eval_runtime_object_vars_result(
    object: RuntimeCellHandle,
    class_name: &str,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let property_names = values.reflection_property_names(class_name)?;
    let declared_names = eval_owned_runtime_string_array_to_vec(property_names, values)?;
    let property_count = values.object_property_len(object)?;
    let mut result = EvalArrayBuilder::assoc(values, declared_names.len() + property_count)?;
    let mut emitted_keys = HashSet::new();
    eval_add_runtime_scope_private_object_vars(
        &mut result,
        object,
        &mut emitted_keys,
        context,
    )?;
    eval_add_runtime_declared_object_vars(
        &mut result,
        object,
        class_name,
        &declared_names,
        &mut emitted_keys,
        context,
    )?;
    eval_add_dynamic_object_vars(&mut result, object, &mut emitted_keys, &HashSet::new())?;
    Ok(result.finish())
}

/// Adds generated/AOT private properties declared by the current eval class scope.
fn eval_add_runtime_scope_private_object_vars<V: RuntimeValueOps>(
    result: &mut EvalArrayBuilder<'_, V>,
    object: RuntimeCellHandle,
    emitted_keys: &mut HashSet<String>,
    context: &ElephcEvalContext,
) -> Result<(), EvalStatus> {
    let Some(current_class) = context.current_class_scope() else {
        return Ok(());
    };
    if !result.with_values(|values| values.object_is_a(object, current_class, false))? {
        return Ok(());
    }
    let declared_names = result.with_values(|values| {
        let property_names = values.reflection_property_names(current_class)?;
        eval_owned_runtime_string_array_to_vec(property_names, values)
    })?;
    for property_name in declared_names {
        let Some((_, visibility, is_static)) =
            result.with_values(|values| eval_runtime_property_access_metadata(current_class, &property_name, values))?
        else {
            continue;
        };
        if is_static
            || visibility != EvalVisibility::Private
            || emitted_keys.contains(&property_name)
            || !result.with_values(|values| values.property_is_initialized(object, &property_name))?
        {
            continue;
        }
        emitted_keys.insert(property_name.clone());
        result.string(&property_name, |values| {
            values.property_get(object, &property_name)
        })?;
    }
    Ok(())
}

/// Adds generated/AOT declared instance properties visible from the current eval scope.
fn eval_add_runtime_declared_object_vars<V: RuntimeValueOps>(
    result: &mut EvalArrayBuilder<'_, V>,
    object: RuntimeCellHandle,
    class_name: &str,
    property_names: &[String],
    emitted_keys: &mut HashSet<String>,
    context: &ElephcEvalContext,
) -> Result<(), EvalStatus> {
    for property_name in property_names {
        let Some((declaring_class, visibility, is_static)) =
            result.with_values(|values| eval_runtime_property_access_metadata(class_name, property_name, values))?
        else {
            continue;
        };
        if is_static
            || validate_eval_member_access(&declaring_class, visibility, context).is_err()
            || emitted_keys.contains(property_name)
            || !result.with_values(|values| values.property_is_initialized(object, property_name))?
        {
            continue;
        }
        emitted_keys.insert(property_name.clone());
        result.string(property_name, |values| {
            values.property_get(object, property_name)
        })?;
    }
    Ok(())
}

/// Adds synthetic enum properties exposed by PHP enum case objects.
fn eval_add_enum_object_vars<V: RuntimeValueOps>(
    result: &mut EvalArrayBuilder<'_, V>,
    object: RuntimeCellHandle,
    class_name: &str,
    emitted_keys: &mut HashSet<String>,
    context: &mut ElephcEvalContext,
) -> Result<(), EvalStatus> {
    let Some(enum_decl) = context.enum_decl(class_name) else {
        return Ok(());
    };
    let is_backed = enum_decl.backing_type().is_some();
    eval_add_object_var(result, object, "name", emitted_keys, context)?;
    if is_backed {
        eval_add_object_var(result, object, "value", emitted_keys, context)?;
    }
    Ok(())
}

/// Adds declared instance properties visible from the current eval scope.
fn eval_add_declared_object_vars<V: RuntimeValueOps>(
    result: &mut EvalArrayBuilder<'_, V>,
    object: RuntimeCellHandle,
    class_name: &str,
    emitted_keys: &mut HashSet<String>,
    context: &mut ElephcEvalContext,
) -> Result<(), EvalStatus> {
    let identity = result.with_values(|values| values.object_identity(object))?;
    for class in context.class_chain(class_name) {
        for property in class.properties() {
            if property.is_static()
                || validate_eval_member_access(class.name(), property.visibility(), context)
                    .is_err()
                || emitted_keys.contains(property.name())
            {
                continue;
            }
            let storage_property_name = eval_instance_property_storage_name(class.name(), property);
            if !property.is_virtual()
                && !context.dynamic_property_is_initialized(identity, &storage_property_name)
            {
                continue;
            }
            eval_add_object_var(
                result,
                object,
                property.name(),
                emitted_keys,
                context,
            )?;
        }
    }
    Ok(())
}

/// Adds one visible object variable to an associative result array.
fn eval_add_object_var<V: RuntimeValueOps>(
    result: &mut EvalArrayBuilder<'_, V>,
    object: RuntimeCellHandle,
    property_name: &str,
    emitted_keys: &mut HashSet<String>,
    context: &mut ElephcEvalContext,
) -> Result<(), EvalStatus> {
    emitted_keys.insert(property_name.to_string());
    result.string(property_name, |values| {
        eval_property_get_result(object, property_name, context, values)
    })
}

/// Adds public dynamic properties that are not declared storage slots.
fn eval_add_dynamic_object_vars<V: RuntimeValueOps>(
    result: &mut EvalArrayBuilder<'_, V>,
    object: RuntimeCellHandle,
    emitted_keys: &mut HashSet<String>,
    storage_keys: &HashSet<String>,
) -> Result<(), EvalStatus> {
    let property_count = result.with_values(|values| values.object_property_len(object))?;
    for position in 0..property_count {
        let key_bytes = result.with_values(|values| {
            let key = values.object_property_iter_key(object, position)?;
            crate::runtime_hooks::owner_frames::with_consumed_runtime_cell(
                key, values, V::string_bytes, V::release,
            )
        })?;
        let key_name = String::from_utf8(key_bytes).map_err(|_| EvalStatus::RuntimeFatal)?;
        if key_name.contains('\0')
            || storage_keys.contains(&key_name)
            || !emitted_keys.insert(key_name.clone())
        {
            continue;
        }
        result.string(&key_name, |values| {
            values.property_get(object, &key_name)
        })?;
    }
    Ok(())
}

/// Returns physical storage names used by declared eval object properties.
fn eval_declared_object_storage_names(
    class_name: &str,
    context: &ElephcEvalContext,
) -> HashSet<String> {
    let mut names = HashSet::new();
    for class in context.class_chain(class_name) {
        for property in class.properties() {
            names.insert(eval_instance_property_storage_name(class.name(), property));
        }
    }
    names
}

/// Builds `get_object_vars()` for runtime objects with public bridge-visible properties.
fn eval_public_object_vars_result(
    object: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let property_count = values.object_property_len(object)?;
    let mut result = EvalArrayBuilder::assoc(values, property_count)?;
    for position in 0..property_count {
        let key_bytes = result.with_values(|values| {
            with_collection_cells(values, |values, owners| {
                let key = owners.stage(values.object_property_iter_key(object, position)?);
                values.string_bytes(key.borrowed())
            })
        })?;
        let key_name = String::from_utf8(key_bytes).map_err(|_| EvalStatus::RuntimeFatal)?;
        result.string(&key_name, |values| {
            values.property_get(object, &key_name)
        })?;
    }
    Ok(result.finish())
}

/// Returns whether an object has a public bridge-visible property by exact name.
pub(in crate::interpreter) fn eval_object_public_property_exists(
    object: RuntimeCellHandle,
    property_name: &str,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    let property_count = values.object_property_len(object)?;
    for position in 0..property_count {
        let key_bytes = with_collection_cells(values, |values, owners| {
            let key = owners.stage(values.object_property_iter_key(object, position)?);
            values.string_bytes(key.borrowed())
        })?;
        if key_bytes == property_name.as_bytes() {
            return Ok(true);
        }
    }
    Ok(false)
}
