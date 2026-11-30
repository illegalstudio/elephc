//! Purpose:
//! Regression tests for the storage type and values of array literals that contain inline
//! indexed-array builtin calls.
//!
//! Called from:
//! - `cargo test` through Rust's test harness via `tests/codegen/arrays/indexed.rs`.
//!
//! Key details:
//! - The IR-level guard lives in `ir_lower::tests::arrays`; this fixture pins the observable
//!   results of every builtin whose nested storage type is preserved.

use crate::support::*;

/// Inline `array_reverse`/`range`/`array_slice`/`array_values`/`array_merge` calls keep PHP values.
#[test]
fn test_inline_indexed_builtin_calls_keep_values_and_typed_nested_storage() {
    let source = r#"<?php
$nums = [3, -7, 11, 0, 5];
$arrs = [$nums, array_reverse($nums), range(1, 4), array_slice($nums, 0, 2), array_values($nums), array_merge($nums, $nums)];
echo count($arrs), "|", implode(",", $arrs[1]), "|", implode(",", $arrs[2]), "|", implode(",", $arrs[3]), "|", implode(",", $arrs[4]), "|", implode(",", $arrs[5]), "\n";
"#;
    assert_eq!(
        compile_and_run(source),
        "6|5,0,11,-7,3|1,2,3,4|3,-7|3,-7,11,0,5|3,-7,11,0,5,3,-7,11,0,5\n"
    );
}
