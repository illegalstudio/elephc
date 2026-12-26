//! Purpose:
//! PHP's sorting schedule for eval arrays, over a fallible comparison.
//!
//! Called from:
//! - `crate::interpreter::builtins::array::sort_entries`.
//!
//! Key details:
//! - A port of php-src's `zend_sort()` (`Zend/zend_sort.c`): insertion sort up to 16 elements, a
//!   sampled partition above. The compiled `__rt_float_sort_*` routines follow the same source.
//! - PHP's comparison of mixed values is not transitive (`"abc" > 9`, `"10" < "abc"`), so which
//!   pairs are compared, and in which operand order, decides the resulting order. A user
//!   comparator also observes that sequence of calls.
//! - Every cursor stays in bounds when comparisons contradict each other.
//! - The first failing comparison stops the sort and leaves a permutation of the input.

/// Largest range PHP orders by insertion instead of partitioning.
const INSERTION_LIMIT: usize = 16;

/// Smallest range whose pivot is sampled from five positions instead of three.
const FIVE_SAMPLE_LIMIT: usize = 1024;

/// Sorts `items` where `greater(a, b)` tells whether `a` belongs after `b`.
pub(super) fn zend_sort<T: Copy, E>(
    items: &mut [T],
    greater: &mut impl FnMut(T, T) -> Result<bool, E>,
) -> Result<(), E> {
    let mut items = items;
    while items.len() > INSERTION_LIMIT {
        let split = partition(items, greater)?;
        // `split` holds the pivot, already in its final position.
        let (left, rest) = items.split_at_mut(split);
        let right = &mut rest[1..];
        // Recursing into the smaller side only keeps the stack depth logarithmic.
        if left.len() < right.len() {
            zend_sort(left, greater)?;
            items = right;
        } else {
            zend_sort(right, greater)?;
            items = left;
        }
    }
    insertion_sort(items, greater)
}

