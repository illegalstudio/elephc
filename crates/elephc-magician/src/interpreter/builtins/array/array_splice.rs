//! Purpose:
//! Declarative eval registry entry for `array_splice`.
//!
//! Called from:
//! - `crate::interpreter::builtins::array`.
//!
//! Key details:
//! - Direct calls stay on the source-sensitive by-reference path.

use super::super::super::*;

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

/// Evaluates direct by-reference `array_splice()` calls and writes back the array.
pub(in crate::interpreter) fn eval_builtin_array_splice_call(
    args: &[EvalCallArg],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let (array, target, offset, length, replacement_arg) =
        eval_array_splice_direct_args(args, context, scope, values)?;

    let outcome: Result<RuntimeCellHandle, EvalStatus> = (|| {
        let (removed, replacement) =
            eval_array_splice_removed_and_replacement(array, offset, length, replacement_arg, values)?;
        eval_write_direct_ref_target(&target, replacement, context, values, None)?;
        Ok(removed)
    })();
    // The lvalue read owns its handle when the argument is an array element (a root
    // variable reads as a storage borrow, which release_expr_result skips); offset,
    // length and the replacement argument are owned eval_expr results of the direct
    // args binding, released here on every path once the call no longer needs them.
    // The write-back target captured the evaluated index cells, retired here too.
    let released = release_expr_result(array, context, values)
        .and_then(|()| release_expr_result(offset, context, values))
        .and_then(|()| match length {
            Some(length) => release_expr_result(length, context, values),
            None => Ok(()),
        })
        .and_then(|()| match replacement_arg {
            Some(replacement_arg) => release_expr_result(replacement_arg, context, values),
            None => Ok(()),
        })
        .and_then(|()| super::mutation::release_direct_ref_target_cells(&target, context, values));
    outcome.and_then(|result| released.map(|()| result))
}

