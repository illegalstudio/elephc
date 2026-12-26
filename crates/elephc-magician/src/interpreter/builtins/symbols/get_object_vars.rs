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
use super::super::collection_builder::EvalArrayBuilder;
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

/// Selects which property values a listing reads; the other entries hold null.
///
/// `foreach` lists an object at every step, and reading a property can run its get hook.
#[derive(Clone, Copy)]
pub(in crate::interpreter) enum ObjectVarsRead<'a> {
    All,
    Names,
    Only(&'a [u8]),
}

impl ObjectVarsRead<'_> {
    /// Reports whether the named property's value is read.
    fn wants(self, name: &[u8]) -> bool {
        match self {
            Self::All => true,
            Self::Names => false,
            Self::Only(only) => only == name,
        }
    }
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
    eval_object_vars_listing(*object, ObjectVarsRead::All, context, values)
}

/// Lists the properties of an object visible from here, reading the values `read` selects.
pub(in crate::interpreter) fn eval_object_vars_listing(
    object: RuntimeCellHandle,
    read: ObjectVarsRead<'_>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let object = &object;
    if values.type_tag(*object)? != EVAL_TAG_OBJECT {
        return Err(EvalStatus::RuntimeFatal);
    }
    if runtime_ops::simplexml_properties::is_native(values, *object, "")? {
        if let Some(result) = runtime_ops::object_operators::numeric_cast(
            values, *object, elephc_builtin_contract::ObjectCast::Array,
        )? { return Ok(result); }
    }
    let Ok(identity) = values.object_identity(*object) else {
        return eval_public_object_vars_result(*object, read, values);
    };
    let Some(class) = context.dynamic_object_class(identity) else {
        let class_name = eval_object_class_metadata_name(*object, context, values)?;
        return eval_runtime_object_vars_result(*object, &class_name, read, context, values);
    };
    let class_name = class.name().to_string();
    eval_dynamic_object_vars_result(*object, &class_name, read, context, values)
}

/// Builds `get_object_vars()` for an eval-declared object.
fn eval_dynamic_object_vars_result(
    object: RuntimeCellHandle,
    class_name: &str,
    read: ObjectVarsRead<'_>,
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
        read,
        context,
    )?;
    eval_add_declared_object_vars(
        &mut result,
        object,
        class_name,
        &mut emitted_keys,
        read,
        context,
    )?;
    eval_add_dynamic_object_vars(&mut result, object, &mut emitted_keys, &storage_keys, read)?;
    Ok(result.finish())
}

/// Builds `get_object_vars()` for generated/AOT objects from reflection metadata.
fn eval_runtime_object_vars_result(
    object: RuntimeCellHandle,
    class_name: &str,
    read: ObjectVarsRead<'_>,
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
        read,
        context,
    )?;
    eval_add_runtime_declared_object_vars(
        &mut result,
        object,
        class_name,
        &declared_names,
        &mut emitted_keys,
        read,
        context,
    )?;
    eval_add_dynamic_object_vars(&mut result, object, &mut emitted_keys, &HashSet::new(), read)?;
    Ok(result.finish())
}

