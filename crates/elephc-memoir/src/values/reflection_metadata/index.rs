//! Purpose:
//! Narrows immutable reflection member scans through a class-name-length index.
//!
//! Called from:
//! - Compiler reflection data emission and native method-flag lookups.
//!
//! Key details:
//! - Buckets retain original row order and point into the unchanged member table.
//! - Length collisions still require the original complete name comparisons.
//! - The index is read-only and retains no runtime strings or PHP owners.

use super::{emit_advance_row, MEMBER_ROW_BYTES};
use crate::{abi, Arch, Emitter};
use std::mem::{offset_of, size_of};

const BUCKETS: usize = 64;

/// A pointer to a contiguous member-row pointer list and its exact element count.
#[repr(C)]
struct MemberBucket {
    rows: u64,
    count: u64,
}

const _: () = assert!(size_of::<MemberBucket>() == 16);

/// Appends a deterministic index without moving or copying any original member row.
pub fn append_member_index(out: &mut String, symbol: &str, table: &str, class_lengths: &[usize]) {
    let mut buckets: [Vec<usize>; BUCKETS] = std::array::from_fn(|_| Vec::new());
    for (row, length) in class_lengths.iter().enumerate() {
        buckets[length & (BUCKETS - 1)].push(row);
    }
    let rows = format!("{symbol}_rows");
    out.push_str(&format!(".p2align 3\n.globl {symbol}\n{symbol}:\n"));
    let mut start = 0;
    for bucket in &buckets {
        out.push_str(&format!("    .quad {rows} + {}\n    .quad {}\n", start * size_of::<u64>(), bucket.len()));
        start += bucket.len();
    }
    out.push_str(&format!("{rows}:\n"));
    for row in buckets.into_iter().flatten() {
        out.push_str(&format!("    .quad {table} + {}\n", row * MEMBER_ROW_BYTES));
    }
}

/// Loads one bounded candidate list; consumers must still validate both complete names.
pub fn emit_select_member_bucket(
    emitter: &mut impl Emitter,
    symbol: &str,
    class_length: &str,
    rows: &str,
    count: &str,
    scratch: &str,
) {
    abi::emit_symbol_address(emitter, rows, symbol);
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("and {scratch}, {class_length}, #{}", BUCKETS - 1)); // bound the candidate bucket to the fixed index
            emitter.instruction(&format!("add {rows}, {rows}, {scratch}, lsl #4")); // address the selected pointer/count pair
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("mov {scratch}, {class_length}"));     // preserve the requested length while selecting its bucket
            emitter.instruction(&format!("and {scratch}, {}", BUCKETS - 1));    // bound the candidate bucket to the fixed index
            emitter.instruction(&format!("shl {scratch}, 4"));                  // scale by the physical pointer/count pair size
            emitter.instruction(&format!("add {rows}, {scratch}"));             // address the selected candidate list descriptor
        }
    }
    emitter.emit_load_from_address(count, rows, offset_of!(MemberBucket, count));
    emitter.emit_load_from_address(rows, rows, offset_of!(MemberBucket, rows));
}

/// Dereferences the current candidate while retaining the list cursor separately.
pub fn emit_load_indexed_member(emitter: &mut impl Emitter, row: &str, cursor: &str) {
    emitter.emit_load_from_address(row, cursor, 0);
}

/// Advances a candidate pointer list without changing the original member row layout.
pub fn emit_advance_member_index(emitter: &mut impl Emitter, cursor: &str) {
    emit_advance_row(emitter, cursor, size_of::<u64>());
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Empty and colliding length buckets retain every original row exactly once and in order.
    #[test]
    fn member_index_preserves_empty_buckets_collisions_and_order() {
        for lengths in [vec![], vec![8, 72, 0, 64, 8, 63, 127, 128]] {
            let mut out = String::new();
            append_member_index(&mut out, "index", "members", &lengths);
            let (header, rows) = out.split_once("index_rows:\n").unwrap();
            let words = header.lines().filter_map(|line| line.trim().strip_prefix(".quad ")).collect::<Vec<_>>();
            assert_eq!(words.len(), BUCKETS * 2);
            let mut expected = Vec::new();
            let mut offset = 0;
            for bucket in 0..BUCKETS {
                let selected = lengths.iter().enumerate()
                    .filter(|(_, length)| *length & (BUCKETS - 1) == bucket)
                    .map(|(row, _)| row).collect::<Vec<_>>();
                assert_eq!(words[bucket * 2], format!("index_rows + {}", offset * 8));
                assert_eq!(words[bucket * 2 + 1], selected.len().to_string());
                offset += selected.len();
                expected.extend(selected);
            }
            let actual = rows.lines().map(|line| line.trim().strip_prefix(".quad members + ").unwrap()
                .parse::<usize>().unwrap() / MEMBER_ROW_BYTES).collect::<Vec<_>>();
            assert_eq!(actual, expected);
            assert_eq!(offset, lengths.len());
        }
    }
}