/// Partitions a range around a sampled pivot and returns the pivot's final position.
fn partition<T: Copy, E>(
    items: &mut [T],
    greater: &mut impl FnMut(T, T) -> Result<bool, E>,
) -> Result<usize, E> {
    let end = items.len();
    let middle = end / 2;
    if end >= FIVE_SAMPLE_LIMIT {
        let delta = middle / 2;
        sort_positions(items, &[0, delta, middle, middle + delta, end - 1], greater)?;
    } else {
        sort_positions(items, &[0, middle, end - 1], greater)?;
    }
    items.swap(1, middle);
    let mut low = 2;
    let mut high = end - 1;
    'scan: loop {
        while greater(items[1], items[low])? {
            low += 1;
            if low == high { break 'scan; }
        }
        high -= 1;
        if high == low { break; }
        while greater(items[high], items[1])? {
            high -= 1;
            if high == low { break 'scan; }
        }
        items.swap(low, high);
        low += 1;
        if low == high { break; }
    }
    items.swap(1, low - 1);
    Ok(low - 1)
}

/// Orders two to five selected positions with PHP's fixed comparison networks.
fn sort_positions<T: Copy, E>(
    items: &mut [T],
    at: &[usize],
    greater: &mut impl FnMut(T, T) -> Result<bool, E>,
) -> Result<(), E> {
    if at.len() == 2 {
        if greater(items[at[0]], items[at[1]])? { items.swap(at[0], at[1]); }
        return Ok(());
    }
    if !greater(items[at[0]], items[at[1]])? {
        if greater(items[at[1]], items[at[2]])? {
            items.swap(at[1], at[2]);
            if greater(items[at[0]], items[at[1]])? { items.swap(at[0], at[1]); }
        }
    } else if !greater(items[at[2]], items[at[1]])? {
        // PHP compares the third position against the second here, not the reverse.
        items.swap(at[0], at[2]);
    } else {
        items.swap(at[0], at[1]);
        if greater(items[at[1]], items[at[2]])? { items.swap(at[1], at[2]); }
    }
    // The fourth and fifth positions sink until the first ordered pair.
    for last in 3..at.len() {
        for upper in (1..=last).rev() {
            if !greater(items[at[upper - 1]], items[at[upper]])? { break; }
            items.swap(at[upper - 1], at[upper]);
        }
    }
    Ok(())
}

/// Orders a short range like PHP's `zend_insert_sort()`.
fn insertion_sort<T: Copy, E>(
    items: &mut [T],
    greater: &mut impl FnMut(T, T) -> Result<bool, E>,
) -> Result<(), E> {
    match items.len() {
        0 | 1 => return Ok(()),
        count @ 2..=5 => return sort_positions(items, &[0, 1, 2, 3, 4][..count], greater),
        _ => {}
    }
    for index in 1..items.len() {
        let current = items[index];
        if !greater(items[index - 1], current)? { continue; }
        let target = if index < 6 {
            linear_slot(items, index, greater)?
        } else {
            paired_slot(items, index, greater)?
        };
        items[target..=index].rotate_right(1);
    }
    Ok(())
}

/// Finds the insertion slot one position at a time, for the first six elements.
fn linear_slot<T: Copy, E>(
    items: &[T],
    index: usize,
    greater: &mut impl FnMut(T, T) -> Result<bool, E>,
) -> Result<usize, E> {
    let mut slot = index - 1;
    while slot != 0 {
        if !greater(items[slot - 1], items[index])? { break; }
        slot -= 1;
    }
    Ok(slot)
}

/// Finds the insertion slot two positions at a time, for the seventh element onwards.
fn paired_slot<T: Copy, E>(
    items: &[T],
    index: usize,
    greater: &mut impl FnMut(T, T) -> Result<bool, E>,
) -> Result<usize, E> {
    let current = items[index];
    let mut slot = index - 1;
    loop {
        slot -= 2;
        if !greater(items[slot], current)? {
            slot += 1;
            if !greater(items[slot], current)? { slot += 1; }
            return Ok(slot);
        }
        if slot == 0 { return Ok(0); }
        if slot == 1 {
            // The operands are reversed on the last single step.
            return Ok(usize::from(greater(current, items[0])?));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::zend_sort;

    /// Sorts a pseudo-random permutation of each length and checks the order.
    #[test]
    fn every_length_is_ordered() {
        for len in (0..80).chain([500, 1023, 1024, 1025, 5000]) {
            let mut seed = 7_u64;
            let mut items = (0..len)
                .map(|_| {
                    seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                    seed >> 40
                })
                .collect::<Vec<_>>();
            let mut expected = items.clone();
            expected.sort_unstable();
            zend_sort(&mut items, &mut |a, b| Ok::<_, ()>(a > b)).unwrap();
            assert_eq!(items, expected, "length {len}");
        }
    }

    /// A comparison that always answers "greater" must terminate and lose no element.
    #[test]
    fn contradictory_comparisons_stay_in_bounds() {
        for answer in [true, false] {
            for len in (0..80).chain([1500]) {
                let mut items = (0..len).collect::<Vec<usize>>();
                zend_sort(&mut items, &mut |_, _| Ok::<_, ()>(answer)).unwrap();
                items.sort_unstable();
                assert!(items.iter().copied().eq(0..len), "length {len}");
            }
        }
    }

    /// The first failure is returned without another comparison.
    #[test]
    fn a_failure_stops_the_sort() {
        for len in [2_usize, 5, 12, 40] {
            let mut items = (0..len).rev().collect::<Vec<_>>();
            let mut calls = 0;
            let result = zend_sort(&mut items, &mut |a, b| {
                calls += 1;
                if calls == 2 || len == 2 { Err("stop") } else { Ok(a > b) }
            });
            assert_eq!(result, Err("stop"));
            assert_eq!(calls, if len == 2 { 1 } else { 2 });
        }
    }
}
