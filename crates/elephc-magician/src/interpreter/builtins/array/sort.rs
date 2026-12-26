//! Purpose:
//! Declarative eval registry entry for `sort`.
//!
//! Called from:
//! - `crate::interpreter::builtins::array`.
//!
//! Key details:
//! - Direct calls stay on the source-sensitive by-reference path.

use super::super::super::*;
use super::mutation::release_cells;
use crate::interpreter::builtins::collection_builder::EvalArrayBuilder;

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

/// Sort key shape supported by eval's homogeneous array ordering implementation.
#[derive(Clone)]
pub(in crate::interpreter) enum EvalArraySortKey {
    Numeric(f64),
    Natural(Vec<u8>),
    String(Vec<u8>),
    Object,
}

/// One source array entry plus its precomputed ordering key.
pub(in crate::interpreter) struct EvalArraySortEntry {
    sort_key: EvalArraySortKey,
    source_key: RuntimeCellHandle,
    value: RuntimeCellHandle,
}

/// Builds the sorted replacement array for eval array ordering builtins.
pub(in crate::interpreter) fn eval_array_sort_replacement(
    name: &str,
    array: RuntimeCellHandle,
    flags: i64,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if name == "shuffle" {
        return eval_array_shuffle_replacement(array, values);
    }
    let mut entries = Vec::new();
    let result = eval_array_ordered_replacement(name, array, flags, &mut entries, values);
    let owners = entries.into_iter().flat_map(|entry| [entry.source_key, entry.value]);
    release_cells(result, owners, values)
}

/// Orders collected entries and copies them into a new array; the caller retires the entries.
fn eval_array_ordered_replacement(
    name: &str,
    array: RuntimeCellHandle,
    flags: i64,
    entries: &mut Vec<EvalArraySortEntry>,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match name {
        "krsort" | "ksort" => eval_array_key_sort_entries(array, entries, values)?,
        "natcasesort" => eval_array_natural_sort_entries(array, true, entries, values)?,
        "natsort" => eval_array_natural_sort_entries(array, false, entries, values)?,
        "arsort" | "asort" | "rsort" | "sort" => {
            eval_array_value_sort_entries(array, entries, values)?
        }
        _ => return Err(EvalStatus::UnsupportedConstruct),
    }
    if matches!(name, "ksort" | "krsort") {
        let mode = super::key_sort_flags::eval_key_sort_mode(flags);
        let descending = name == "krsort";
        if mode == super::key_sort_flags::EvalKeySortMode::Regular {
            eval_array_regular_key_sort_entries(entries, descending, values)?;
        } else {
            eval_array_flagged_key_sort_entries(entries, mode, descending, values)?;
        }
    } else {
        eval_array_value_sort_entries_stable(
            entries,
            matches!(name, "arsort" | "rsort"),
            values,
        )?;
    }

    if matches!(
        name,
        "arsort" | "asort" | "krsort" | "ksort" | "natcasesort" | "natsort"
    ) {
        return eval_array_preserve_key_sort_result(entries, values);
    }
    eval_array_reindex_sort_result(entries, values)
}

/// Stably orders eval array keys through the runtime's native key comparator.
///
/// Using the runtime comparison keeps `SORT_REGULAR` behavior aligned with AOT
/// for mixed integer/non-numeric-string keys instead of imposing a tag rank.
pub(in crate::interpreter) fn eval_array_regular_key_sort_entries(
    entries: &mut [EvalArraySortEntry],
    descending: bool,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    for pass in 0..entries.len() {
        let upper = entries.len().saturating_sub(pass + 1);
        for index in 0..upper {
            let comparison = values.regular_key_compare(
                entries[index].source_key,
                entries[index + 1].source_key,
            )?;
            if (descending && comparison < 0) || (!descending && comparison > 0) {
                entries.swap(index, index + 1);
            }
        }
    }
    Ok(())
}

