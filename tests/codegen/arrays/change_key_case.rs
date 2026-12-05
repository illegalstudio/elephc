//! Purpose:
//! Regression tests for `array_change_key_case`.
//!
//! Called from:
//! - `cargo test --test codegen_tests_data change_key_case`.
//!
//! Key details:
//! - Expected output is verbatim PHP 8.5.10.
//! - The 8.6 invalid-`$case` `ValueError` lives in
//!   `tests/codegen/php86_argument_validation.rs`.

use crate::support::*;

/// Folds string keys, preserves integer keys, and keeps the first position with the last value.
#[test]
fn test_array_change_key_case_matches_php() {
    let out = compile_and_run(
        r#"<?php
var_dump(array_change_key_case(["A" => 1, "B" => 2, "a" => 3], CASE_LOWER));
var_dump(array_change_key_case(["a" => 1, "b" => 2], CASE_UPPER));
var_dump(array_change_key_case([10 => "x", "A" => 1], CASE_LOWER));
var_dump(array_change_key_case([], CASE_LOWER));
var_dump(array_change_key_case(["Aa" => 1, "aA" => 2], CASE_UPPER));
"#,
    );
    assert_eq!(
        out,
        "array(2) {\n  [\"a\"]=>\n  int(3)\n  [\"b\"]=>\n  int(2)\n}\n\
         array(2) {\n  [\"A\"]=>\n  int(1)\n  [\"B\"]=>\n  int(2)\n}\n\
         array(2) {\n  [10]=>\n  string(1) \"x\"\n  [\"a\"]=>\n  int(1)\n}\n\
         array(0) {\n}\n\
         array(1) {\n  [\"AA\"]=>\n  int(2)\n}\n"
    );
}
