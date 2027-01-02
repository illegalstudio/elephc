//! Purpose:
//! Declarative eval registry entry for `array_pop`.
//!
//! Called from:
//! - `crate::interpreter::builtins::array`.
//!
//! Key details:
//! - Direct calls stay on the source-sensitive by-reference path.

use super::super::super::*;

eval_builtin! {
    contract: "array_pop",
    area: Array,
    direct: none,
    values: ArrayMutating,
}
/// Dispatches by-value callable eval calls for the `array_pop` array mutator.
pub(in crate::interpreter) fn eval_array_pop_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    _context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [array] = evaluated_args else { return Err(EvalStatus::RuntimeFatal); };
    eval_warn_array_by_value("array_pop", values)?;
    eval_array_pop_shift_value_result("array_pop", *array, values)
}

/// Emits the standard by-value warning for array mutator callable calls.
pub(in crate::interpreter) fn eval_warn_array_by_value(
    name: &str,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    values.warning(&format!(
        "{name}(): Argument #1 ($array) must be passed by reference, value given"
    ))
}

/// Returns the value produced by `array_pop()` / `array_shift()` without mutating the source.
pub(in crate::interpreter) fn eval_array_pop_shift_value_result(
    name: &str,
    array: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if !matches!(values.type_tag(array)?, EVAL_TAG_ARRAY | EVAL_TAG_ASSOC) {
        return Err(EvalStatus::RuntimeFatal);
    }
    let len = values.array_len(array)?;
    if len == 0 {
        return values.null();
    }
    let position = match name {
        "array_pop" => len - 1,
        "array_shift" => 0,
        _ => return Err(EvalStatus::UnsupportedConstruct),
    };
    let key = values.array_iter_key(array, position)?;
    values.array_get(array, key)
}

/// Builds the return value plus replacement array for direct pop/shift write-back.
pub(in crate::interpreter) fn eval_array_pop_shift_replacement(
    name: &str,
    array: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<(RuntimeCellHandle, RuntimeCellHandle), EvalStatus> {
    let len = values.array_len(array)?;
    let tag = values.type_tag(array)?;
    if len == 0 {
        let replacement = match tag {
            EVAL_TAG_ARRAY => values.array_new(0)?,
            EVAL_TAG_ASSOC => values.assoc_new(0)?,
            _ => return Err(EvalStatus::RuntimeFatal),
        };
        return Ok((values.null()?, replacement));
    }

    let removed_position = match name {
        "array_pop" => len - 1,
        "array_shift" => 0,
        _ => return Err(EvalStatus::UnsupportedConstruct),
    };
    let removed_key = values.array_iter_key(array, removed_position)?;
    // The iteration key is a temporary owner; the removed value keeps its own ref
    // and is returned to the caller as the call result.
    let removed = values.array_get(array, removed_key);
    let released = values.release(removed_key);
    let removed_value = removed.and_then(|value| released.map(|()| value))?;
    let replacement = match tag {
        EVAL_TAG_ARRAY => {
            eval_array_pop_shift_indexed_replacement(array, removed_position, len, values)?
        }
        EVAL_TAG_ASSOC => {
            eval_array_pop_shift_assoc_replacement(name, array, removed_position, len, values)?
        }
        _ => return Err(EvalStatus::RuntimeFatal),
    };
    Ok((removed_value, replacement))
}

/// Rebuilds an indexed array after removing one position and reindexing values.
pub(in crate::interpreter) fn eval_array_pop_shift_indexed_replacement(
    array: RuntimeCellHandle,
    removed_position: usize,
    len: usize,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let mut result = values.array_new(len.saturating_sub(1))?;
    // Insertion retains the entries, so every temporary key and copied value lease
    // is retired after the rebuild — the same contract the assoc push builder applies.
    let mut operands = Vec::new();
    let built: Result<(), EvalStatus> = (|| {
        let mut target = 0_i64;
        for position in 0..len {
            if position == removed_position {
                continue;
            }
            let source_key = values.array_iter_key(array, position)?;
            operands.push(source_key);
            let value = values.array_get(array, source_key)?;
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
    built.and_then(|()| cleanup).map(|()| result)
}

/// Rebuilds an associative array after pop/shift, preserving PHP key behavior.
pub(in crate::interpreter) fn eval_array_pop_shift_assoc_replacement(
    name: &str,
    array: RuntimeCellHandle,
    removed_position: usize,
    len: usize,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if name == "array_shift"
        && eval_array_remaining_keys_are_int(array, removed_position, len, values)?
    {
        return eval_array_pop_shift_indexed_replacement(array, removed_position, len, values);
    }

    let mut result = values.assoc_new(len.saturating_sub(1))?;
    // Insertion retains the entries, so every temporary key and copied value lease
    // is retired after the rebuild. target_key aliases source_key for preserved
    // keys, so each cell is retired exactly once.
    let mut operands = Vec::new();
    let built: Result<(), EvalStatus> = (|| {
        let mut next_int_key = 0_i64;
        for position in 0..len {
            if position == removed_position {
                continue;
            }
            let source_key = values.array_iter_key(array, position)?;
            operands.push(source_key);
            let target_key = if name == "array_shift" && values.type_tag(source_key)? == EVAL_TAG_INT {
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

/// Returns true when every remaining key is an integer after removing one element.
pub(in crate::interpreter) fn eval_array_remaining_keys_are_int(
    array: RuntimeCellHandle,
    removed_position: usize,
    len: usize,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    for position in 0..len {
        if position == removed_position {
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

/// Evaluates direct by-reference `array_pop()` / `array_shift()` calls and writes back the array.
pub(in crate::interpreter) fn eval_array_pop_shift_declared_call(
    name: &str,
    args: &[EvalCallArg],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [arg] = args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    let (array, target) = super::mutation::eval_array_mutation_lvalue_arg(arg, context, scope, values)?;

    let outcome: Result<RuntimeCellHandle, EvalStatus> = (|| {
        let (result, replacement) = eval_array_pop_shift_replacement(name, array, values)?;
        eval_write_direct_ref_target(&target, replacement, context, values, None)?;
        Ok(result)
    })();
    // The lvalue read owns its handle when the argument is an array element (a root
    // variable reads as a storage borrow, which release_expr_result skips), so the
    // handle is released here on every path once the write-back no longer needs it.
    // The write-back target captured the evaluated index cells, retired here too.
    let released = release_expr_result(array, context, values)
        .and_then(|()| super::mutation::release_direct_ref_target_cells(&target, context, values));
    outcome.and_then(|result| released.map(|()| result))
}