/// Stably orders eval array keys under the comparison PHP's `$flags` selected.
///
/// The pass mirrors `eval_array_regular_key_sort_entries`: a comparison that needs `values`
/// cannot run inside `slice::sort_by`, and swapping only on a strict inversion keeps equal keys
/// in their insertion order, which is what PHP's stable sort does in both directions.
pub(in crate::interpreter) fn eval_array_flagged_key_sort_entries(
    entries: &mut [EvalArraySortEntry],
    mode: super::key_sort_flags::EvalKeySortMode,
    descending: bool,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    for pass in 0..entries.len() {
        let upper = entries.len().saturating_sub(pass + 1);
        for index in 0..upper {
            let comparison = super::key_sort_flags::eval_key_sort_compare(
                mode,
                entries[index].source_key,
                entries[index + 1].source_key,
                values,
            )?;
            let inverted = if descending {
                comparison == std::cmp::Ordering::Less
            } else {
                comparison == std::cmp::Ordering::Greater
            };
            if inverted {
                entries.swap(index, index + 1);
            }
        }
    }
    Ok(())
}

/// Builds a shuffled, reindexed replacement array for `shuffle()`.
pub(in crate::interpreter) fn eval_array_shuffle_replacement(
    array: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let len = values.array_len(array)?;
    let mut elements = Vec::with_capacity(len);
    let result = (|| {
        for position in 0..len {
            elements.push(values.array_iter_value(array, position)?);
        }
        for index in (1..elements.len()).rev() {
            let swap_with = (eval_random_u128() % ((index + 1) as u128)) as usize;
            elements.swap(index, swap_with);
        }
        eval_array_from_values(&elements, values)
    })();
    release_cells(result, elements, values)
}

/// Builds an indexed array that retains each borrowed value in order.
pub(super) fn eval_array_from_values(
    elements: &[RuntimeCellHandle],
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let mut result = EvalArrayBuilder::indexed(values, elements.len())?;
    for (index, value) in elements.iter().enumerate() {
        result.index(index, |values| values.retain(*value))?;
    }
    Ok(result.finish())
}

/// Builds an indexed result for `sort()` / `rsort()` after value ordering.
fn eval_array_reindex_sort_result(
    entries: &[EvalArraySortEntry],
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let elements = entries.iter().map(|entry| entry.value).collect::<Vec<_>>();
    eval_array_from_values(&elements, values)
}

/// Builds a key-preserving associative result after value or key ordering.
fn eval_array_preserve_key_sort_result(
    entries: &[EvalArraySortEntry],
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_array_from_entries(entries.iter().map(|entry| (entry.source_key, entry.value)), values)
}

/// Builds a hash that retains each borrowed key and value in order.
pub(super) fn eval_array_from_entries(
    entries: impl ExactSizeIterator<Item = (RuntimeCellHandle, RuntimeCellHandle)>,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let mut result = EvalArrayBuilder::assoc(values, entries.len())?;
    for (key, value) in entries {
        result.entry(|values| values.retain(value), |values, _| values.retain(key))?;
    }
    Ok(result.finish())
}

/// Reads one source entry into `entries` first, so later failures still retire its owners.
fn eval_array_push_sort_entry(
    array: RuntimeCellHandle,
    position: usize,
    entries: &mut Vec<EvalArraySortEntry>,
    values: &mut impl RuntimeValueOps,
    sort_key: impl FnOnce(&EvalArraySortEntry) -> RuntimeCellHandle,
    natural: Option<bool>,
) -> Result<(), EvalStatus> {
    let source_key = values.array_iter_key(array, position)?;
    let value = match values.array_iter_value(array, position) {
        Ok(value) => value,
        Err(status) => return release_cells(Err(status), [source_key], values),
    };
    entries.push(EvalArraySortEntry { sort_key: EvalArraySortKey::Object, source_key, value });
    let entry = entries.last_mut().expect("entry was just pushed");
    let compared = sort_key(entry);
    entry.sort_key = match natural {
        Some(fold_case) => eval_array_natural_sort_key(compared, fold_case, values)?,
        None => eval_array_sort_key(compared, values)?,
    };
    Ok(())
}

/// Collects values and comparable value-sort keys from one eval array.
fn eval_array_value_sort_entries(
    array: RuntimeCellHandle,
    entries: &mut Vec<EvalArraySortEntry>,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let len = values.array_len(array)?;
    let mut expects_numeric = None;

    for position in 0..len {
        eval_array_push_sort_entry(array, position, entries, values, |entry| entry.value, None)?;
        let is_numeric = match entries[position].sort_key {
            EvalArraySortKey::Numeric(_) => Some(true),
            // Internal value objects participate through their operator adapter, so they
            // must not force the scalar numeric/string homogeneity guard.
            EvalArraySortKey::Object => None,
            _ => Some(false),
        };
        if let Some(is_numeric) = is_numeric {
            match expects_numeric {
                Some(expected) if expected != is_numeric => return Err(EvalStatus::RuntimeFatal),
                Some(_) => {}
                None => expects_numeric = Some(is_numeric),
            }
        }
    }

    Ok(())
}

