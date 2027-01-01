//! Purpose:
//! Implements the array union operator and the `(object)` cast over boxed eval values.
//!
//! Called from:
//! - `super::evaluation` for `+` between two arrays and for `(object)` casts.
//!
//! Key details:
//! - Both operations build a new value and leave their operands owned by the caller.
//! - Union keeps the left entry of a key present on both sides, as PHP does.

use super::*;

/// Reports whether both operands of `+` are arrays, which selects union over addition.
pub(super) fn both_arrays(
    left: RuntimeCellHandle, right: RuntimeCellHandle, values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    Ok(matches!(values.type_tag(left)?, EVAL_TAG_ARRAY | EVAL_TAG_ASSOC)
        && matches!(values.type_tag(right)?, EVAL_TAG_ARRAY | EVAL_TAG_ASSOC))
}

/// Builds `$left + $right`: the left entries, then the right entries under unused keys.
pub(super) fn eval_array_union(
    left: RuntimeCellHandle, right: RuntimeCellHandle,
    context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let capacity = values.array_len(left)?;
    let mut result = values.assoc_new(capacity)?;
    context.clear_array_metadata(result);
    let filled = copy_union_side(left, false, &mut result, context, values)
        .and_then(|()| {
            // PHP appends after the left array's highest key, also one that was removed since,
            // unless the left array is empty.
            if capacity > 0 && values.type_tag(left)? == EVAL_TAG_ASSOC {
                values.array_copy_index_history(left, result)?;
            }
            copy_union_side(right, true, &mut result, context, values)
        });
    match filled {
        Ok(()) => {
            // The result keeps the left array's internal pointer while it is on an element.
            let cursor = context.array_cursor(left);
            if matches!(cursor, EvalArrayCursor::Position(position) if position < capacity) {
                context.set_array_cursor(result, cursor);
            }
            Ok(result)
        }
        Err(status) => {
            let _ = eval_release_value(context, values, result);
            Err(status)
        }
    }
}

/// Copies one operand's entries into the union, releasing every temporary on every exit.
fn copy_union_side(
    source: RuntimeCellHandle, keep_existing: bool, result: &mut RuntimeCellHandle,
    context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    for position in 0..values.array_len(source)? {
        let key = values.array_iter_key(source, position)?;
        let key = if key.is_borrowed() { values.retain(key)? } else { key };
        let copied = copy_union_entry(source, key, keep_existing, result, context, values);
        let released = values.release(key);
        copied?;
        released?;
    }
    Ok(())
}

/// Copies one entry under the borrowed key, unless the union keeps the entry already there.
fn copy_union_entry(
    source: RuntimeCellHandle, key: RuntimeCellHandle, keep_existing: bool,
    result: &mut RuntimeCellHandle, context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    if keep_existing {
        let exists = values.array_key_exists(key, *result)?;
        let present = values.truthy(exists);
        values.release(exists)?;
        if present? {
            return Ok(());
        }
    }
    // A referenced element stays shared with the copy, as in PHP.
    let value = values.array_get_for_structural_copy(source, key)?;
    let inserted = values.array_set(*result, key, value);
    let released = if value.is_borrowed() { Ok(()) } else { eval_release_value(context, values, value) };
    *result = inserted?;
    released
}

/// Converts a borrowed value to an owned object the way PHP's `(object)` cast does.
///
/// An object or closure is itself, `null` is an empty `stdClass`, an array becomes one property per
/// entry, and any other scalar becomes the `scalar` property.
pub(super) fn eval_object_cast(
    value: RuntimeCellHandle, values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let tag = values.type_tag(value)?;
    // A compiled closure is an object in PHP, though its cell carries the callable tag.
    if matches!(tag, EVAL_TAG_OBJECT | EVAL_TAG_CALLABLE) {
        return values.retain(value);
    }
    let object = values.new_object("stdClass")?;
    if tag == EVAL_TAG_NULL {
        return Ok(object);
    }
    let filled = if matches!(tag, EVAL_TAG_ARRAY | EVAL_TAG_ASSOC) {
        set_cast_properties(object, value, values)
    } else {
        values.property_set(object, "scalar", value)
    };
    match filled {
        Ok(()) => Ok(object),
        Err(status) => {
            let _ = values.release(object);
            Err(status)
        }
    }
}

/// Stores one property per array entry, releasing every temporary on every exit.
fn set_cast_properties(
    object: RuntimeCellHandle, array: RuntimeCellHandle, values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    for position in 0..values.array_len(array)? {
        let key = values.array_iter_key(array, position)?;
        let key = if key.is_borrowed() { values.retain(key)? } else { key };
        let stored = set_cast_property(object, array, key, values);
        let released = values.release(key);
        stored?;
        released?;
    }
    Ok(())
}

/// Stores the entry under the borrowed key as one property of the new object.
fn set_cast_property(
    object: RuntimeCellHandle, array: RuntimeCellHandle, key: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    // PHP property names are byte strings, so the key is not required to be UTF-8.
    let name = values.string_bytes(key)?;
    let element = values.array_get_preserving_references(array, key)?;
    let stored = values.property_set_bytes(object, &name, element);
    let released = if element.is_borrowed() { Ok(()) } else { values.release(element) };
    stored.and(released)
}
