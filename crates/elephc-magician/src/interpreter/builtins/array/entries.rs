//! Purpose:
//! Copies entries between arrays while releasing the temporary key and value cells.
//!
//! Called from:
//! - The array mutator builtins that rebuild their array, and the internal pointer readers.
//!
//! Key details:
//! - `array_iter_key()` and `array_get()` return owned cells, and `array_set()` retains
//!   what it stores, so every temporary is released here.

use super::super::super::*;

/// Returns the value stored at one iteration position, as an owned cell.
pub(in crate::interpreter) fn eval_array_value_at(
    array: RuntimeCellHandle,
    position: usize,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let key = values.array_iter_key(array, position)?;
    let value = values.array_get(array, key);
    values.release(key)?;
    value
}

/// Returns whether the key at one iteration position is an integer.
pub(in crate::interpreter) fn eval_array_key_is_int(
    array: RuntimeCellHandle,
    position: usize,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    let key = values.array_iter_key(array, position)?;
    let tag = values.type_tag(key);
    values.release(key)?;
    Ok(tag? == EVAL_TAG_INT)
}

/// Stores a borrowed value in `result` under an integer key.
pub(in crate::interpreter) fn eval_array_set_index(
    result: RuntimeCellHandle,
    index: i64,
    value: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let key = values.int(index)?;
    let stored = values.array_set(result, key, value);
    values.release(key)?;
    stored
}

/// Copies the entry at `position` of `source` into `result`, renumbering its key on request.
///
/// `renumber` receives the source key's tag and answers the integer key to use instead.
pub(in crate::interpreter) fn eval_array_copy_entry(
    result: RuntimeCellHandle,
    source: RuntimeCellHandle,
    position: usize,
    renumber: impl FnOnce(u64) -> Result<Option<i64>, EvalStatus>,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let key = values.array_iter_key(source, position)?;
    let value = match values.array_get(source, key) {
        Ok(value) => value,
        Err(status) => {
            let _ = values.release(key);
            return Err(status);
        }
    };
    let stored = values.type_tag(key).and_then(renumber).and_then(|index| match index {
        Some(index) => eval_array_set_index(result, index, value, values),
        None => values.array_set(result, key, value),
    });
    let released_key = values.release(key);
    let released_value = values.release(value);
    released_key.and(released_value)?;
    stored
}