/// Stably orders value-sorted entries, dispatching internal objects through their adapter.
fn eval_array_value_sort_entries_stable(
    entries: &mut [EvalArraySortEntry],
    descending: bool,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    for pass in 0..entries.len() {
        let upper = entries.len().saturating_sub(pass + 1);
        for index in 0..upper {
            let comparison = eval_array_value_sort_cmp(
                &entries[index],
                &entries[index + 1],
                values,
            )?;
            let comparison = if descending { -comparison } else { comparison };
            if comparison > 0 {
                entries.swap(index, index + 1);
            }
        }
    }
    Ok(())
}

/// Compares two value-sort entries, using the object operator contract when either is an object.
fn eval_array_value_sort_cmp(
    left: &EvalArraySortEntry,
    right: &EvalArraySortEntry,
    values: &mut impl RuntimeValueOps,
) -> Result<i64, EvalStatus> {
    if matches!(left.sort_key, EvalArraySortKey::Object)
        || matches!(right.sort_key, EvalArraySortKey::Object)
    {
        let result = values.spaceship(left.value, right.value)?;
        let comparison = values.raw_value_word(result)? as i64;
        values.release(result)?;
        return Ok(comparison);
    }
    Ok(match eval_array_sort_key_cmp(&left.sort_key, &right.sort_key) {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    })
}

/// Collects values and natural-sort keys from one eval array.
fn eval_array_natural_sort_entries(
    array: RuntimeCellHandle,
    case_insensitive: bool,
    entries: &mut Vec<EvalArraySortEntry>,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let len = values.array_len(array)?;
    let mut expects_numeric = None;

    for position in 0..len {
        eval_array_push_sort_entry(
            array, position, entries, values, |entry| entry.value, Some(case_insensitive),
        )?;
        let is_numeric = matches!(entries[position].sort_key, EvalArraySortKey::Numeric(_));
        match expects_numeric {
            Some(expected) if expected != is_numeric => return Err(EvalStatus::RuntimeFatal),
            Some(_) => {}
            None => expects_numeric = Some(is_numeric),
        }
    }

    Ok(())
}

/// Collects values and comparable key-sort keys from one eval array.
fn eval_array_key_sort_entries(
    array: RuntimeCellHandle,
    entries: &mut Vec<EvalArraySortEntry>,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let len = values.array_len(array)?;

    for position in 0..len {
        eval_array_push_sort_entry(array, position, entries, values, |entry| entry.source_key, None)?;
    }

    Ok(())
}

/// Converts one scalar eval value into a natural-sort key.
pub(in crate::interpreter) fn eval_array_natural_sort_key(
    value: RuntimeCellHandle,
    case_insensitive: bool,
    values: &mut impl RuntimeValueOps,
) -> Result<EvalArraySortKey, EvalStatus> {
    match values.type_tag(value)? {
        EVAL_TAG_INT | EVAL_TAG_FLOAT => {
            Ok(EvalArraySortKey::Numeric(eval_float_value(value, values)?))
        }
        EVAL_TAG_STRING => {
            let mut bytes = values.string_bytes(value)?;
            if case_insensitive {
                bytes.make_ascii_lowercase();
            }
            Ok(EvalArraySortKey::Natural(bytes))
        }
        _ => Err(EvalStatus::RuntimeFatal),
    }
}

