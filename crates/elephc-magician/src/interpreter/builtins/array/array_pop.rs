//! Purpose:
//! Declarative eval registry entry for `array_pop`.
//!
//! Called from:
//! - `crate::interpreter::builtins::array`.
//!
//! Key details:
//! - Direct calls stay on the source-sensitive by-reference path.

use super::super::super::*;
use super::mutation::*;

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
    super::entries::eval_array_value_at(array, position, values)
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
    let removed_value = super::entries::eval_array_value_at(array, removed_position, values)?;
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
    let mut target = 0_i64;
    for position in 0..len {
        if position == removed_position {
            continue;
        }
        let index = target;
        target = target.checked_add(1).ok_or(EvalStatus::RuntimeFatal)?;
        result = super::entries::eval_array_copy_entry(result, array, position, |_| Ok(Some(index)), values)?;
    }
    Ok(result)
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
    let mut next_int_key = 0_i64;
    for position in 0..len {
        if position == removed_position {
            continue;
        }
        result = super::entries::eval_array_copy_entry(result, array, position, |tag| {
            if name != "array_shift" || tag != EVAL_TAG_INT {
                return Ok(None);
            }
            let index = next_int_key;
            next_int_key = next_int_key.checked_add(1).ok_or(EvalStatus::RuntimeFatal)?;
            Ok(Some(index))
        }, values)?;
    }
    Ok(result)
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
        if !super::entries::eval_array_key_is_int(array, position, values)? {
            return Ok(false);
        }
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
    with_eval_array_mutator_arguments(name, args, context, scope, values, |arguments, context, _, values| {
        let EvalArrayMutatorArguments { array, target, .. } = arguments;

        let (result, replacement) = eval_array_pop_shift_replacement(name, array, values)?;
        eval_write_direct_ref_target(&target, replacement, context, values, None)?;
        Ok(result)
    })
}
