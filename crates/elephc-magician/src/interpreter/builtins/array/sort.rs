//! Purpose:
//! Declarative eval registry entry for `sort`, and the comparisons of the array ordering builtins
//! that take no user callback.
//!
//! Called from:
//! - `crate::interpreter::builtins::array`.
//!
//! Key details:
//! - Direct calls stay on the source-sensitive by-reference path.

use std::cmp::Ordering;

use super::super::super::*;
use super::key_sort_flags::{
    EvalKeySortMode, eval_key_sort_compare, eval_key_sort_mode, eval_strnatcmp,
};
use super::sort_entries::{EvalSortKeys, EvalSorted, eval_reordered_array, eval_sorted_array};

eval_builtin! {
    contract: "sort",
    area: Array,
    direct: none,
    values: ArrayMutating,
}
/// Dispatches by-value callable eval calls for the `sort` array mutator.
pub(in crate::interpreter) fn eval_sort_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    _context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [array] = evaluated_args else { return Err(EvalStatus::RuntimeFatal); };
    super::array_pop::eval_warn_array_by_value("sort", values)?;
    eval_array_sort_value_result(*array, values)
}

/// Returns the dynamic callable result for by-value array ordering calls.
pub(in crate::interpreter) fn eval_array_sort_value_result(
    array: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if !matches!(values.type_tag(array)?, EVAL_TAG_ARRAY | EVAL_TAG_ASSOC) {
        return Err(EvalStatus::RuntimeFatal);
    }
    values.bool_value(true)
}

