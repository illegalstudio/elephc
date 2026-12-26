//! Purpose:
//! Entry storage shared by eval's array ordering builtins: collection, permutation, result.
//!
//! Called from:
//! - `crate::interpreter::builtins::array::sort` and `usort`.
//!
//! Key details:
//! - A comparison can run PHP code (`__toString()`, a user comparator) that throws or replaces
//!   the sorted array, so the entries own their keys and values until the result is built.
//! - The buffers sized by the array are charged against `memory_limit` until the sort ends.
//! - Every owner is released once, on success and on failure; `array_set()` retains what it
//!   stores and consumes neither its key nor its value.
//! - Equal entries keep their original order, as PHP's stable sort does in both directions.
//! - PHP keeps sorting after a comparison throws, without running user code again, stores the
//!   result and only then lets the exception through. Comparisons therefore learn that one
//!   threw, and the caller of `eval_sorted_array` rethrows after its write.

use std::cmp::Ordering;

use super::super::super::*;
use super::zend_sort::zend_sort;
use crate::runtime_hooks::owner_frames::{RuntimeOwnerSlot, with_runtime_owners};

/// Keys of the sorted array.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::interpreter) enum EvalSortKeys {
    /// Consecutive integers replace the original keys.
    Reindex,
    /// Every value keeps its original key.
    Preserve,
}

/// One entry of the source array, borrowed from the owners `eval_sorted_array` holds.
#[derive(Clone, Copy)]
pub(in crate::interpreter) struct EvalSortEntry {
    /// Position in the source array, which orders equal entries.
    pub(in crate::interpreter) position: usize,
    /// Original key.
    pub(in crate::interpreter) key: RuntimeCellHandle,
    /// Value to compare, never a PHP reference.
    pub(in crate::interpreter) value: RuntimeCellHandle,
    /// The element is a PHP reference, so `value` must be read again before each comparison.
    pub(in crate::interpreter) referenced: bool,
    /// Value to store, which is the PHP reference itself when the element is a shared one.
    stored: RuntimeCellHandle,
}

/// A sorted array and whether a comparison threw while it was being ordered.
#[must_use]
pub(in crate::interpreter) struct EvalSorted {
    /// The new array, owned by the caller.
    pub(in crate::interpreter) array: RuntimeCellHandle,
    /// The exception is still pending: rethrow it once the array is stored or released.
    pub(in crate::interpreter) threw: bool,
}

impl EvalSorted {
    /// Raises the pending exception of a comparison, if one threw.
    pub(in crate::interpreter) fn rethrow(threw: bool) -> Result<(), EvalStatus> {
        if threw { Err(EvalStatus::UncaughtThrowable) } else { Ok(()) }
    }
}

/// Builds a sorted copy of `array`, ordering its entries with `compare`.
///
/// `compare` receives `true` once an earlier comparison has thrown, and must then answer
/// without running user code. It sees what a referenced element holds at that moment, as
/// PHP does when a `__toString()` or a comparator writes through the reference.
pub(in crate::interpreter) fn eval_sorted_array<V: RuntimeValueOps>(
    array: RuntimeCellHandle,
    keys: EvalSortKeys,
    values: &mut V,
    mut compare: impl FnMut(&EvalSortEntry, &EvalSortEntry, bool, &mut V) -> Result<Ordering, EvalStatus>,
) -> Result<EvalSorted, EvalStatus> {
    let mut threw = false;
    let array = eval_reordered_array(array, keys, values, |entries, values| {
        zend_sort(entries, &mut |left: EvalSortEntry, right: EvalSortEntry| {
            let order = match eval_compare_current(array, &left, &right, threw, values, &mut compare) {
                Err(EvalStatus::UncaughtThrowable) if !threw => {
                    threw = true;
                    eval_compare_current(array, &left, &right, threw, values, &mut compare)?
                }
                order => order?,
            };
            Ok(order.then(left.position.cmp(&right.position)) == Ordering::Greater)
        })
    })?;
    Ok(EvalSorted { array, threw })
}

/// Runs `compare` on two entries after reading their referenced values again.
///
/// The fresh values live only for this comparison, and are released whether it succeeds.
fn eval_compare_current<V: RuntimeValueOps>(
    array: RuntimeCellHandle,
    left: &EvalSortEntry,
    right: &EvalSortEntry,
    threw: bool,
    values: &mut V,
    compare: &mut impl FnMut(&EvalSortEntry, &EvalSortEntry, bool, &mut V) -> Result<Ordering, EvalStatus>,
) -> Result<Ordering, EvalStatus> {
    let (mut left, mut right) = (*left, *right);
    let mut fresh = [None, None];
    let mut read = Ok(());
    for (entry, owner) in [&mut left, &mut right].into_iter().zip(&mut fresh) {
        if !entry.referenced || read.is_err() {
            continue;
        }
        match values.array_get(array, entry.key) {
            Ok(value) => {
                entry.value = value.borrowed();
                *owner = Some(value);
            }
            Err(status) => read = Err(status),
        }
    }
    let order = read.and_then(|()| compare(&left, &right, threw, values));
    let mut released = Ok(());
    for owner in fresh.into_iter().flatten() {
        released = released.and(values.release(owner));
    }
    let order = order?;
    released.map(|()| order)
}

