//! Purpose:
//! Regression tests for casting a PHP array to int: `intval()` and the explicit `(int)` cast
//! must yield 1 for a non-empty array and 0 for an empty one, not the element count.
//!
//! Called from:
//! - `cargo test` through Rust's test harness via `tests/codegen/types.rs`.
//!
//! Key details:
//! - The runtime Mixed-cell conversion and the statically typed array path are both covered.
//! - The fixture keeps the arrays runtime-shaped so no literal array is constant-folded.

use crate::support::*;

/// Casts an array read from a mixed element and a runtime function result to int on both paths.
#[test]
fn test_array_to_int_is_one_when_non_empty() {
    let source = r#"<?php
function make(int $n): array {
    $a = [];
    for ($i = 0; $i < $n; $i++) {
        $a[$i] = $i;
    }
    return $a;
}
$mixed = [1, "2", 3.5, true, null, [1, 2], [], [3]];
echo intval($mixed[5]), "|", intval($mixed[6]), "|", intval($mixed[7]), "|";
echo (int) $mixed[5], "|", (int) $mixed[6], "|";
$arr = make(3 + $argc);
$empty = make($argc - 1);
echo intval($arr), "|", (int) $arr, "|", intval($empty), "|", (int) $empty, "\n";
"#;
    assert_eq!(compile_and_run(source), "1|0|1|1|0|1|1|0|0\n");
}
