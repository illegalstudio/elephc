//! Purpose:
//! Declarative eval registry entry for `array_splice`.
//!
//! Called from:
//! - `crate::interpreter::builtins::array`.
//!
//! Key details:
//! - Direct calls stay on the source-sensitive by-reference path.

use super::super::super::*;
use super::mutation::*;

eval_builtin! {
    contract: "array_splice",
    area: Array,
    direct: none,
    values: ArrayMutating,
}
/// Dispatches by-value callable eval calls for the `array_splice` array mutator.
pub(in crate::interpreter) fn eval_array_splice_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    _context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    // PHP warns before the call runs, so a throwing error handler leaves no result behind.
    values.warning("array_splice(): Argument #1 ($array) must be passed by reference, value given")?;
    let result = match evaluated_args {
        [array, offset] => eval_array_splice_value_result(*array, *offset, None, values)?,
        [array, offset, length] => eval_array_splice_value_result(*array, *offset, Some(*length), values)?,
        [array, offset, length, _replacement] => eval_array_splice_value_result(*array, *offset, Some(*length), values)?,
        _ => return Err(EvalStatus::RuntimeFatal),
    };
    Ok(result)
}

/// Evaluates direct by-reference `array_splice()` calls and writes back the array.
pub(in crate::interpreter) fn eval_builtin_array_splice_call(
    args: &[EvalCallArg],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    with_eval_array_mutator_arguments("array_splice", args, context, scope, values, |arguments, context, _, values| {
        let EvalArrayMutatorArguments { array, target, rest, .. } = arguments;
        let argument = |slot: usize| rest.get(slot).copied().flatten();
        let offset = argument(0).ok_or(EvalStatus::RuntimeFatal)?;
        let (length, replacement_arg) = (argument(1), argument(2));

        let (removed, replacement) =
            eval_array_splice_removed_and_replacement(array, offset, length, replacement_arg, values)?;
        eval_write_direct_ref_target(&target, replacement, context, values, None)?;
        Ok(removed)
    })
}

/// Returns the removed elements that `array_splice()` would produce without mutating the source.
pub(in crate::interpreter) fn eval_array_splice_value_result(
    array: RuntimeCellHandle,
    offset: RuntimeCellHandle,
    length: Option<RuntimeCellHandle>,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if !matches!(values.type_tag(array)?, EVAL_TAG_ARRAY | EVAL_TAG_ASSOC) {
        return Err(EvalStatus::RuntimeFatal);
    }
    let (start, end) = eval_array_splice_bounds(array, offset, length, values)?;
    eval_array_splice_removed(array, start, end, values)
}

/// Builds both removed and replacement arrays for direct `array_splice()` write-back.
pub(in crate::interpreter) fn eval_array_splice_removed_and_replacement(
    array: RuntimeCellHandle,
    offset: RuntimeCellHandle,
    length: Option<RuntimeCellHandle>,
    replacement: Option<RuntimeCellHandle>,
    values: &mut impl RuntimeValueOps,
) -> Result<(RuntimeCellHandle, RuntimeCellHandle), EvalStatus> {
    let (start, end) = eval_array_splice_bounds(array, offset, length, values)?;
    let removed = eval_array_splice_removed(array, start, end, values)?;
    let inserted = eval_array_splice_insert_values(replacement, values)?;
    let replacement = eval_array_splice_replacement(array, start, end, &inserted, values);
    for value in inserted {
        values.release(value)?;
    }
    Ok((removed, replacement?))
}

/// Converts splice offset and length cells into bounded source positions.
pub(in crate::interpreter) fn eval_array_splice_bounds(
    array: RuntimeCellHandle,
    offset: RuntimeCellHandle,
    length: Option<RuntimeCellHandle>,
    values: &mut impl RuntimeValueOps,
) -> Result<(usize, usize), EvalStatus> {
    let len = values.array_len(array)?;
    let offset = eval_int_value(offset, values)?;
    let start = super::array_slice::eval_slice_start(len, offset)?;
    let end = match length {
        Some(length) if values.type_tag(length)? != EVAL_TAG_NULL => {
            super::array_slice::eval_slice_end(len, start, eval_int_value(length, values)?)?
        }
        _ => len,
    };
    Ok((start, end))
}