/// Runs `compare` on what a referenced `entry` of `array` holds now.
///
/// A comparison calls this after converting the other operand, since a `__toString()` can write
/// through the reference and PHP reads the second operand only then.
pub(in crate::interpreter) fn eval_with_current_value<V: RuntimeValueOps, T>(
    array: RuntimeCellHandle,
    entry: &EvalSortEntry,
    values: &mut V,
    compare: impl FnOnce(RuntimeCellHandle, &mut V) -> Result<T, EvalStatus>,
) -> Result<T, EvalStatus> {
    if !entry.referenced {
        return compare(entry.value, values);
    }
    let current = values.array_get(array, entry.key)?;
    let result = compare(current.borrowed(), values);
    let released = values.release(current);
    let result = result?;
    released.map(|()| result)
}

/// Builds a copy of `array` whose entries follow the order `reorder` leaves them in.
pub(in crate::interpreter) fn eval_reordered_array<V: RuntimeValueOps>(
    array: RuntimeCellHandle,
    keys: EvalSortKeys,
    values: &mut V,
    reorder: impl FnOnce(&mut [EvalSortEntry], &mut V) -> Result<(), EvalStatus>,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if !matches!(values.type_tag(array)?, EVAL_TAG_ARRAY | EVAL_TAG_ASSOC) {
        return Err(EvalStatus::RuntimeFatal);
    }
    let _charge = eval_sort_charge(values.array_len(array)?)?;
    let mut owned = Vec::new();
    let entries = eval_sort_entries(array, &mut owned, values);
    let owners = owned.into_iter().map(RuntimeOwnerSlot::new).collect::<Vec<_>>();
    let result = with_runtime_owners(&owners, || {
        let mut entries = entries?;
        reorder(&mut entries, values)?;
        eval_sort_result(&entries, keys, values)
    });
    eval_release_sort_owners(result, &owners, values)
}

/// Most owners one entry needs: its key, its stored value and the value behind a reference.
const OWNERS_PER_ENTRY: usize = 3;

/// Charges the entry and owner buffers of a `len`-element sort against `memory_limit`.
///
/// Over the limit an ordinary program stops with PHP's memory fatal; a host that returns
/// refuses, which fails the sort.
fn eval_sort_charge(len: usize) -> Result<elephc_memory_contract::Charge, EvalStatus> {
    let per_entry = std::mem::size_of::<EvalSortEntry>()
        + OWNERS_PER_ENTRY
            * (std::mem::size_of::<RuntimeCellHandle>() + std::mem::size_of::<RuntimeOwnerSlot>());
    len.checked_mul(per_entry)
        .and_then(elephc_memory_contract::Charge::new)
        .ok_or(EvalStatus::RuntimeFatal)
}

/// Reads every entry of `array`, recording each acquired owner in `owned`.
fn eval_sort_entries(
    array: RuntimeCellHandle,
    owned: &mut Vec<RuntimeCellHandle>,
    values: &mut impl RuntimeValueOps,
) -> Result<Vec<EvalSortEntry>, EvalStatus> {
    let len = values.array_len(array)?;
    let mut entries = Vec::with_capacity(len);
    owned.reserve(len.saturating_mul(OWNERS_PER_ENTRY));
    for position in 0..len {
        let key = values.array_iter_key(array, position)?;
        owned.push(key);
        let stored = values.array_get_for_structural_copy(array, key)?;
        owned.push(stored);
        let referenced = values.is_reference(stored)?;
        let value = if referenced {
            let value = values.array_get(array, key)?;
            owned.push(value);
            value
        } else {
            stored
        };
        entries.push(EvalSortEntry {
            position,
            key: key.borrowed(),
            value: value.borrowed(),
            referenced,
            stored: stored.borrowed(),
        });
    }
    Ok(entries)
}

/// Stores the ordered entries in a new array.
fn eval_sort_result(
    entries: &[EvalSortEntry],
    keys: EvalSortKeys,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let result = match keys {
        EvalSortKeys::Reindex => values.array_new(entries.len())?,
        EvalSortKeys::Preserve => values.assoc_new(entries.len())?,
    };
    let stored = entries.iter().enumerate().try_for_each(|(index, entry)| {
        if keys == EvalSortKeys::Preserve {
            return values.array_set(result, entry.key, entry.stored).map(|_| ());
        }
        let key = values.int(i64::try_from(index).map_err(|_| EvalStatus::RuntimeFatal)?)?;
        let stored = values.array_set(result, key, entry.stored).map(|_| ());
        stored.and(values.release(key))
    });
    match stored {
        Ok(()) => Ok(result),
        Err(status) => {
            let _ = values.release(result);
            Err(status)
        }
    }
}

/// Releases every entry owner, keeping the first failure and dropping the result with it.
fn eval_release_sort_owners(
    result: Result<RuntimeCellHandle, EvalStatus>,
    owners: &Vec<RuntimeOwnerSlot>,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let result = result.map(RuntimeOwnerSlot::new);
    let inventory = (owners, result.as_ref().ok());
    with_runtime_owners(&inventory, || {
        let mut released = Ok(());
        for owner in owners {
            let owner = owner.take();
            if owner.is_borrowed() { continue; }
            let status = values.release(owner);
            if released.is_ok() { released = status; }
        }
        match (&result, released) {
            (Err(status), _) => Err(*status),
            (Ok(value), Err(status)) => {
                let _ = values.release(value.take());
                Err(status)
            }
            (Ok(value), Ok(())) => Ok(value.take()),
        }
    })
}