/// Adds generated/AOT private properties declared by the current eval class scope.
fn eval_add_runtime_scope_private_object_vars<V: RuntimeValueOps>(
    result: &mut EvalArrayBuilder<'_, V>,
    object: RuntimeCellHandle,
    emitted_keys: &mut HashSet<String>,
    read: ObjectVarsRead<'_>,
    context: &ElephcEvalContext,
) -> Result<(), EvalStatus> {
    let Some(current_class) = context.current_class_scope() else {
        return Ok(());
    };
    if !result.values().object_is_a(object, current_class, false)? {
        return Ok(());
    }
    let property_names = result.values().reflection_property_names(current_class)?;
    let declared_names =
        eval_owned_runtime_string_array_to_vec(property_names, result.values())?;
    for property_name in declared_names {
        let Some((_, visibility, is_static)) =
            eval_runtime_property_access_metadata(
                current_class,
                &property_name,
                result.values(),
            )?
        else {
            continue;
        };
        if is_static
            || visibility != EvalVisibility::Private
            || emitted_keys.contains(&property_name)
            || !result
                .values()
                .property_is_initialized(object, &property_name)?
        {
            continue;
        }
        emitted_keys.insert(property_name.clone());
        result.string(&property_name, |values| {
            if !read.wants(property_name.as_bytes()) {
                return values.null();
            }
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
    read: ObjectVarsRead<'_>,
    context: &ElephcEvalContext,
) -> Result<(), EvalStatus> {
    for property_name in property_names {
        let Some((declaring_class, visibility, is_static)) =
            eval_runtime_property_access_metadata(class_name, property_name, result.values())?
        else {
            continue;
        };
        if is_static
            || validate_eval_member_access(&declaring_class, visibility, context).is_err()
            || emitted_keys.contains(property_name)
            || !result.values().property_is_initialized(object, property_name)?
        {
            continue;
        }
        emitted_keys.insert(property_name.clone());
        result.string(property_name, |values| {
            if !read.wants(property_name.as_bytes()) {
                return values.null();
            }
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
    read: ObjectVarsRead<'_>,
    context: &mut ElephcEvalContext,
) -> Result<(), EvalStatus> {
    let Some(enum_decl) = context.enum_decl(class_name) else {
        return Ok(());
    };
    let is_backed = enum_decl.backing_type().is_some();
    eval_add_object_var(result, object, "name", emitted_keys, read, context)?;
    if is_backed {
        eval_add_object_var(result, object, "value", emitted_keys, read, context)?;
    }
    Ok(())
}

/// Adds declared instance properties visible from the current eval scope.
fn eval_add_declared_object_vars<V: RuntimeValueOps>(
    result: &mut EvalArrayBuilder<'_, V>,
    object: RuntimeCellHandle,
    class_name: &str,
    emitted_keys: &mut HashSet<String>,
    read: ObjectVarsRead<'_>,
    context: &mut ElephcEvalContext,
) -> Result<(), EvalStatus> {
    let identity = result.values().object_identity(object)?;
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
                read,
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
    read: ObjectVarsRead<'_>,
    context: &mut ElephcEvalContext,
) -> Result<(), EvalStatus> {
    emitted_keys.insert(property_name.to_string());
    // The entry consumes its value, and a plain read of a referenced property only borrows.
    let mut owners = Vec::new();
    let inserted = result.string(property_name, |values| {
        if !read.wants(property_name.as_bytes()) {
            return values.null();
        }
        eval_property_get_result_with_ownership(object, property_name, context, values, Some(&mut owners))
    });
    let mut released = Ok(());
    for owner in owners {
        released = released.and(eval_release_value(context, result.values(), owner));
    }
    inserted.and(released)
}

/// Adds public dynamic properties that are not declared storage slots.
fn eval_add_dynamic_object_vars<V: RuntimeValueOps>(
    result: &mut EvalArrayBuilder<'_, V>,
    object: RuntimeCellHandle,
    emitted_keys: &mut HashSet<String>,
    storage_keys: &HashSet<String>,
    read: ObjectVarsRead<'_>,
) -> Result<(), EvalStatus> {
    let property_count = result.values().object_property_len(object)?;
    for position in 0..property_count {
        let key = result
            .values()
            .object_property_iter_key(object, position)?;
        let key_bytes = result.values().string_bytes(key);
        result.values().release(key)?;
        let key_bytes = key_bytes?;
        // Declared and storage names are text, so only a textual name can collide with one.
        if let Ok(key_name) = std::str::from_utf8(&key_bytes) {
            if key_name.contains('\0')
                || storage_keys.contains(key_name)
                || !emitted_keys.insert(key_name.to_string())
            {
                continue;
            }
        } else if key_bytes.contains(&0) {
            continue;
        }
        result.bytes_key(&key_bytes, |values| {
            if !read.wants(&key_bytes) {
                return values.null();
            }
            values.property_get_bytes(object, &key_bytes)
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
    read: ObjectVarsRead<'_>,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let property_count = values.object_property_len(object)?;
    let mut result = EvalArrayBuilder::assoc(values, property_count)?;
    for position in 0..property_count {
        let key = result
            .values()
            .object_property_iter_key(object, position)?;
        let key_bytes = result.values().string_bytes(key);
        result.values().release(key)?;
        let key_bytes = key_bytes?;
        result.bytes_key(&key_bytes, |values| {
            if !read.wants(&key_bytes) {
                return values.null();
            }
            values.property_get_bytes(object, &key_bytes)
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
        let key = values.object_property_iter_key(object, position)?;
        let key_bytes = values.string_bytes(key);
        values.release(key)?;
        if key_bytes? == property_name.as_bytes() {
            return Ok(true);
        }
    }
    Ok(false)
}
