//! Purpose:
//! Declarative eval registry entry for `array_splice`.
//!
//! Called from:
//! - `crate::interpreter::builtins::array`.
//!
//! Key details:
//! - Direct calls stay on the source-sensitive by-reference path.

use super::super::super::*;
use super::mutation::{append_entry_value, append_value, copy_entry_renumbered, keys_are_int, rebuilt_array, release_cells};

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
    let result = match evaluated_args {
        [array, offset] => eval_array_splice_value_result(*array, *offset, None, values)?,
        [array, offset, length] => eval_array_splice_value_result(*array, *offset, Some(*length), values)?,
        [array, offset, length, _replacement] => eval_array_splice_value_result(*array, *offset, Some(*length), values)?,
        _ => return Err(EvalStatus::RuntimeFatal),
    };
    values.warning("array_splice(): Argument #1 ($array) must be passed by reference, value given")?;
    Ok(result)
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
    match eval_array_splice_replacement(array, start, end, replacement, values) {
        Ok(replacement) => Ok((removed, replacement)),
        Err(status) => release_cells(Err(status), [removed], values),
    }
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
    let indexed = keys_are_int(array, start..end, values)?;
    let mut result = rebuilt_array(indexed, end.saturating_sub(start), values)?;
    let mut next_key = 0_i64;
    for position in start..end {
        copy_entry_renumbered(&mut result, array, position, &mut next_key)?;
    }
    Ok(result.finish())
}

/// Builds the source replacement after swapping the splice range for the inserted values.
///
/// An array operand contributes its values without keys; any other operand is one value.
fn eval_array_splice_replacement(
    array: RuntimeCellHandle,
    start: usize,
    end: usize,
    inserted: Option<RuntimeCellHandle>,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let len = values.array_len(array)?;
    let inserted_array = match inserted {
        Some(cell) => matches!(values.type_tag(cell)?, EVAL_TAG_ARRAY | EVAL_TAG_ASSOC),
        None => false,
    };
    let inserted_len = match inserted {
        Some(cell) if inserted_array => values.array_len(cell)?,
        Some(_) => 1,
        None => 0,
    };
    let new_len = len
        .saturating_sub(end.saturating_sub(start))
        .checked_add(inserted_len)
        .ok_or(EvalStatus::RuntimeFatal)?;
    let indexed = keys_are_int(array, (0..start).chain(end..len), values)?;
    let mut result = rebuilt_array(indexed, new_len, values)?;
    let mut next_key = 0_i64;
    for position in 0..start {
        copy_entry_renumbered(&mut result, array, position, &mut next_key)?;
    }
    if let Some(inserted) = inserted {
        if inserted_array {
            for position in 0..inserted_len {
                append_entry_value(&mut result, inserted, position, &mut next_key)?;
            }
        } else {
            append_value(&mut result, inserted, &mut next_key)?;
        }
    }
    for position in end..len {
        copy_entry_renumbered(&mut result, array, position, &mut next_key)?;
    }
    Ok(result.finish())
}
