//! Purpose:
//! Executes increment, unset, append, and indexed array mutation statements.
//!
//! Called from:
//! - `crate::interpreter::statements::execute_stmt()`.
//!
//! Key details:
//! - Object ArrayAccess and plain runtime arrays preserve reference and release semantics.

use super::*;

/// Applies member increment/decrement to a runtime value using PHP numeric semantics.
///
/// A null decrement and any bool step leave the value unchanged with PHP 8's warning. A
/// non-numeric string steps with PHP's string rules (`eval_string_step`); a numeric one
/// steps numerically (`"9"++` is `int(10)`).
pub(in crate::interpreter) fn eval_inc_dec_value(
    current: RuntimeCellHandle,
    increment: bool,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if !increment && values.is_null(current)? {
        values.warning(
            "Warning: Decrement on type null has no effect, this will change in the next major version of PHP\n",
        )?;
        return values.retain(current);
    }
    if values.type_tag(current)? == EVAL_TAG_BOOL {
        let step = if increment { "Increment" } else { "Decrement" };
        values.warning(&format!(
            "Warning: {step} on type bool has no effect, this will change in the next major version of PHP\n"
        ))?;
        return values.retain(current);
    }
    if values.type_tag(current)? == EVAL_TAG_STRING {
        let bytes = values.string_bytes(current)?;
        if crate::interpreter::numeric_text_float(&bytes).is_none() {
            return eval_string_step(current, &bytes, increment, values);
        }
    }
    let one = values.int(1)?;
    let result = if increment {
        values.add(current, one)
    } else {
        values.sub(current, one)
    };
    let released = values.release(one);
    match (result, released) {
        (Err(status), _) => Err(status),
        (Ok(value), Err(status)) => {
            let _ = values.release(value);
            Err(status)
        }
        (Ok(value), Ok(())) => Ok(value),
    }
}

/// Steps a non-numeric string like php-src's `increment_string`, as the compiled runtime's
/// `__rt_str_inc_dec` does: `++` carries perl-style (`"az"` to `"ba"`, `"Zz"` to `"AAa"`) and
/// stops at the first non-alphanumeric byte, `""++` is `"1"`, `""--` is `int(-1)`, and `--`
/// leaves any other string unchanged.
fn eval_string_step(
    current: RuntimeCellHandle,
    bytes: &[u8],
    increment: bool,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match (increment, bytes.is_empty()) {
        (true, true) => values.string("1"),
        (false, true) => values.int(-1),
        (false, false) => values.retain(current),
        (true, false) => values.string_bytes_value(&alphanumeric_increment(bytes)),
    }
}

/// Returns PHP's perl-style increment of a non-empty string.
fn alphanumeric_increment(bytes: &[u8]) -> Vec<u8> {
    let mut out = bytes.to_vec();
    for index in (0..out.len()).rev() {
        let (wrapped, prefix) = match out[index] {
            b'z' => (b'a', b'a'),
            b'Z' => (b'A', b'A'),
            b'9' => (b'0', b'1'),
            b'a'..=b'y' | b'A'..=b'Y' | b'0'..=b'8' => {
                out[index] += 1;
                return out;
            }
            _ => return out,
        };
        out[index] = wrapped;
        if index == 0 {
            out.insert(0, prefix);
        }
    }
    out
}

/// Reads the property after the evaluated RHS and balances every compound-assignment operand.
pub(super) fn eval_property_compound_assign_result(
    object: RuntimeCellHandle,
    property: &str,
    op: EvalBinOp,
    right: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let result = eval_property_compound_assign_value(object, property, op, right, context, values)?;
    eval_release_value(context, values, result)
}

/// Reads, updates, and writes one object property after the receiver/name are evaluated.
pub(super) fn eval_property_inc_dec_result(
    object: RuntimeCellHandle,
    property: &str,
    increment: bool,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let result = eval_property_inc_dec_value(object, property, increment, true, context, values)?;
    eval_release_value(context, values, result)
}

/// Reads, updates, and writes one static property after the receiver/name are resolved.
pub(super) fn eval_static_property_inc_dec_result(
    class_name: &str,
    property: &str,
    increment: bool,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let current = eval_static_property_get_result(class_name, property, context, values)?;
    with_eval_value_lease(current, context, values, |current, context, values| {
        let value = eval_inc_dec_value(current, increment, values)?;
        with_eval_value_lease(value, context, values, |value, context, values| {
            eval_static_property_set_result(class_name, property, value, context, values)
        })
    })
}