/// Builds the sorted replacement array for eval array ordering builtins.
///
/// A descending sort negates the answer instead of swapping the operands, as PHP does: the two
/// differ for values that are not comparable, where both operand orders answer "greater".
pub(in crate::interpreter) fn eval_array_sort_replacement(
    name: &str,
    array: RuntimeCellHandle,
    flags: i64,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<EvalSorted, EvalStatus> {
    match name {
        "sort" => eval_sorted_array(array, EvalSortKeys::Reindex, values, |left, right, threw, values| {
            eval_sort_value_compare(left.value, right.value, threw, values)
        }),
        "rsort" => eval_sorted_array(array, EvalSortKeys::Reindex, values, |left, right, threw, values| {
            Ok(eval_sort_value_compare(left.value, right.value, threw, values)?.reverse())
        }),
        "asort" => eval_sorted_array(array, EvalSortKeys::Preserve, values, |left, right, threw, values| {
            eval_sort_value_compare(left.value, right.value, threw, values)
        }),
        "arsort" => eval_sorted_array(array, EvalSortKeys::Preserve, values, |left, right, threw, values| {
            Ok(eval_sort_value_compare(left.value, right.value, threw, values)?.reverse())
        }),
        "ksort" | "krsort" => eval_array_key_sort_replacement(array, flags, name == "krsort", values),
        "natsort" | "natcasesort" => {
            let fold_case = name == "natcasesort";
            // The latest left operand's string: PHP keeps it when the right one then throws.
            let mut converted: Option<(usize, Vec<u8>)> = None;
            eval_sorted_array(array, EvalSortKeys::Preserve, values, |left, right, threw, values| {
                let bytes = match converted.take() {
                    Some((position, bytes)) if threw && position == left.position => bytes,
                    _ => eval_sort_string_bytes(left.value, threw, context, values)?,
                };
                converted = Some((left.position, bytes));
                let right = eval_sort_string_bytes(right.value, threw, context, values)?;
                let left = converted.as_ref().map_or(&[][..], |(_, bytes)| bytes);
                Ok(eval_strnatcmp(left, &right, fold_case))
            })
        }
        "shuffle" => eval_reordered_array(array, EvalSortKeys::Reindex, values, |entries, _| {
            for index in (1..entries.len()).rev() {
                let swap_with = (eval_random_u128() % ((index + 1) as u128)) as usize;
                entries.swap(index, swap_with);
            }
            Ok(())
        })
        .map(|array| EvalSorted { array, threw: false }),
        _ => Err(EvalStatus::UnsupportedConstruct),
    }
}

/// Orders an array by its keys under the comparison PHP's `$flags` selected.
///
/// `SORT_REGULAR` goes through the runtime's native key comparator, so mixed integer and
/// non-numeric string keys sort exactly as in compiled code.
fn eval_array_key_sort_replacement(
    array: RuntimeCellHandle,
    flags: i64,
    descending: bool,
    values: &mut impl RuntimeValueOps,
) -> Result<EvalSorted, EvalStatus> {
    let mode = eval_key_sort_mode(flags);
    eval_sorted_array(array, EvalSortKeys::Preserve, values, |left, right, _, values| {
        let order = if mode == EvalKeySortMode::Regular {
            values.regular_key_compare(left.key, right.key)?.cmp(&0)
        } else {
            eval_key_sort_compare(mode, left.key, right.key, values)?
        };
        Ok(if descending { order.reverse() } else { order })
    })
}

/// Orders two values like PHP's `<=>`, except that enum cases go to the end of the array.
///
/// PHP adds that exception to its sorting functions only: an enum case is not comparable with
/// anything but itself and null, which would leave its place to the comparison schedule.
/// After a comparison `threw`, no `__toString()` or error handler runs, and PHP then ranks
/// the object above the string.
fn eval_sort_value_compare(
    left: RuntimeCellHandle,
    right: RuntimeCellHandle,
    threw: bool,
    values: &mut impl RuntimeValueOps,
) -> Result<Ordering, EvalStatus> {
    if threw {
        match (values.type_tag(left)?, values.type_tag(right)?) {
            (EVAL_TAG_OBJECT, EVAL_TAG_STRING) => return Ok(Ordering::Greater),
            (EVAL_TAG_STRING, EVAL_TAG_OBJECT) => return Ok(Ordering::Less),
            _ => {}
        }
    }
    // The comparison walks containers, where it must not reach user code either.
    values.set_compare_skips_to_string(threw);
    let result = values.spaceship(left, right);
    values.set_compare_skips_to_string(false);
    let result = result?;
    let order = values.raw_value_word(result).map(|word| (word as i64).cmp(&0));
    let released = values.release(result);
    let order = order?;
    released?;
    if order != Ordering::Greater || !eval_sort_is_enum_case(right, values)? {
        return Ok(order);
    }
    if eval_sort_is_enum_case(left, values)? {
        return Ok(values.object_identity(left)?.cmp(&values.object_identity(right)?));
    }
    Ok(Ordering::Less)
}

/// Reports whether a value is a case of a compiled or eval-declared enum.
fn eval_sort_is_enum_case(
    value: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    Ok(values.type_tag(value)? == EVAL_TAG_OBJECT && values.object_is_enum_case(value)?)
}

/// Converts one value to the string `natsort()` compares, running `__toString()` on an object.
fn eval_sort_string_bytes(
    value: RuntimeCellHandle,
    threw: bool,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Vec<u8>, EvalStatus> {
    // PHP compares an object it can no longer convert as the empty string, and an array as
    // "Array" without warning, since the warning would reach a user error handler.
    if threw {
        match values.type_tag(value)? {
            EVAL_TAG_OBJECT => return Ok(Vec::new()),
            EVAL_TAG_ARRAY | EVAL_TAG_ASSOC => return Ok(b"Array".to_vec()),
            _ => {}
        }
    }
    // The native string cast would warn outside any exception boundary, so warn here instead.
    if matches!(values.type_tag(value)?, EVAL_TAG_ARRAY | EVAL_TAG_ASSOC) {
        values.warning("Warning: Array to string conversion\n")?;
        return Ok(b"Array".to_vec());
    }
    let string = eval_string_context_value(value, context, values)?;
    let bytes = values.string_bytes(string);
    // Only an object produces a string of its own; every other value comes back unchanged.
    let released = if string == value { Ok(()) } else { release_expr_result(string, context, values) };
    let bytes = bytes?;
    released?;
    Ok(bytes)
}

/// Evaluates direct by-reference array ordering calls and writes back the array.
///
/// The arguments stay owned until the write is done, so a comparison can replace the variable,
/// property or element that holds the array.
pub(in crate::interpreter) fn eval_array_sort_declared_call(
    name: &str,
    args: &[EvalCallArg],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let modes = CallArgumentModes::for_builtin(name);
    with_eval_call_arguments_with_modes(args, &modes, context, scope, values, |args, context, _, values| {
        eval_dynamic_array_sort_call(name, &args, context, values)?.ok_or(EvalStatus::RuntimeFatal)
    })
}
