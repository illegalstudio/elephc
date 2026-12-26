//! Purpose:
//! Declarative eval registry entry for `array_push`.
//!
//! Called from:
//! - `crate::interpreter::builtins::array`.
//!
//! Key details:
//! - Direct calls stay on the source-sensitive by-reference path.

use super::super::super::*;
use super::mutation::{append_entry_value, append_value, copy_entry, copy_entry_renumbered, int_key_at, keys_are_int, rebuilt_array};

eval_builtin! {
    contract: "array_push",
    area: Array,
    direct: none,
    values: ArrayMutating,
}
/// Dispatches by-value callable eval calls for the `array_push` array mutator.
pub(in crate::interpreter) fn eval_array_push_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    _context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let Some((array, inserted)) = evaluated_args.split_first() else { return Err(EvalStatus::RuntimeFatal); };
    super::array_pop::eval_warn_array_by_value("array_push", values)?;
    eval_array_push_unshift_count_result(*array, inserted.len(), values)
}

/// Returns the resulting element count for by-value push/unshift dynamic calls.
pub(in crate::interpreter) fn eval_array_push_unshift_count_result(
    array: RuntimeCellHandle,
    inserted_len: usize,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if !matches!(values.type_tag(array)?, EVAL_TAG_ARRAY | EVAL_TAG_ASSOC) {
        return Err(EvalStatus::RuntimeFatal);
    }
    let total = values
        .array_len(array)?
        .checked_add(inserted_len)
        .ok_or(EvalStatus::RuntimeFatal)?;
    let total = i64::try_from(total).map_err(|_| EvalStatus::RuntimeFatal)?;
    values.int(total)
}

/// Builds the replacement array for direct push/unshift write-back.
pub(in crate::interpreter) fn eval_array_push_unshift_replacement(
    name: &str,
    array: RuntimeCellHandle,
    inserted: &[RuntimeCellHandle],
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match (name, values.type_tag(array)?) {
        ("array_push", tag @ (EVAL_TAG_ARRAY | EVAL_TAG_ASSOC)) => {
            eval_array_push_replacement(tag == EVAL_TAG_ARRAY, array, inserted, values)
        }
        ("array_unshift", EVAL_TAG_ARRAY | EVAL_TAG_ASSOC) => {
            eval_array_unshift_replacement(array, inserted, values)
        }
        _ => Err(EvalStatus::RuntimeFatal),
    }
}

/// Rebuilds an array after appending values at PHP's next integer keys.
fn eval_array_push_replacement(
    indexed: bool,
    array: RuntimeCellHandle,
    inserted: &[RuntimeCellHandle],
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let len = values.array_len(array)?;
    let mut result = rebuilt_array(indexed, len.saturating_add(inserted.len()), values)?;
    let mut next_key = 0_i64;
    for position in 0..len {
        if indexed {
            append_entry_value(&mut result, array, position, &mut next_key)?;
            continue;
        }
        if let Some(key) = int_key_at(array, position, result.values())? {
            next_key = next_key.max(key.saturating_add(1));
        }
        copy_entry(&mut result, array, position)?;
    }
    for value in inserted {
        append_value(&mut result, *value, &mut next_key)?;
    }
    Ok(result.finish())
}

/// Rebuilds an array after prepending values and renumbering its integer keys.
fn eval_array_unshift_replacement(
    array: RuntimeCellHandle,
    inserted: &[RuntimeCellHandle],
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let len = values.array_len(array)?;
    let indexed = keys_are_int(array, 0..len, values)?;
    let mut result = rebuilt_array(indexed, len.saturating_add(inserted.len()), values)?;
    let mut next_key = 0_i64;
    for value in inserted {
        append_value(&mut result, *value, &mut next_key)?;
    }
    for position in 0..len {
        copy_entry_renumbered(&mut result, array, position, &mut next_key)?;
    }
    Ok(result.finish())
}