/// Consumes an eval owner even when its dynamic destructor throws, preserving the pending exception.
pub(in crate::interpreter) fn eval_release_value(
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
    value: RuntimeCellHandle,
) -> Result<(), EvalStatus> {
    let destructor = values.final_object_identity_for_release(value).and_then(|identity| {
        match identity {
            Some(identity) => eval_dynamic_destructor_for_release(identity, value, context, values),
            None => Ok(()),
        }
    });
    // Native release collects any further child exceptions with the context's pending throw.
    // Do not return early: the destructor consumes its receiver lease, not this final owner.
    let released = values.release(value);
    destructor.and(released)
}

/// Calls a dynamic eval `__destruct()` hook immediately before the runtime frees the object.
pub(super) fn eval_dynamic_destructor_for_release(
    identity: u64,
    object: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    eval_dynamic_destructor_for_object_cell(identity, object, context, values).map(|_| ())
}

/// Calls a dynamic eval `__destruct()` hook for an already-boxed object cell.
pub(crate) fn eval_dynamic_destructor_for_object_cell(
    identity: u64,
    object: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    let Some(class_name) = context
        .dynamic_object_class(identity)
        .map(|class| class.name().to_string())
    else {
        return Ok(false);
    };
    if context.dynamic_object_destructor_is_finished(identity) {
        return Ok(true);
    }
    let Some((declaring_class, method)) = context.class_method(&class_name, "__destruct") else {
        return Ok(false);
    };
    if !context.begin_dynamic_object_destructor(identity) {
        return Ok(true);
    }
    let result = eval_dynamic_method_with_values(
        &declaring_class,
        &class_name,
        &method,
        object,
        Vec::new(),
        context,
        values,
    );
    let release_result = match result {
        Ok(result) => values.release(result),
        Err(status) => Err(status),
    };
    context.finish_dynamic_object_destructor(identity);
    release_result.map(|_| true)
}

/// Executes `unset($object[$key])` through `ArrayAccess::offsetUnset()`.
pub(super) fn eval_array_unset_element_stmt(
    array: &EvalExpr,
    index: &EvalExpr,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    match array {
        EvalExpr::ArrayGet { .. } => {
            return super::property_dimension_unset::eval_nested_dimension_unset(
                array, index, context, scope, values,
            );
        }
        EvalExpr::LoadVar(name) => {
            let existing = scope_entry(context, scope, name)
                .filter(|entry| entry.flags().is_visible())
                .map(|entry| entry.cell());
            let Some(array) = existing else {
                return Ok(());
            };
            let (replacement, thrown) =
                eval_array_unset_target_result(array, index, context, scope, values)?;
            if let Some(array) = replacement {
                // The replacement is a new array, whoever owned the one it replaces.
                let owned = ScopeCellOwnership::Owned;
                for replaced in set_scope_cell(context, scope, name.clone(), array, owned, values)? {
                    values.release(replaced)?;
                }
            }
            return thrown.map_or(Ok(()), Err);
        }
        EvalExpr::PropertyGet { object, property } => {
            return eval_property_dimension_unset(object, DimensionProperty::Literal(property), index, context, scope, values);
        }
        EvalExpr::DynamicPropertyGet { object, property } => {
            return eval_property_dimension_unset(object, DimensionProperty::Dynamic(property), index, context, scope, values);
        }
        EvalExpr::StaticPropertyGet {
            class_name,
            property,
        } => {
            return eval_static_array_unset_element(class_name, property, index, context, scope, values);
        }
        EvalExpr::DynamicStaticPropertyGet {
            class_name,
            property,
        } => {
            let class_name = eval_expr(class_name, context, scope, values)?;
            let class_name = eval_dynamic_class_name(class_name, context, values)?;
            return eval_static_array_unset_element(&class_name, property, index, context, scope, values);
        }
        EvalExpr::DynamicStaticPropertyNameGet {
            class_name,
            property,
        } => {
            let class_name = eval_expr(class_name, context, scope, values)?;
            let class_name = eval_dynamic_class_name(class_name, context, values)?;
            let property = eval_dynamic_member_name(property, context, scope, values)?;
            return eval_static_array_unset_element(&class_name, &property, index, context, scope, values);
        }
        _ => {}
    }
    with_eval_void_operands(&[array], context, scope, values, |args, context, scope, values| {
        eval_array_access_unset_result(args[0], index, context, scope, values)
    })
}

