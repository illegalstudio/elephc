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

use crate::interpreter::runtime_ops::object_operators::{has_comparison_handler, numeric_cast};

use super::super::super::*;
use super::key_sort_flags::{
    EvalKeySortMode, eval_key_sort_compare, eval_key_sort_mode, eval_sort_bytes_compare,
    eval_strnatcmp,
};
use super::sort_entries::{
    EvalSortEntry, EvalSortKeys, EvalSorted, eval_reordered_array, eval_sorted_array,
    eval_with_current_value,
};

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
    let ([array] | [array, _]) = evaluated_args else {
        return Err(EvalStatus::RuntimeFatal);
    };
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
    let mode = eval_key_sort_mode(flags);
    if mode != EvalKeySortMode::Regular && matches!(name, "sort" | "rsort" | "asort" | "arsort") {
        return eval_flagged_value_sort(name, array, mode, context, values);
    }
    match name {
        "sort" => eval_sorted_array(array, EvalSortKeys::Reindex, values, |left, right, threw, values| {
            eval_sort_regular_compare(array, left, right, threw, context, values)
        }),
        "rsort" => eval_sorted_array(array, EvalSortKeys::Reindex, values, |left, right, threw, values| {
            Ok(eval_sort_regular_compare(array, left, right, threw, context, values)?.reverse())
        }),
        "asort" => eval_sorted_array(array, EvalSortKeys::Preserve, values, |left, right, threw, values| {
            eval_sort_regular_compare(array, left, right, threw, context, values)
        }),
        "arsort" => eval_sorted_array(array, EvalSortKeys::Preserve, values, |left, right, threw, values| {
            Ok(eval_sort_regular_compare(array, left, right, threw, context, values)?.reverse())
        }),
        "ksort" | "krsort" => eval_array_key_sort_replacement(array, flags, name == "krsort", values),
        "natsort" | "natcasesort" => {
            let fold_case = name == "natcasesort";
            let mut converted = None;
            eval_sorted_array(array, EvalSortKeys::Preserve, values, |left, right, threw, values| {
                let (left, right) =
                    eval_sort_string_pair(array, left, right, threw, &mut converted, context, values)?;
                Ok(eval_strnatcmp(&left, &right, fold_case))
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

/// Orders an array by its values under a `$flags` comparison other than `SORT_REGULAR`.
fn eval_flagged_value_sort(
    name: &str,
    array: RuntimeCellHandle,
    mode: EvalKeySortMode,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<EvalSorted, EvalStatus> {
    let keys = if matches!(name, "asort" | "arsort") {
        EvalSortKeys::Preserve
    } else {
        EvalSortKeys::Reindex
    };
    let descending = matches!(name, "rsort" | "arsort");
    let mut converted = None;
    let mut converted_number = None;
    eval_sorted_array(array, keys, values, |left, right, threw, values| {
        let order = if mode == EvalKeySortMode::Numeric {
            let (left, right) = eval_sort_number_pair(
                array, left, right, threw, &mut converted_number, context, values)?;
            left.partial_cmp(&right).unwrap_or(Ordering::Greater)
        } else {
            let (left, right) =
                eval_sort_string_pair(array, left, right, threw, &mut converted, context, values)?;
            eval_sort_bytes_compare(mode, left, right)
        };
        Ok(if descending { order.reverse() } else { order })
    })
}

/// Converts both operands of a string comparison, left first.
///
/// `converted` keeps the left operand's string only when the right one then throws: the
/// comparison runs again and PHP compares the string it already had. No other comparison
/// reuses it.
fn eval_sort_string_pair(
    array: RuntimeCellHandle,
    left: &EvalSortEntry,
    right: &EvalSortEntry,
    threw: bool,
    converted: &mut Option<(usize, Vec<u8>)>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(Vec<u8>, Vec<u8>), EvalStatus> {
    let bytes = match converted.take() {
        Some((position, bytes)) if position == left.position => bytes,
        _ => eval_sort_string_bytes(left.value, threw, context, values)?,
    };
    match eval_with_current_value(array, right, values, |value, values| {
        eval_sort_string_bytes(value, threw, context, values)
    }) {
        Ok(right) => Ok((bytes, right)),
        Err(error) => {
            *converted = Some((left.position, bytes));
            Err(error)
        }
    }
}

/// Converts both operands of a numeric comparison, left first.
///
/// `converted` keeps the left operand's number only when the right one then throws, as
/// `eval_sort_string_pair` does for strings.
fn eval_sort_number_pair(
    array: RuntimeCellHandle,
    left: &EvalSortEntry,
    right: &EvalSortEntry,
    threw: bool,
    converted: &mut Option<(usize, f64)>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(f64, f64), EvalStatus> {
    let number = match converted.take() {
        Some((position, number)) if position == left.position => number,
        _ => eval_sort_number(left.value, threw, context, values)?,
    };
    match eval_with_current_value(array, right, values, |value, values| {
        eval_sort_number(value, threw, context, values)
    }) {
        Ok(right) => Ok((number, right)),
        Err(error) => {
            *converted = Some((left.position, number));
            Err(error)
        }
    }
}

/// Converts one value to the double `SORT_NUMERIC` compares. An object with its own numeric
/// cast keeps it; PHP casts any other object to 1.0 with a warning, which is skipped once a
/// comparison `threw`, since it would reach an error handler.
fn eval_sort_number(
    value: RuntimeCellHandle,
    threw: bool,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<f64, EvalStatus> {
    let tag = values.type_tag(value)?;
    // A compiled closure has no numeric cast of its own.
    let is_closure = tag == EVAL_TAG_CALLABLE;
    let handled = if is_closure {
        None
    } else if tag == EVAL_TAG_OBJECT {
        match numeric_cast(values, value, elephc_builtin_contract::ObjectCast::Float)? {
            Some(number) => Some(number),
            None => eval_object_scalar_adapter(value, "__elephc_to_float", context, values)?,
        }
    } else {
        Some(values.cast_float(value)?)
    };
    if let Some(number) = handled {
        let word = values.raw_value_word(number);
        // A float comes back unchanged; anything else is a new cell this comparison owns.
        let released = if number == value { Ok(()) } else { values.release(number) };
        let word = word?;
        released?;
        return Ok(f64::from_bits(word));
    }
    if !threw {
        let class_name = if is_closure {
            "Closure".to_string()
        } else {
            let identity = values.object_identity(value)?;
            match context.dynamic_object_class_name(identity) {
                Some(class_name) => class_name.to_string(),
                None => {
                    let name = values.object_class_name(value)?;
                    let bytes = values.string_bytes(name);
                    values.release(name)?;
                    String::from_utf8_lossy(&bytes?).into_owned()
                }
            }
        };
        values.warning(&format!(
            "Warning: Object of class {class_name} could not be converted to float\n"
        ))?;
    }
    Ok(1.0)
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

/// Orders two entries under `SORT_REGULAR`, reading a reference again when the other operand's
/// `__toString()` or conversion notice has just rewritten it.
///
/// PHP converts the object and only then reads the string or number it is compared with, on
/// either side.
fn eval_sort_regular_compare(
    array: RuntimeCellHandle,
    left: &EvalSortEntry,
    right: &EvalSortEntry,
    threw: bool,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Ordering, EvalStatus> {
    for (object, other, object_is_left) in [(left, right, true), (right, left, false)] {
        let tag = values.type_tag(object.value)?;
        if threw || !other.referenced || !matches!(tag, EVAL_TAG_OBJECT | EVAL_TAG_CALLABLE) {
            continue;
        }
        let other_tag = values.type_tag(other.value)?;
        let converted = if tag == EVAL_TAG_OBJECT && has_comparison_handler(values, object.value)? {
            continue;
        } else if tag == EVAL_TAG_OBJECT
            && other_tag == EVAL_TAG_STRING
            && eval_object_has_to_string(object.value, context, values)?
        {
            eval_string_context_value(object.value, context, values)?
        } else if matches!(other_tag, EVAL_TAG_INT | EVAL_TAG_FLOAT)
            && !eval_sort_is_enum_case(object.value, values)?
        {
            // The native comparison raises PHP's notice; its order is of the old number.
            let (first, second) = if object_is_left {
                (object.value, other.value)
            } else {
                (other.value, object.value)
            };
            eval_sort_value_compare(first, second, threw, context, values)?;
            if other_tag == EVAL_TAG_INT { values.int(1)? } else { values.float(1.0)? }
        } else {
            continue;
        };
        let order = eval_with_current_value(array, other, values, |current, values| {
            if object_is_left {
                eval_sort_value_compare(converted, current, threw, context, values)
            } else {
                eval_sort_value_compare(current, converted, threw, context, values)
            }
        });
        let released = values.release(converted);
        let order = order?;
        return released.map(|()| order);
    }
    eval_sort_value_compare(left.value, right.value, threw, context, values)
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
    context: &mut ElephcEvalContext,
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
    // A later comparison can fail again (a recursive object, say): keep the first throwable.
    let first = if threw { context.take_pending_throw() } else { None };
    let result = values.spaceship(left, right);
    values.set_compare_skips_to_string(false);
    let second = match result {
        Err(EvalStatus::UncaughtThrowable) if threw => context.take_pending_throw(),
        _ => None,
    };
    if let Some(first) = first {
        context.set_pending_throw(first);
    }
    let result = match result {
        // As the compiled sort does, such a pair counts as equal and the sort goes on.
        Err(EvalStatus::UncaughtThrowable) if threw => {
            if let Some(second) = second {
                values.release(second)?;
            }
            return Ok(Ordering::Equal);
        }
        result => result?,
    };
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
            EVAL_TAG_OBJECT | EVAL_TAG_CALLABLE => return Ok(Vec::new()),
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