/// Builds the reindexed/string-key-preserving removed array returned by `array_splice()`.
pub(in crate::interpreter) fn eval_array_splice_removed(
    array: RuntimeCellHandle,
    start: usize,
    end: usize,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let len = end.saturating_sub(start);
    if eval_array_range_keys_are_int(array, start, end, values)? {
        let mut result = values.array_new(len)?;
        let mut target = 0_i64;
        for position in start..end {
            let index = target;
            target = target.checked_add(1).ok_or(EvalStatus::RuntimeFatal)?;
            result = super::entries::eval_array_copy_entry(result, array, position, |_| Ok(Some(index)), values)?;
        }
        return Ok(result);
    }

    let mut result = values.assoc_new(len)?;
    let mut next_int_key = 0_i64;
    for position in start..end {
        result = super::entries::eval_array_copy_entry(result, array, position, |tag| {
            if tag != EVAL_TAG_INT {
                return Ok(None);
            }
            let index = next_int_key;
            next_int_key = next_int_key.checked_add(1).ok_or(EvalStatus::RuntimeFatal)?;
            Ok(Some(index))
        }, values)?;
    }
    Ok(result)
}

/// Expands the optional `array_splice()` replacement value into inserted values.
pub(in crate::interpreter) fn eval_array_splice_insert_values(
    replacement: Option<RuntimeCellHandle>,
    values: &mut impl RuntimeValueOps,
) -> Result<Vec<RuntimeCellHandle>, EvalStatus> {
    let Some(replacement) = replacement else {
        return Ok(Vec::new());
    };
    if !matches!(
        values.type_tag(replacement)?,
        EVAL_TAG_ARRAY | EVAL_TAG_ASSOC
    ) {
        return Ok(vec![values.retain(replacement)?]);
    }

    let len = values.array_len(replacement)?;
    let mut inserted = Vec::with_capacity(len);
    for position in 0..len {
        inserted.push(super::entries::eval_array_value_at(replacement, position, values)?);
    }
    Ok(inserted)
}

/// Builds the source replacement after removing the requested splice range.
pub(in crate::interpreter) fn eval_array_splice_replacement(
    array: RuntimeCellHandle,
    start: usize,
    end: usize,
    inserted: &[RuntimeCellHandle],
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let len = values.array_len(array)?;
    let new_len = len
        .saturating_sub(end.saturating_sub(start))
        .checked_add(inserted.len())
        .ok_or(EvalStatus::RuntimeFatal)?;
    if eval_array_splice_remaining_keys_are_int(array, start, end, len, values)? {
        let mut result = values.array_new(new_len)?;
        let mut target = 0_i64;
        for position in 0..start {
            let index = target;
            target = target.checked_add(1).ok_or(EvalStatus::RuntimeFatal)?;
            result = super::entries::eval_array_copy_entry(result, array, position, |_| Ok(Some(index)), values)?;
        }
        for value in inserted {
            let index = target;
            target = target.checked_add(1).ok_or(EvalStatus::RuntimeFatal)?;
            result = super::entries::eval_array_set_index(result, index, *value, values)?;
        }
        for position in end..len {
            let index = target;
            target = target.checked_add(1).ok_or(EvalStatus::RuntimeFatal)?;
            result = super::entries::eval_array_copy_entry(result, array, position, |_| Ok(Some(index)), values)?;
        }
        return Ok(result);
    }

    let mut result = values.assoc_new(new_len)?;
    let mut next_int_key = 0_i64;
    for position in 0..start {
        result = super::entries::eval_array_copy_entry(result, array, position, |tag| {
            if tag != EVAL_TAG_INT {
                return Ok(None);
            }
            let index = next_int_key;
            next_int_key = next_int_key.checked_add(1).ok_or(EvalStatus::RuntimeFatal)?;
            Ok(Some(index))
        }, values)?;
    }
    for value in inserted {
        let index = next_int_key;
        next_int_key = next_int_key.checked_add(1).ok_or(EvalStatus::RuntimeFatal)?;
        result = super::entries::eval_array_set_index(result, index, *value, values)?;
    }
    for position in end..len {
        result = super::entries::eval_array_copy_entry(result, array, position, |tag| {
            if tag != EVAL_TAG_INT {
                return Ok(None);
            }
            let index = next_int_key;
            next_int_key = next_int_key.checked_add(1).ok_or(EvalStatus::RuntimeFatal)?;
            Ok(Some(index))
        }, values)?;
    }
    Ok(result)
}

/// Returns true when every key in one source position range is integer-shaped.
pub(in crate::interpreter) fn eval_array_range_keys_are_int(
    array: RuntimeCellHandle,
    start: usize,
    end: usize,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    for position in start..end {
        if !super::entries::eval_array_key_is_int(array, position, values)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Returns true when every key outside the removed splice range is integer-shaped.
pub(in crate::interpreter) fn eval_array_splice_remaining_keys_are_int(
    array: RuntimeCellHandle,
    start: usize,
    end: usize,
    len: usize,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    for position in 0..len {
        if (start..end).contains(&position) {
            continue;
        }
        if !super::entries::eval_array_key_is_int(array, position, values)? {
            return Ok(false);
        }
    }
    Ok(true)
}
