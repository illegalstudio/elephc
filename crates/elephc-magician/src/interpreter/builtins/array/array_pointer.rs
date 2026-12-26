//! Purpose:
//! Shared PHP internal array pointer state and moves behind `key`, `current`,
//! `next`, `prev`, `reset`, and `end`.
//!
//! Called from:
//! - `crate::interpreter::builtins::array` internal-pointer builtin owners.
//! - `crate::interpreter::builtins::array::mutating_dispatch`.
//! - `crate::interpreter::builtins::registry::dynamic_mutation`.
//!
//! Key details:
//! - The pointer is an ordinal over the array's iteration order, kept by the compiled
//!   runtime for each array table, so compiled code and `eval()` see the same one and
//!   copies, growth and `unset()` carry it as PHP does.
//! - PHP has exactly one invalid state: once the pointer runs off either end it
//!   stays invalid until `reset()`, `end()` or an append recovers it.
//! - The by-reference movers persist the moved cursor; by-value callable dispatch
//!   computes the same move over PHP's temporary copy and leaves the source alone.

use super::super::super::*;

/// Returns the addressable internal pointer position for one array cell, if any.
pub(in crate::interpreter) fn eval_array_pointer_position(
    array: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<usize>, EvalStatus> {
    let len = values.array_len(array)?;
    if len == 0 {
        return Ok(None);
    }
    Ok(Some(values.array_cursor(array)?).filter(|position| *position < len))
}

/// Returns the moved pointer ordinal and PHP-visible result for one internal pointer mover.
///
/// Running off either end answers the element count, which names no element until an append
/// puts one there.
pub(in crate::interpreter) fn eval_array_pointer_move(
    name: &str,
    array: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<(usize, RuntimeCellHandle), EvalStatus> {
    if !matches!(values.type_tag(array)?, EVAL_TAG_ARRAY | EVAL_TAG_ASSOC) {
        return Err(EvalStatus::RuntimeFatal);
    }
    let len = values.array_len(array)?;
    let position = eval_array_pointer_position(array, values)?;
    let moved = match name {
        "reset" => Some(0),
        "end" => len.checked_sub(1),
        "next" => position.and_then(|position| position.checked_add(1)),
        "prev" => position.and_then(|position| position.checked_sub(1)),
        _ => return Err(EvalStatus::UnsupportedConstruct),
    };
    let Some(moved) = moved.filter(|moved| *moved < len) else {
        let result = values.bool_value(false)?;
        return Ok((len, result));
    };
    let value = eval_array_pointer_value(array, moved, values)?;
    Ok((moved, value))
}

/// Gives a rebuilt array its source's internal pointer, as PHP's in-place mutation keeps it.
///
/// `removed` is the source position an `unset()` dropped: a pointer past it moves down with
/// the elements. Both arrays stay owned by the caller.
pub(in crate::interpreter) fn carry_array_pointer(
    source: RuntimeCellHandle,
    rebuilt: RuntimeCellHandle,
    removed: Option<usize>,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    if values.array_len(source)? == 0 || values.array_len(rebuilt)? == 0 {
        return Ok(());
    }
    let mut position = values.array_cursor(source)?;
    if removed.is_some_and(|removed| removed < position) {
        position -= 1;
    }
    if position > 0 {
        values.set_array_cursor(rebuilt, position)?;
    }
    Ok(())
}

/// Reads the array value stored at one internal pointer position.
fn eval_array_pointer_value(
    array: RuntimeCellHandle,
    position: usize,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let key = values.array_iter_key(array, position)?;
    values.array_get(array, key)
}

/// Evaluates direct by-reference internal pointer calls and stores the moved cursor.
pub(in crate::interpreter) fn eval_array_pointer_declared_call(
    name: &str,
    args: &[EvalCallArg],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [arg] = args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    let (array, target) =
        super::mutation::eval_array_mutation_lvalue_arg(arg, context, scope, values)?;
    let (position, result) = eval_array_pointer_move(name, array, values)?;
    if values.array_len(array)? == 0 || values.array_cursor(array)? == position {
        return Ok(result);
    }
    if matches!(
        target,
        EvalReferenceTarget::ArrayElement { .. }
            | EvalReferenceTarget::NestedArrayElement { .. }
            | EvalReferenceTarget::PersistentArrayElement { .. }
    ) {
        // An element shares its storage with every copy of the array holding it, so the
        // moved pointer goes to a copy of the element that is written back through it.
        let moved = values.array_clone_shallow(array)?;
        context.copy_array_metadata(array, moved);
        values.set_array_cursor(moved, position)?;
        eval_write_direct_ref_target(
            &target,
            moved,
            context,
            values,
            Some(ScopeCellOwnership::Owned),
        )?;
    } else {
        values.set_array_cursor(array, position)?;
    }
    Ok(result)
}

/// Evaluates by-value callable internal pointer calls without moving the source cursor.
pub(in crate::interpreter) fn eval_array_pointer_values_result(
    name: &str,
    evaluated_args: &[RuntimeCellHandle],
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [array] = evaluated_args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    super::array_pop::eval_warn_array_by_value(name, values)?;
    let (_position, result) = eval_array_pointer_move(name, *array, values)?;
    Ok(result)
}