/// Owns a fetched static container and its rebuilt array until the borrowing setter finishes.
fn eval_static_array_unset_element(
    class_name: &str,
    property: &str,
    index: &EvalExpr,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let array = eval_static_property_get_result(class_name, property, context, values)?;
    with_eval_value_lease(array, context, values, |array, context, values| {
        let (replacement, thrown) =
            eval_array_unset_target_result(array, index, context, scope, values)?;
        if let Some(replacement) = replacement {
            with_eval_value_lease(replacement, context, values, |replacement, context, values| {
                eval_static_property_set_result(class_name, property, replacement, context, values)
            })?;
        }
        thrown.map_or(Ok(()), Err)
    })
}

/// Unsets one offset from an already-resolved array-like target and returns a replacement array.
///
/// As in PHP, an error handler throwing on a float key's deprecation does not stop the removal:
/// the status comes back beside the replacement, for the caller to raise once it is stored.
pub(super) fn eval_array_unset_target_result(
    array: RuntimeCellHandle,
    index: &EvalExpr,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<(Option<RuntimeCellHandle>, Option<EvalStatus>), EvalStatus> {
    if values.type_tag(array)? == EVAL_TAG_OBJECT {
        eval_array_access_unset_result(array, index, context, scope, values)?;
        return Ok((None, None));
    }
    let tag = values.type_tag(array)?;
    if !matches!(tag, EVAL_TAG_ARRAY | EVAL_TAG_ASSOC) {
        return Err(EvalStatus::UnsupportedConstruct);
    }
    let index = eval_owned_array_set_index(index, context, scope, values)?;
    // Removal compares keys, so a float key is turned into the int it names.
    let mut thrown = None;
    let index = if values.type_tag(index)? == EVAL_TAG_FLOAT {
        let integer = match eval_int_value(index, values) {
            Err(EvalStatus::UncaughtThrowable) => {
                thrown = Some(EvalStatus::UncaughtThrowable);
                eval_quiet_int_value(index, values)
            }
            converted => converted,
        };
        let released = eval_release_value(context, values, index);
        let integer = integer?;
        released?;
        values.int(integer)?
    } else {
        index
    };
    let result = (|| {
        let key = eval_array_reference_key(index, values)?;
        let replacement = eval_array_without_key_result(array, index, values)?;
        context.clone_array_element_aliases(array, replacement, key.as_ref());
        Ok(replacement)
    })();
    let released = eval_release_value(context, values, index);
    match (result, released) {
        (Err(status), _) => Err(status),
        (Ok(result), Err(status)) => {
            let _ = values.release(result);
            Err(status)
        }
        (Ok(result), Ok(())) => Ok((Some(result), thrown)),
    }
}

/// Executes `unset($object[$key])` through `ArrayAccess::offsetUnset()`.
pub(super) fn eval_array_access_unset_result(
    array: RuntimeCellHandle,
    index: &EvalExpr,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    with_eval_void_operands(&[index], context, scope, values, |args, context, _, values| {
        if values.type_tag(array)? != EVAL_TAG_OBJECT {
            return Err(EvalStatus::UnsupportedConstruct);
        }
        if !eval_array_access_object_matches(array, context, values)? {
            return Err(EvalStatus::RuntimeFatal);
        }
        let result = match super::super::runtime_ops::simplexml_properties::dimension(
            values, array, elephc_builtin_contract::ObjectDimension::Unset, args.to_vec(),
        )? {
            Some(value) => value,
            None => eval_method_call_result(array, "offsetUnset", args.to_vec(), context, values)?,
        };
        eval_release_value(context, values, result)
    })
}

/// Rebuilds an unset array with preserved keys, append history, and balanced temporary ownership.
pub(super) fn eval_array_without_key_result(
    array: RuntimeCellHandle,
    index: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let len = values.array_len(array)?;
    // Unset can leave a hole in a dense array, so preserve keys and append history in a hash.
    let mut result = builtins::collection_builder::EvalArrayBuilder::assoc(values, len.saturating_sub(1))?;
    for position in 0..len {
        let key = result.values().array_iter_key(array, position)?;
        let copied = (|| {
            let equal = result.values().compare(EvalBinOp::StrictEq, key, index)?;
            let matches = result.values().truthy(equal);
            let released = result.values().release(equal);
            let matches = matches?;
            released?;
            if !matches {
                result.entry(|values| values.array_get_preserving_references(array, key), |values, _| values.retain(key))?;
            }
            Ok(())
        })();
        let released = result.values().release(key);
        copied?;
        released?;
    }
    let rebuilt = result.finish();
    if let Err(status) = values.array_copy_index_history(array, rebuilt) {
        let _ = values.release(rebuilt);
        return Err(status);
    }
    Ok(rebuilt)
}

/// Converts `value` for the typed properties holding the reference stored at `array[index]`.
///
/// Returns `None` when the element is no reference or the value is stored as is, otherwise a new
/// owned cell. A refused value throws PHP's `TypeError` before anything is written.
pub(super) fn coerce_referenced_element_value(
    array: RuntimeCellHandle, index: RuntimeCellHandle, value: RuntimeCellHandle,
    context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    if !values.supports_persistent_references()
        || !matches!(values.type_tag(array)?, EVAL_TAG_ARRAY | EVAL_TAG_ASSOC)
        || !context.references_are_constrained()
    {
        return Ok(None);
    }
    let exists = values.array_key_exists(index, array)?;
    let present = values.truthy(exists);
    values.release(exists)?;
    if !present? { return Ok(None); }
    let element = values.array_get_preserving_references(array, index)?;
    let converted = (|| {
        if !values.is_reference(element)? { return Ok(None); }
        let sources = live_reference_sources(context, element, values)?;
        coerce_reference_sources(&sources, value, context, values)
    })();
    let released = if element.is_borrowed() { Ok(()) } else { eval_release_value(context, values, element) };
    match (converted, released) {
        (Ok(Some(converted)), Err(status)) => {
            let _ = eval_release_value(context, values, converted);
            Err(status)
        }
        (Err(status), _) | (_, Err(status)) => Err(status),
        (converted, Ok(())) => converted,
    }
}

/// Propagates an array-element reference write without borrowing the array's value owner.
pub(super) fn eval_array_element_reference_write(
    array: RuntimeCellHandle,
    index: RuntimeCellHandle,
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let Some(key) = eval_array_reference_key(index, values)? else { return Ok(()); };
    let Some(target) = context.array_element_alias(array, &key).cloned() else { return Ok(()); };
    match target {
        EvalReferenceTarget::Variable { scope, name } => {
            let scope = unsafe { scope.as_mut() }.ok_or(EvalStatus::RuntimeFatal)?;
            write_back_owned_variable_ref_target(scope, &name, value, context, values)
        }
        EvalReferenceTarget::Cell { cell } if !context.local_reference_types(cell).is_empty() || values.reference_is_shared(cell)? => {
            write_back_method_ref_target(&target, value, context, values)
        }
        EvalReferenceTarget::Cell { .. } => {
            // The following array store owns its replacement. Keeping a borrowed RHS cell in
            // alias metadata would outlive operand cleanup and read recycled storage afterward.
            context.remove_array_element_alias(array, &key);
            Ok(())
        }
        _ => write_back_method_ref_target(&target, value, context, values),
    }
}

/// Normalizes an array mutation key into an owned cell, consuming temporary string inputs.
fn eval_owned_array_set_index(
    index: &EvalExpr,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    with_eval_operands(&[index], context, scope, values, |args, _, _, values| {
        let index = args[0];
        if values.type_tag(index)? == EVAL_TAG_STRING && !index.is_name() {
            let bytes = values.string_bytes(index)?;
            if let Some(key) = eval_numeric_string_array_key(&bytes) {
                return values.int(key);
            }
        }
        values.retain(index)
    })
}

/// Converts indexed arrays to associative arrays before writing a non-numeric string key.
pub(super) fn eval_array_set_target_for_index(
    array: RuntimeCellHandle,
    index: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if values.type_tag(array)? != EVAL_TAG_ARRAY || values.type_tag(index)? != EVAL_TAG_STRING {
        return Ok(array);
    }
    let len = values.array_len(array)?;
    let mut assoc = builtins::collection_builder::EvalArrayBuilder::assoc(values, len + 1)?;
    for position in 0..len {
        let key = assoc.values().array_iter_key(array, position)?;
        let inserted = assoc.entry(
            |values| values.array_get_preserving_references(array, key),
            |values, _| values.retain(key),
        );
        let released = assoc.values().release(key);
        inserted?;
        released?;
    }
    Ok(assoc.finish())
}