/// Converts one scalar eval value into a homogeneous sort key.
pub(in crate::interpreter) fn eval_array_sort_key(
    value: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<EvalArraySortKey, EvalStatus> {
    match values.type_tag(value)? {
        EVAL_TAG_INT | EVAL_TAG_FLOAT => {
            Ok(EvalArraySortKey::Numeric(eval_float_value(value, values)?))
        }
        EVAL_TAG_STRING => {
            let bytes = values.string_bytes(value)?;
            match eval_array_numeric_string_sort_key(&bytes) {
                Some(value) => Ok(EvalArraySortKey::Numeric(value)),
                None => Ok(EvalArraySortKey::String(bytes)),
            }
        }
        EVAL_TAG_OBJECT => Ok(EvalArraySortKey::Object),
        _ => Err(EvalStatus::RuntimeFatal),
    }
}

/// Parses one PHP numeric string into the numeric sort domain when possible.
pub(in crate::interpreter) fn eval_array_numeric_string_sort_key(bytes: &[u8]) -> Option<f64> {
    if !eval_is_numeric_string(bytes) {
        return None;
    }
    std::str::from_utf8(bytes).ok()?.parse::<f64>().ok()
}

/// Compares two precomputed eval sort keys.
pub(in crate::interpreter) fn eval_array_sort_key_cmp(
    left: &EvalArraySortKey,
    right: &EvalArraySortKey,
) -> std::cmp::Ordering {
    match (left, right) {
        (EvalArraySortKey::Numeric(left), EvalArraySortKey::Numeric(right)) => {
            left.partial_cmp(right).unwrap_or(std::cmp::Ordering::Equal)
        }
        (EvalArraySortKey::Natural(left), EvalArraySortKey::Natural(right)) => {
            eval_natural_bytes_cmp(left, right)
        }
        (EvalArraySortKey::String(left), EvalArraySortKey::String(right)) => left.cmp(right),
        (EvalArraySortKey::Object, EvalArraySortKey::Object) => std::cmp::Ordering::Equal,
        _ => eval_array_sort_key_rank(left).cmp(&eval_array_sort_key_rank(right)),
    }
}

/// Returns a deterministic rank for mixed key-sort domains.
pub(in crate::interpreter) fn eval_array_sort_key_rank(key: &EvalArraySortKey) -> u8 {
    match key {
        EvalArraySortKey::Numeric(_) => 0,
        EvalArraySortKey::Natural(_) => 1,
        EvalArraySortKey::String(_) => 2,
        EvalArraySortKey::Object => 3,
    }
}

/// Compares byte strings with a small PHP-style natural ordering.
pub(in crate::interpreter) fn eval_natural_bytes_cmp(
    left: &[u8],
    right: &[u8],
) -> std::cmp::Ordering {
    let mut left_index = 0;
    let mut right_index = 0;
    while left_index < left.len() && right_index < right.len() {
        if left[left_index].is_ascii_digit() && right[right_index].is_ascii_digit() {
            let order = eval_natural_digit_run_cmp(left, &mut left_index, right, &mut right_index);
            if order != std::cmp::Ordering::Equal {
                return order;
            }
            continue;
        }

        let order = left[left_index].cmp(&right[right_index]);
        if order != std::cmp::Ordering::Equal {
            return order;
        }
        left_index += 1;
        right_index += 1;
    }
    left.len().cmp(&right.len())
}

/// Compares two natural-sort digit runs and advances both byte indexes past them.
pub(in crate::interpreter) fn eval_natural_digit_run_cmp(
    left: &[u8],
    left_index: &mut usize,
    right: &[u8],
    right_index: &mut usize,
) -> std::cmp::Ordering {
    let left_start = *left_index;
    let right_start = *right_index;
    while *left_index < left.len() && left[*left_index].is_ascii_digit() {
        *left_index += 1;
    }
    while *right_index < right.len() && right[*right_index].is_ascii_digit() {
        *right_index += 1;
    }

    let left_digits = &left[left_start..*left_index];
    let right_digits = &right[right_start..*right_index];
    let left_trimmed = eval_trim_leading_zeroes(left_digits);
    let right_trimmed = eval_trim_leading_zeroes(right_digits);
    left_trimmed
        .len()
        .cmp(&right_trimmed.len())
        .then_with(|| left_trimmed.cmp(right_trimmed))
        .then_with(|| left_digits.len().cmp(&right_digits.len()))
}

/// Drops leading zero bytes while keeping one zero for an all-zero digit run.
pub(in crate::interpreter) fn eval_trim_leading_zeroes(digits: &[u8]) -> &[u8] {
    let trimmed = digits
        .iter()
        .position(|digit| *digit != b'0')
        .map_or(&digits[digits.len().saturating_sub(1)..], |index| {
            &digits[index..]
        });
    if trimmed.is_empty() {
        digits
    } else {
        trimmed
    }
}