/// Evaluates and binds direct `array_splice()` arguments while preserving source order.
pub(in crate::interpreter) fn eval_array_splice_direct_args(
    args: &[EvalCallArg],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<EvalArraySpliceDirectArgs, EvalStatus> {
    let mut array = None;
    let mut offset = None;
    let mut length = None;
    let mut replacement = None;
    let mut positional_index = 0;
    let mut saw_named = false;

    for arg in args {
        if arg.is_spread() {
            return Err(EvalStatus::RuntimeFatal);
        }
        let parameter = if let Some(name) = arg.name() {
            saw_named = true;
            name
        } else {
            if saw_named {
                return Err(EvalStatus::RuntimeFatal);
            }
            let parameter = match positional_index {
                0 => "array",
                1 => "offset",
                2 => "length",
                3 => "replacement",
                _ => return Err(EvalStatus::RuntimeFatal),
            };
            positional_index += 1;
            parameter
        };

        match parameter {
            "array" => {
                if array.is_some() {
                    return Err(EvalStatus::RuntimeFatal);
                }
                array = Some(super::mutation::eval_array_mutation_lvalue_arg(
                    arg, context, scope, values,
                )?);
            }
            "offset" => {
                if offset.is_some() {
                    return Err(EvalStatus::RuntimeFatal);
                }
                offset = Some(eval_expr(arg.value(), context, scope, values)?);
            }
            "length" => {
                if length.is_some() {
                    return Err(EvalStatus::RuntimeFatal);
                }
                length = Some(eval_expr(arg.value(), context, scope, values)?);
            }
            "replacement" => {
                if replacement.is_some() {
                    return Err(EvalStatus::RuntimeFatal);
                }
                replacement = Some(eval_expr(arg.value(), context, scope, values)?);
            }
            _ => return Err(EvalStatus::RuntimeFatal),
        }
    }

    let (array, target) = array.ok_or(EvalStatus::RuntimeFatal)?;
    let offset = offset.ok_or(EvalStatus::RuntimeFatal)?;
    Ok((array, target, offset, length, replacement))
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
    let built = eval_array_splice_replacement(array, start, end, &inserted, values);
    // Every inserted handle is owned by this expansion (a retain for a scalar
    // replacement, a copied element lease for an array one), so they are retired
    // here once the rebuild no longer needs them.
    let mut cleanup = Ok(());
    for value in inserted {
        let released = values.release(value);
        if cleanup.is_ok() { cleanup = released; }
    }
    let replacement = built.and_then(|replacement| cleanup.map(|()| replacement))?;
    Ok((removed, replacement))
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
    // Insertion retains the entries, so every temporary key and copied value lease
    // is retired after the rebuild. The assoc branch aliases target_key with
    // source_key for preserved keys, so each cell is retired exactly once.
    let mut operands = Vec::new();
    if eval_array_range_keys_are_int(array, start, end, values)? {
        let mut result = values.array_new(len)?;
        let built: Result<(), EvalStatus> = (|| {
            let mut target = 0_i64;
            for position in start..end {
                let key = values.array_iter_key(array, position)?;
                operands.push(key);
                let value = values.array_get(array, key)?;
                operands.push(value);
                let target_key = values.int(target)?;
                operands.push(target_key);
                target = target.checked_add(1).ok_or(EvalStatus::RuntimeFatal)?;
                result = values.array_set(result, target_key, value)?;
            }
            Ok(())
        })();
        let mut cleanup = Ok(());
        for operand in operands {
            let released = values.release(operand);
            if cleanup.is_ok() { cleanup = released; }
        }
        return built.and_then(|()| cleanup).map(|()| result);
    }

    let mut result = values.assoc_new(len)?;
    let built: Result<(), EvalStatus> = (|| {
        let mut next_int_key = 0_i64;
        for position in start..end {
            let source_key = values.array_iter_key(array, position)?;
            operands.push(source_key);
            let target_key = if values.type_tag(source_key)? == EVAL_TAG_INT {
                let key = values.int(next_int_key)?;
                operands.push(key);
                next_int_key = next_int_key
                    .checked_add(1)
                    .ok_or(EvalStatus::RuntimeFatal)?;
                key
            } else {
                source_key
            };
            let value = values.array_get(array, source_key)?;
            operands.push(value);
            result = values.array_set(result, target_key, value)?;
        }
        Ok(())
    })();
    let mut cleanup = Ok(());
    for operand in operands {
        let released = values.release(operand);
        if cleanup.is_ok() { cleanup = released; }
    }
    built.and_then(|()| cleanup).map(|()| result)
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
        // The caller releases every returned handle, so hand back an owned
        // retain rather than the borrowed replacement cell itself.
        return Ok(vec![values.retain(replacement)?]);
    }

    let len = values.array_len(replacement)?;
    let mut inserted = Vec::with_capacity(len);
    for position in 0..len {
        let key = values.array_iter_key(replacement, position)?;
        let value = values.array_get(replacement, key);
        // The iteration key is a temporary owner; the copied value keeps its own ref.
        let released = values.release(key);
        inserted.push(value.and_then(|value| released.map(|()| value))?);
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
    // Insertion retains the entries, so every temporary key and copied value lease
    // is retired after the rebuild. Inserted values are borrowed inputs and are
    // not collected; the assoc branch aliases target_key with source_key for
    // preserved keys, so each cell is retired exactly once.
    let mut operands = Vec::new();
    if eval_array_splice_remaining_keys_are_int(array, start, end, len, values)? {
        let mut result = values.array_new(new_len)?;
        let built: Result<(), EvalStatus> = (|| {
            let mut target = 0_i64;
            for position in 0..start {
                let key = values.array_iter_key(array, position)?;
                operands.push(key);
                let value = values.array_get(array, key)?;
                operands.push(value);
                let target_key = values.int(target)?;
                operands.push(target_key);
                target = target.checked_add(1).ok_or(EvalStatus::RuntimeFatal)?;
                result = values.array_set(result, target_key, value)?;
            }
            for value in inserted {
                let target_key = values.int(target)?;
                operands.push(target_key);
                target = target.checked_add(1).ok_or(EvalStatus::RuntimeFatal)?;
                result = values.array_set(result, target_key, *value)?;
            }
            for position in end..len {
                let key = values.array_iter_key(array, position)?;
                operands.push(key);
                let value = values.array_get(array, key)?;
                operands.push(value);
                let target_key = values.int(target)?;
                operands.push(target_key);
                target = target.checked_add(1).ok_or(EvalStatus::RuntimeFatal)?;
                result = values.array_set(result, target_key, value)?;
            }
            Ok(())
        })();
        let mut cleanup = Ok(());
        for operand in operands {
            let released = values.release(operand);
            if cleanup.is_ok() { cleanup = released; }
        }
        return built.and_then(|()| cleanup).map(|()| result);
    }

    let mut result = values.assoc_new(new_len)?;
    let built: Result<(), EvalStatus> = (|| {
        let mut next_int_key = 0_i64;
        for position in 0..start {
            let source_key = values.array_iter_key(array, position)?;
            operands.push(source_key);
            let target_key = if values.type_tag(source_key)? == EVAL_TAG_INT {
                let key = values.int(next_int_key)?;
                operands.push(key);
                next_int_key = next_int_key
                    .checked_add(1)
                    .ok_or(EvalStatus::RuntimeFatal)?;
                key
            } else {
                source_key
            };
            let value = values.array_get(array, source_key)?;
            operands.push(value);
            result = values.array_set(result, target_key, value)?;
        }
        for value in inserted {
            let target_key = values.int(next_int_key)?;
            operands.push(target_key);
            next_int_key = next_int_key
                .checked_add(1)
                .ok_or(EvalStatus::RuntimeFatal)?;
            result = values.array_set(result, target_key, *value)?;
        }
        for position in end..len {
            let source_key = values.array_iter_key(array, position)?;
            operands.push(source_key);
            let target_key = if values.type_tag(source_key)? == EVAL_TAG_INT {
                let key = values.int(next_int_key)?;
                operands.push(key);
                next_int_key = next_int_key
                    .checked_add(1)
                    .ok_or(EvalStatus::RuntimeFatal)?;
                key
            } else {
                source_key
            };
            let value = values.array_get(array, source_key)?;
            operands.push(value);
            result = values.array_set(result, target_key, value)?;
        }
        Ok(())
    })();
    let mut cleanup = Ok(());
    for operand in operands {
        let released = values.release(operand);
        if cleanup.is_ok() { cleanup = released; }
    }
    built.and_then(|()| cleanup).map(|()| result)
}

/// Returns true when every key in one source position range is integer-shaped.
pub(in crate::interpreter) fn eval_array_range_keys_are_int(
    array: RuntimeCellHandle,
    start: usize,
    end: usize,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    for position in start..end {
        let key = values.array_iter_key(array, position)?;
        // The iteration key is a temporary owner, retired on every path.
        let tag = values.type_tag(key);
        let released = values.release(key);
        if tag? != EVAL_TAG_INT {
            released?;
            return Ok(false);
        }
        released?;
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
        let key = values.array_iter_key(array, position)?;
        // The iteration key is a temporary owner, retired on every path.
        let tag = values.type_tag(key);
        let released = values.release(key);
        if tag? != EVAL_TAG_INT {
            released?;
            return Ok(false);
        }
        released?;
    }
    Ok(true)
}
