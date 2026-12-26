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
/// the elements. A source other arrays still share is separated first, as PHP's duplicate is,
/// which rewinds a pointer past the end. Both arrays stay owned by the caller.
pub(in crate::interpreter) fn carry_array_pointer(
    source: RuntimeCellHandle,
    rebuilt: RuntimeCellHandle,
    removed: Option<usize>,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    if values.array_len(source)? == 0 || values.array_len(rebuilt)? == 0 {
        return Ok(());
    }
    values.separate_array_cursor(source)?;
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
    let value = values.array_get(array, key);
    values.release(key)?;
    value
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
    if arg.is_spread() || !matches!(arg.name(), None | Some("array")) {
        return Err(EvalStatus::RuntimeFatal);
    }
    let (array, mut target) = eval_pointer_arg_value(arg.value(), context, scope, values)?;
    let moved = eval_move_pointer_argument(name, arg.value(), array, target.as_ref(), context, values);
    let released = release_reference_target_owners(target.as_mut(), context, values);
    let result = moved?;
    released?;
    Ok(result)
}

/// Moves the pointer of one evaluated argument and stores it back where the argument lives.
fn eval_move_pointer_argument(
    name: &str,
    argument: &EvalExpr,
    array: RuntimeCellHandle,
    target: Option<&EvalReferenceTarget>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if !matches!(values.type_tag(array)?, EVAL_TAG_ARRAY | EVAL_TAG_ASSOC) {
        let owned = matches!(argument, EvalExpr::ArrayGet { .. });
        return refuse_moved_element(name, array, owned, target, context, values);
    }
    let Some(target) = target else {
        // An element of an `ArrayAccess` object has no place to write: PHP moves the pointer of
        // the copy `offsetGet()` returned and drops it.
        if !matches!(argument, EvalExpr::ArrayGet { .. }) {
            return Err(EvalStatus::RuntimeFatal);
        }
        let copy = values.array_clone_shallow(array)?;
        context.copy_array_metadata(array, copy);
        values.separate_array_cursor(copy)?;
        let moved = eval_array_pointer_move(name, copy, values).map(|(_, result)| result);
        eval_release_value(context, values, copy)?;
        eval_release_value(context, values, array)?;
        return moved;
    };
    // An element is read as an owner of its own, which has to be given back; every other
    // target lends its array.
    if matches!(
        target,
        EvalReferenceTarget::ArrayElement { .. } | EvalReferenceTarget::NestedArrayElement { .. }
    ) {
        let moved = eval_array_element_pointer_call(name, array, target, context, values);
        values.release(array)?;
        return moved;
    }
    // An element of attached storage arrives as a cell of its own, which is given back
    // once the move is done.
    let owned_cell = matches!(argument, EvalExpr::ArrayGet { .. });
    // PHP separates the written array before it moves, so the move starts from the copy's
    // pointer: a shared one past the end has rewound.
    values.separate_array_cursor(array)?;
    let (position, result) = eval_array_pointer_move(name, array, values)?;
    if values.array_len(array)? != 0 && values.array_cursor(array)? != position {
        values.set_array_cursor(array, position)?;
    }
    if owned_cell {
        values.release(array)?;
    }
    Ok(result)
}

/// Refuses an argument that is not an array. PHP creates a missing one as null first.
/// `owned` says whether `held` is an element read that has to be given back.
fn refuse_moved_element(
    name: &str,
    held: RuntimeCellHandle,
    owned: bool,
    target: Option<&EvalReferenceTarget>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let tag = values.type_tag(held)?;
    if let Some(target) = target.filter(|_| tag == EVAL_TAG_NULL) {
        let null = values.null()?;
        eval_write_direct_ref_target(target, null, context, values, Some(ScopeCellOwnership::Owned))?;
    }
    let given = match tag {
        EVAL_TAG_NULL => "null",
        EVAL_TAG_INT => "int",
        EVAL_TAG_FLOAT => "float",
        EVAL_TAG_STRING => "string",
        EVAL_TAG_BOOL if values.truthy(held)? => "true",
        EVAL_TAG_BOOL => "false",
        _ => "object",
    };
    if owned {
        values.release(held)?;
    }
    eval_throw_type_error(
        &format!("{name}(): Argument #1 ($array) must be of type array, {given} given"),
        context,
        values,
    )
}

/// Moves the pointer of an array held in another array.
///
/// An element shares its storage with every copy of the array holding it, and sharing can sit
/// at any level. Writing a copy of the element back separates every level, after which the
/// caller's owner of the original is its only one unless something else still holds it. The
/// moved pointer goes to a further copy, written back the same way.
fn eval_array_element_pointer_call(
    name: &str,
    held: RuntimeCellHandle,
    target: &EvalReferenceTarget,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let owned = Some(ScopeCellOwnership::Owned);
    let separated = values.array_clone_shallow(held)?;
    context.copy_array_metadata(held, separated);
    eval_write_direct_ref_target(target, separated, context, values, owned)?;
    let (cell_owners, storage_owners) = values.owner_counts(held)?;
    let shared = cell_owners > 1 || storage_owners > 1;
    let cursor = values.array_cursor(held)?;
    let source = values.array_clone_shallow(held)?;
    context.copy_array_metadata(held, source);
    let start = if shared && cursor >= values.array_len(held)? { 0 } else { cursor };
    values.set_array_cursor(source, start)?;
    let (position, result) = eval_array_pointer_move(name, source, values)?;
    if values.array_len(source)? != 0 {
        values.set_array_cursor(source, position)?;
    }
    eval_write_direct_ref_target(target, source, context, values, owned)?;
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
