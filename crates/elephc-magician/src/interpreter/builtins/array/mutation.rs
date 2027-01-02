//! Purpose:
//! Owned element transfers shared by array mutators that rebuild their source.
//!
//! Called from:
//! - `crate::interpreter::builtins::array` mutating builtin owners.
//!
//! Key details:
//! - Iteration keys and element reads are fresh owners; array writes retain their operands.
//! - Every helper retires its temporaries, so only the result builder owns the new array.

use super::super::super::*;
use crate::interpreter::builtins::collection_builder::EvalArrayBuilder;

/// Boxes the next integer key and advances the counter.
fn next_int_key(
    next: &mut i64,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let following = next.checked_add(1).ok_or(EvalStatus::RuntimeFatal)?;
    let key = values.int(*next)?;
    *next = following;
    Ok(key)
}

/// Lends one iteration key to `inspect` and retires it afterwards.
fn with_iter_key<V: RuntimeValueOps, T>(
    array: RuntimeCellHandle,
    position: usize,
    values: &mut V,
    inspect: impl FnOnce(RuntimeCellHandle, &mut V) -> Result<T, EvalStatus>,
) -> Result<T, EvalStatus> {
    let key = values.array_iter_key(array, position)?;
    let result = inspect(key, values);
    release_cells(result, [key], values)
}

/// Returns the key at one position when it is an integer.
pub(super) fn int_key_at(
    array: RuntimeCellHandle,
    position: usize,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<i64>, EvalStatus> {
    with_iter_key(array, position, values, |key, values| {
        if values.type_tag(key)? == EVAL_TAG_INT {
            eval_int_value(key, values).map(Some)
        } else {
            Ok(None)
        }
    })
}

/// Returns true when every key at the given positions is an integer.
pub(super) fn keys_are_int(
    array: RuntimeCellHandle,
    positions: impl IntoIterator<Item = usize>,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    for position in positions {
        let is_int = with_iter_key(array, position, values, |key, values| {
            Ok(values.type_tag(key)? == EVAL_TAG_INT)
        })?;
        if !is_int {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Starts a rebuilt array, packed when all of its keys will be consecutive integers.
pub(super) fn rebuilt_array<V: RuntimeValueOps>(
    indexed: bool,
    capacity: usize,
    values: &mut V,
) -> Result<EvalArrayBuilder<'_, V>, EvalStatus> {
    if indexed {
        EvalArrayBuilder::indexed(values, capacity)
    } else {
        EvalArrayBuilder::assoc(values, capacity)
    }
}

/// Copies one source entry under its original key.
pub(super) fn copy_entry<V: RuntimeValueOps>(
    result: &mut EvalArrayBuilder<'_, V>,
    source: RuntimeCellHandle,
    position: usize,
) -> Result<(), EvalStatus> {
    result.entry(
        |values| values.array_iter_value(source, position),
        |values, _| values.array_iter_key(source, position),
    )
}

/// Copies one source value under the next integer key, whatever its original key was.
pub(super) fn append_entry_value<V: RuntimeValueOps>(
    result: &mut EvalArrayBuilder<'_, V>,
    source: RuntimeCellHandle,
    position: usize,
    next: &mut i64,
) -> Result<(), EvalStatus> {
    result.entry(
        |values| values.array_iter_value(source, position),
        |values, _| next_int_key(next, values),
    )
}

/// Copies one source entry, renumbering an integer key and preserving a string key.
pub(super) fn copy_entry_renumbered<V: RuntimeValueOps>(
    result: &mut EvalArrayBuilder<'_, V>,
    source: RuntimeCellHandle,
    position: usize,
    next: &mut i64,
) -> Result<(), EvalStatus> {
    if keys_are_int(source, [position], result.values())? {
        append_entry_value(result, source, position, next)
    } else {
        copy_entry(result, source, position)
    }
}

/// Appends a caller-owned value under the next integer key.
pub(super) fn append_value<V: RuntimeValueOps>(
    result: &mut EvalArrayBuilder<'_, V>,
    value: RuntimeCellHandle,
    next: &mut i64,
) -> Result<(), EvalStatus> {
    result.entry(
        |values| values.retain(value),
        |values, _| next_int_key(next, values),
    )
}

/// Retires temporary owners on every path, keeping the operation's own error first.
pub(super) fn release_cells<T>(
    mut result: Result<T, EvalStatus>,
    cells: impl IntoIterator<Item = RuntimeCellHandle>,
    values: &mut impl RuntimeValueOps,
) -> Result<T, EvalStatus> {
    for cell in cells {
        let released = values.release(cell);
        if let (Ok(_), Err(status)) = (&result, released) {
            result = Err(status);
        }
    }
    result
}
