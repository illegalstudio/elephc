//! Purpose:
//! Binds and writes back method by-reference targets across runtime storage shapes.
//!
//! Called from:
//! - Eval and native method invocation after argument binding.
//!
//! Key details:
//! - Invoker slots, arrays, nested arrays, object properties, and static properties preserve aliases.
//! - Array writeback clones preserve element aliases and cursors before replacing shared storage.

use super::*;

/// Returns the calling-scope class when PHP's private-method shadowing rule
/// selects it as the dispatch scope: `$obj->m()` from class scope S calls S's
/// own private instance method `m` — never the receiver's override — when S
/// declares one and the receiver is an instance of S. The returned scope
/// string drives the native bridge's hidden private shadow slot directly.
pub(in crate::interpreter) fn eval_private_scope_shadow_bridge_scope(
    receiver_class: &str,
    method_name: &str,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<String>, EvalStatus> {
    let Some(scope_class) = context.current_class_scope() else {
        return Ok(None);
    };
    let scope_class = scope_class.to_string();
    if !same_eval_class_name(receiver_class, &scope_class)
        && !native_class_is_a(receiver_class, &scope_class, context)
    {
        return Ok(None);
    }
    let Some((declaring_class, visibility, is_static, is_abstract)) =
        eval_aot_method_dispatch_metadata(&scope_class, method_name, values)?
    else {
        return Ok(None);
    };
    if visibility == EvalVisibility::Private
        && !is_static
        && !is_abstract
        && same_eval_class_name(&declaring_class, &scope_class)
    {
        Ok(Some(declaring_class))
    } else {
        Ok(None)
    }
}

/// Binds method parameters into a fresh method scope and marks by-reference params as aliases.
pub(in crate::interpreter) fn bind_method_scope_args(
    method_scope: &mut ElephcEvalScope,
    params: &[String],
    parameter_is_by_ref: &[bool],
    bound_args: &[BoundMethodArg],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    for (position, (name, bound_arg)) in params.iter().zip(bound_args.iter()).enumerate() {
        if parameter_is_by_ref.get(position).copied().unwrap_or(false) {
            method_scope.set_reference(
                name.clone(),
                name.clone(),
                bound_arg.value,
                ScopeCellOwnership::Borrowed,
            );
            if let Some(target) = bound_arg.ref_target.clone() {
                method_scope.set_reference_target(name.clone(), target);
            }
            if bound_arg.ref_target.is_some() && values.supports_persistent_references() && !values.is_reference(bound_arg.value)? {
                let reference = values.reference_new(bound_arg.value)?;
                context.copy_array_metadata(bound_arg.value, reference);
                for old in method_scope.set_respecting_references(name.clone(), reference, ScopeCellOwnership::Owned) {
                    eval_release_value(context, values, old)?;
                }
            }
            if let Some(target) = bound_arg.ref_target.as_ref() {
                if let Some(reference) = method_scope.visible_cell(name).filter(|_| values.supports_persistent_references()) {
                    context.bind_local_reference_types(reference, &generic_reference_contracts(target, context));
                }
            }
        } else {
            let value = copy_scope_value(bound_arg.value, context, values)?;
            method_scope.set(name.clone(), value, ScopeCellOwnership::Owned);
        }
    }
    alias_duplicate_method_ref_args(method_scope, params, bound_args, context, values)
}

/// Creates local aliases when two by-reference method parameters point at the same caller variable.
pub(super) fn alias_duplicate_method_ref_args(
    method_scope: &mut ElephcEvalScope,
    params: &[String],
    bound_args: &[BoundMethodArg],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    for (position, bound_arg) in bound_args.iter().enumerate() {
        let Some(target) = bound_arg.ref_target.as_ref() else {
            continue;
        };
        let Some(param) = params.get(position) else {
            continue;
        };
        for previous_position in 0..position {
            let Some(previous_target) = bound_args[previous_position].ref_target.as_ref() else {
                continue;
            };
            if !same_method_ref_target(target, previous_target, values)? {
                continue;
            }
            if let Some(previous_param) = params.get(previous_position) {
                let replaced = method_scope.set_reference(
                    param.clone(),
                    previous_param.clone(),
                    bound_args[previous_position].value,
                    ScopeCellOwnership::Borrowed,
                );
                for old in replaced { eval_release_value(context, values, old)?; }
            }
            break;
        }
    }
    Ok(())
}

/// Returns true when two evaluated arguments target the same caller-side variable.
pub(super) fn same_method_ref_target(left: &EvalReferenceTarget, right: &EvalReferenceTarget, values: &mut impl RuntimeValueOps) -> Result<bool, EvalStatus> {
    Ok(match (left, right) {
        (EvalReferenceTarget::PersistentArrayElement { array_target, key }, other)
        | (other, EvalReferenceTarget::PersistentArrayElement { array_target, key }) => {
            same_persistent_array_ref_target(array_target, key, other, values)?
        },
        (
            EvalReferenceTarget::Variable {
                scope: left_scope,
                name: left_name,
            },
            EvalReferenceTarget::Variable {
                scope: right_scope,
                name: right_name,
            },
        ) => left_scope == right_scope && left_name == right_name,
        (
            EvalReferenceTarget::ArrayElement {
                scope: left_scope,
                array_name: left_name,
                index: left_index,
            },
            EvalReferenceTarget::ArrayElement {
                scope: right_scope,
                array_name: right_name,
                index: right_index,
            },
        ) => left_scope == right_scope && left_name == right_name && same_reference_index(*left_index, *right_index, values)?,
        (
            EvalReferenceTarget::NestedArrayElement {
                array_target: left_target,
                index: left_index,
            },
            EvalReferenceTarget::NestedArrayElement {
                array_target: right_target,
                index: right_index,
            },
        ) => same_reference_index(*left_index, *right_index, values)? && same_method_ref_target(left_target, right_target, values)?,
        (
            EvalReferenceTarget::ObjectProperty {
                object: left_object,
                property: left_property,
                access_scope: left_access_scope,
            },
            EvalReferenceTarget::ObjectProperty {
                object: right_object,
                property: right_property,
                access_scope: right_access_scope,
            },
        ) => {
            left_object == right_object
                && left_property == right_property
                && left_access_scope == right_access_scope
        }
        (
            EvalReferenceTarget::Cell { cell: left_cell },
            EvalReferenceTarget::Cell { cell: right_cell },
        ) => left_cell == right_cell,
        (
            EvalReferenceTarget::InvokerSlot {
                slot: left_slot,
                source_tag: left_source_tag,
            },
            EvalReferenceTarget::InvokerSlot {
                slot: right_slot,
                source_tag: right_source_tag,
            },
        ) => left_slot == right_slot && left_source_tag == right_source_tag,
        (
            EvalReferenceTarget::StaticProperty {
                class_name: left_class_name,
                property: left_property,
                access_scope: left_access_scope,
            },
            EvalReferenceTarget::StaticProperty {
                class_name: right_class_name,
                property: right_property,
                access_scope: right_access_scope,
            },
        ) => {
            left_class_name == right_class_name
                && left_property == right_property
                && left_access_scope == right_access_scope
        }
        _ => false,
    })
}

/// Compares value-key aliases with persistent or temporary element targets.
fn same_persistent_array_ref_target(
    parent: &EvalReferenceTarget,
    key: &EvalArrayReferenceKey,
    other: &EvalReferenceTarget,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    match other {
        EvalReferenceTarget::PersistentArrayElement { array_target, key: other_key } => {
            Ok(key == other_key && same_method_ref_target(parent, array_target, values)?)
        },
        EvalReferenceTarget::NestedArrayElement { array_target, index } => {
            Ok(eval_array_reference_key(*index, values)?.as_ref() == Some(key)
                && same_method_ref_target(parent, array_target, values)?)
        },
        EvalReferenceTarget::ArrayElement { scope, array_name, index } => {
            let array_target = EvalReferenceTarget::Variable { scope: *scope, name: array_name.clone() };
            Ok(eval_array_reference_key(*index, values)?.as_ref() == Some(key)
                && same_method_ref_target(parent, &array_target, values)?)
        },
        _ => Ok(false),
    }
}

/// Compares normalized PHP array keys instead of the identity of their temporary boxes.
fn same_reference_index(left: RuntimeCellHandle, right: RuntimeCellHandle, values: &mut impl RuntimeValueOps) -> Result<bool, EvalStatus> {
    if left == right { return Ok(true); }
    Ok(match (eval_array_reference_key(left, values)?, eval_array_reference_key(right, values)?) {
        (Some(left), Some(right)) => left == right,
        _ => false,
    })
}

/// Writes completed by-reference method parameter values back to their caller-side variables.
pub(in crate::interpreter) fn write_back_method_ref_args(
    params: &[String],
    bound_args: &[BoundMethodArg],
    method_scope: &ElephcEvalScope,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    for (position, bound_arg) in bound_args.iter().enumerate() {
        let Some(param) = params.get(position) else {
            continue;
        };
        if let Some(target) = bound_arg.ref_target.as_ref() {
            let Some(entry) = method_scope
                .entry(param)
                .filter(|entry| entry.flags().is_visible() && entry.flags().by_ref)
            else {
                continue;
            };
            write_back_method_ref_target(target, entry.cell(), context, values)?;
        }
        write_back_method_variadic_ref_args(param, bound_arg, method_scope, context, values)?;
    }
    Ok(())
}

/// Writes element-level changes from a by-reference variadic method parameter back to callers.
pub(super) fn write_back_method_variadic_ref_args(
    param: &str,
    bound_arg: &BoundMethodArg,
    method_scope: &ElephcEvalScope,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    if bound_arg.variadic_ref_targets.is_empty() {
        return Ok(());
    }
    let Some(entry) = method_scope
        .entry(param)
        .filter(|entry| entry.flags().is_visible() && entry.flags().by_ref)
    else {
        return Ok(());
    };
    if entry.cell() != bound_arg.value {
        return Ok(());
    }
    for (key, target) in &bound_arg.variadic_ref_targets {
        let value = values.array_get(entry.cell(), *key)?;
        let written = write_back_method_ref_target(target, value.borrowed(), context, values);
        let released = release_expr_result(value, context, values);
        written.and(released)?;
    }
    Ok(())
}

/// Gives a persistent variable reference its own value owner before releasing displaced storage.
pub(super) fn write_back_owned_variable_ref_target(
    scope: &mut ElephcEvalScope,
    name: &str,
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let retained = values.retain(value)?;
    let replaced = set_owned_scope_cell(context, scope, name.to_string(), retained, values)?;
    let mut result = Ok(());
    for replaced in replaced {
        let released = eval_release_value(context, values, replaced);
        if result.is_ok() { result = released; }
    }
    result
}

/// Stores one by-reference result in the original caller-side target.
pub(in crate::interpreter) fn write_back_method_ref_target(
    target: &EvalReferenceTarget,
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    match target {
        EvalReferenceTarget::Variable { scope, name } => {
            let Some(scope) = (unsafe { scope.as_mut() }) else {
                return Err(EvalStatus::RuntimeFatal);
            };
            if visible_scope_cell(context, scope, name) == Some(value) {
                mark_scope_binding_changed(context, scope, name)?;
                return Ok(());
            }
            // A compiled callee wrote through a reference a typed property may share.
            let converted = coerce_declared_scalar_local_contracts(
                scope, name, value, false, context, values,
            )?;
            let value = match converted {
                Some(converted) => converted,
                None => values.retain(value)?,
            };
            for replaced in set_scope_cell(
                context,
                scope,
                name.clone(),
                value,
                ScopeCellOwnership::Owned,
                values,
            )? {
                values.release(replaced)?;
            }
            Ok(())
        }
        EvalReferenceTarget::ArrayElement {
            scope,
            array_name,
            index,
        } => {
            let Some(scope) = (unsafe { scope.as_mut() }) else {
                return Err(EvalStatus::RuntimeFatal);
            };
            write_back_method_array_element_ref_target(
                scope, array_name, *index, value, context, values,
            )
        }
        EvalReferenceTarget::NestedArrayElement {
            array_target,
            index,
        } => write_back_method_nested_array_element_ref_target(
            array_target,
            *index,
            value,
            context,
            values,
        ),
        EvalReferenceTarget::PersistentArrayElement { array_target, key } => {
            let index = materialize_array_reference_key(key, values)?;
            with_eval_value_lease(index, context, values, |index, context, values| {
                write_back_method_nested_array_element_ref_target(array_target, index, value, context, values)
            })
        },
        EvalReferenceTarget::ObjectProperty {
            object,
            property,
            access_scope,
        } => write_back_method_object_property_ref_target(
            *object,
            property,
            access_scope.clone(),
            value,
            context,
            values,
        ),
        EvalReferenceTarget::StaticProperty {
            class_name,
            property,
            access_scope,
        } => write_back_method_static_property_ref_target(
            class_name,
            property,
            access_scope.clone(),
            value,
            context,
            values,
        ),
        EvalReferenceTarget::Cell { cell } => {
            for declared in context.local_reference_types(*cell) { validate_generic_local(&declared, "reference", value, context, values)?; }
            let sources = live_reference_sources(context, *cell, values)?;
            if let Some(converted) = coerce_reference_sources(&sources, value, context, values)? {
                let previous = values.reference_replace(*cell, converted)?;
                eval_release_value(context, values, previous)?;
                publish_reference_to_compiled_statics(*cell, context, values)?;
                return eval_release_value(context, values, converted);
            }
            if *cell != value && values.is_reference(*cell)? {
                let previous = values.reference_replace(*cell, value)?;
                context.copy_array_metadata(value, *cell);
                eval_release_value(context, values, previous)?;
                publish_reference_to_compiled_statics(*cell, context, values)?;
            }
            Ok(())
        },
        EvalReferenceTarget::InvokerSlot { slot, source_tag } => {
            write_back_invoker_slot_ref_target(*slot, *source_tag, value, values)
        }
    }
}

/// Reads a value from a native descriptor-invoker by-reference slot.
pub(in crate::interpreter) fn eval_invoker_slot_ref_target_value(
    slot: usize,
    source_tag: u64,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match source_tag {
        EVAL_INVOKER_TAGGED_SCALAR_SOURCE => {
            let words = unsafe { *(slot as *const [u64; 2]) };
            match words[1] {
                EVAL_TAG_INT => values.raw_word_value(EVAL_TAG_INT, words[0]),
                EVAL_TAG_NULL => values.null(),
                _ => Err(EvalStatus::RuntimeFatal),
            }
        }
        EVAL_TAG_INT | EVAL_TAG_FLOAT | EVAL_TAG_BOOL | EVAL_TAG_RESOURCE => {
            let word = unsafe { *(slot as *const u64) };
            values.raw_word_value(source_tag, word)
        }
        EVAL_TAG_STRING => {
            let words = unsafe { *(slot as *const [u64; 2]) };
            values.raw_string_value(words[0], words[1])
        }
        EVAL_TAG_ARRAY | EVAL_TAG_ASSOC | EVAL_TAG_OBJECT | EVAL_TAG_CALLABLE => {
            let word = unsafe { *(slot as *const u64) };
            values.raw_word_value(source_tag, word)
        }
        EVAL_TAG_MIXED => {
            let value = RuntimeCellHandle::from_raw(unsafe {
                *(slot as *const *mut crate::value::RuntimeCell)
            });
            values.retain(value)
        }
        _ => Err(EvalStatus::RuntimeFatal),
    }
}

/// Writes a value back into a native descriptor-invoker by-reference slot.
pub(in crate::interpreter) fn write_back_invoker_slot_ref_target(
    slot: usize,
    source_tag: u64,
    value: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    match source_tag {
        EVAL_INVOKER_TAGGED_SCALAR_SOURCE => {
            let tag = values.type_tag(value)?;
            if !matches!(tag, EVAL_TAG_INT | EVAL_TAG_NULL) { return Err(EvalStatus::RuntimeFatal); }
            let word = values.raw_value_word(value)?;
            unsafe { *(slot as *mut [u64; 2]) = [word, tag]; }
            Ok(())
        }
        EVAL_TAG_INT | EVAL_TAG_FLOAT | EVAL_TAG_BOOL | EVAL_TAG_RESOURCE => {
            let word = values.raw_value_word(value)?;
            unsafe {
                *(slot as *mut u64) = word;
            }
            Ok(())
        }
        EVAL_TAG_STRING => write_back_invoker_string_slot(slot, value, values),
        EVAL_TAG_ARRAY | EVAL_TAG_ASSOC | EVAL_TAG_OBJECT | EVAL_TAG_CALLABLE => {
            write_back_invoker_heap_slot(slot, source_tag, value, values)
        }
        EVAL_TAG_MIXED => {
            let current = RuntimeCellHandle::from_raw(unsafe {
                *(slot as *const *mut crate::value::RuntimeCell)
            });
            if values.is_reference(current)? {
                let previous = values.reference_replace(current, value)?;
                return values.release(previous);
            }
            let retained = values.retain(value)?;
            let replaced = unsafe {
                let slot = slot as *mut *mut crate::value::RuntimeCell;
                let replaced = RuntimeCellHandle::from_raw(*slot);
                *slot = retained.as_ptr();
                replaced
            };
            values.release(replaced)
        }
        _ => Err(EvalStatus::RuntimeFatal),
    }
}

/// Writes a boxed string value back into a native descriptor-invoker string slot.
pub(super) fn write_back_invoker_string_slot(
    slot: usize,
    value: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    if values.type_tag(value)? != EVAL_TAG_STRING {
        return Err(EvalStatus::RuntimeFatal);
    }
    let ptr = values.raw_value_word(value)?;
    let len = values.raw_value_high_word(value)?;
    let retained = values.retain_raw_string_words(ptr, len)?;
    let replaced = unsafe {
        let slot = slot as *mut [u64; 2];
        let replaced = *slot;
        *slot = [retained.0, retained.1];
        replaced
    };
    values.release_raw_string_words(replaced[0], replaced[1])
}

/// Writes a boxed heap value back into a native descriptor-invoker raw heap slot.
pub(super) fn write_back_invoker_heap_slot(
    slot: usize,
    source_tag: u64,
    value: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    if values.type_tag(value)? != source_tag {
        return Err(EvalStatus::RuntimeFatal);
    }
    let word = values.raw_value_word(value)?;
    let retained = values.retain_raw_heap_word(word)?;
    let replaced = unsafe {
        let slot = slot as *mut u64;
        let replaced = *slot;
        *slot = retained;
        replaced
    };
    values.release_raw_heap_word(replaced)
}

/// Stores one by-reference method result in a caller-side array element.
/// Preserves the receiver's array metadata before writing the clone back to shared storage.
pub(super) fn write_back_method_array_element_ref_target(
    scope: &mut ElephcEvalScope,
    array_name: &str,
    index: RuntimeCellHandle,
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let mut ownership = ScopeCellOwnership::Owned;
    if let Some(current) = visible_scope_cell(context, scope, array_name) {
        for declared in generic_local_contracts(scope, array_name, context) {
            validate_generic_local_element(Some(&declared), current, index, value, context, values)?;
        }
    }
    let array = if let Some(existing) =
        scope_entry(context, scope, array_name).filter(|entry| entry.flags().is_visible())
    {
        if values.is_array_like(existing.cell())? {
            ownership = existing.flags().ownership;
            let array = values.array_clone_shallow(existing.cell())?;
            context.copy_array_metadata(existing.cell(), array);
            array
        } else {
            eval_new_array_for_index(index, values)?
        }
    } else {
        eval_new_array_for_index(index, values)?
    };
    let converted = match coerce_referenced_element_value(array, index, value, context, values) {
        Ok(converted) => converted,
        Err(status) => {
            eval_release_value(context, values, array)?;
            return Err(status);
        }
    };
    let array = values.array_set(array, index, converted.unwrap_or(value))?;
    if let Some(converted) = converted { eval_release_value(context, values, converted)?; }
    for replaced in set_scope_cell(context, scope, array_name.to_string(), array, ownership, values)? {
        values.release(replaced)?;
    }
    Ok(())
}

/// Stores one by-reference method result in an element of a nested caller-side array target.
/// Copies the live receiver's metadata before replacing a nested persistent reference.
pub(super) fn write_back_method_nested_array_element_ref_target(
    array_target: &EvalReferenceTarget,
    index: RuntimeCellHandle,
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let current = eval_reference_target_value(array_target, context, values)?;
    with_eval_value_lease(current, context, values, |current, context, values| {
        let array = if values.is_array_like(current)? {
            let array = values.array_clone_shallow(current)?;
            context.copy_array_metadata(current, array);
            array
        } else {
            eval_new_array_for_index(index, values)?
        };
        with_eval_value_lease(array, context, values, |array, context, values| {
            let converted = coerce_referenced_element_value(array, index, value, context, values)?;
            let array = values.array_set(array, index, converted.unwrap_or(value))?;
            if let Some(converted) = converted { eval_release_value(context, values, converted)?; }
            write_back_method_ref_target(array_target, array, context, values)
        })
    })
}

/// Stores one by-reference method result in a caller-side object property.
pub(super) fn write_back_method_object_property_ref_target(
    object: RuntimeCellHandle,
    property: &str,
    access_scope: ElephcEvalExecutionScope,
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let previous_scope = context.replace_execution_scope(access_scope);
    let result = (|| {
        if values.supports_persistent_references() && values.is_reference(value)?
            && values.reference_is_shared(value)?
            && super::property_reference_owners::bind_escaped_cell(object, property, value, context, values)?
        {
            return Ok(());
        }
        let converted = coerce_referenced_property_value(object, property, value, context, values)?;
        let written =
            eval_property_set_result(object, property, converted.unwrap_or(value), context, values);
        if let Some(converted) = converted {
            eval_release_value(context, values, converted)?;
        }
        written
    })();
    context.replace_execution_scope(previous_scope);
    result
}

/// Converts a by-reference result for a typed property, so a refused value raises the `TypeError`
/// PHP words for a write through a reference. `None` leaves the value to the plain write.
fn coerce_referenced_property_value(
    object: RuntimeCellHandle,
    property: &str,
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let Ok(identity) = values.object_identity(object) else { return Ok(None); };
    let class = context.dynamic_object_class(identity).map(|class| class.name().to_string());
    if let Some(class) = &class {
        if let Some((declaring_class, property)) =
            eval_dynamic_property_for_access(class, property, context)
        {
            if property.has_get_hook() || property.has_set_hook() { return Ok(None); }
            let contract = typed_property_contract(&declaring_class, &property);
            return coerce_by_reference_contract(contract, value, context, values);
        }
    }
    let metadata = match &class {
        Some(class) => eval_dynamic_class_native_property_metadata(class, property, context, values)?,
        None => {
            let class = eval_runtime_object_class_name(object, values)?;
            eval_native_instance_property_metadata_for_access(&class, &class, property, context, values)?
        }
    };
    let Some((owner, _, _, false)) = metadata else { return Ok(None); };
    // A hooked property is written through its setter, which has the plain assignment wording.
    for method in [property_hook_get_method(property), property_hook_set_method(property)] {
        if values.reflection_method_flags(&owner, &method)?
            .is_some_and(|flags| flags & EVAL_REFLECTION_METHOD_FLAG_PROPERTY_HOOK != 0)
        {
            return Ok(None);
        }
    }
    coerce_by_reference_contract(native_property_contract(&owner, property, context), value, context, values)
}

/// Returns the label and declared type of a typed property of a compiled class.
fn native_property_contract(
    owner: &str, property: &str, context: &ElephcEvalContext,
) -> Option<(String, EvalParameterType)> {
    let ty = context.native_property_type(owner, property)?;
    Some((format!("{}::${property}", owner.trim_start_matches('\\')), ty))
}

/// Converts a by-reference result for the static property a call was given, like
/// `coerce_referenced_property_value`.
fn coerce_referenced_static_value(
    class_name: &str, property: &str, value: RuntimeCellHandle,
    context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let class_name = resolve_eval_static_member_class_name(class_name, context)?;
    let contract = if let Some((declaring, property)) = context.class_property(&class_name, property) {
        typed_property_contract(&declaring, &property)
    } else {
        let parent = context.class_native_parent_name(&class_name).unwrap_or(class_name);
        match eval_reflection_aot_static_property_access_metadata(&parent, property, context, values)? {
            Some((owner, _, _, true)) => native_property_contract(&owner, property, context),
            _ => None,
        }
    };
    coerce_by_reference_contract(contract, value, context, values)
}

/// Applies a property's declared type to a value written through a reference to it.
fn coerce_by_reference_contract(
    contract: Option<(String, EvalParameterType)>, value: RuntimeCellHandle,
    context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let Some((name, ty)) = contract else { return Ok(None); };
    in_property_scope(&name, context, |context| {
        coerce_typed_property_value(&name, true, &ty, value, context, values)
    })
}

/// Stores one by-reference method result in a caller-side static property.
pub(super) fn write_back_method_static_property_ref_target(
    class_name: &str,
    property: &str,
    access_scope: ElephcEvalExecutionScope,
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let previous_scope = context.replace_execution_scope(access_scope);
    let result = coerce_referenced_static_value(class_name, property, value, context, values)
        .and_then(|converted| {
            let written = eval_static_property_set_result(
                class_name, property, converted.map_or(value, RuntimeCellHandle::borrowed), context, values,
            );
            let released = converted.map_or(Ok(()), |converted| eval_release_value(context, values, converted));
            written.and(released)
        });
    context.replace_execution_scope(previous_scope);
    result
}

/// Creates an indexed or associative array according to the first write key.
pub(super) fn eval_new_array_for_index(
    index: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if values.type_tag(index)? == EVAL_TAG_STRING {
        values.assoc_new(1)
    } else {
        values.array_new(1)
    }
}
