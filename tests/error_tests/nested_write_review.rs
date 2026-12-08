//! Purpose:
//! Keeps nested write-context conversion scoped away from ordinary reads and selector expressions.
//!
//! Called from:
//! - The diagnostic integration suite.
//!
//! Key details:
//! - A false array element is not a readable container, but php does not REFUSE the program:
//!   indexing a scalar raises `Trying to access array offset on false` and answers NULL. These
//!   tests pin that the nested read/write shapes COMPILE, so the write-context conversion stays
//!   scoped away from ordinary reads and the runtime warning (measured in
//!   `tests/codegen/offset_on_scalar.rs`) is the only observable difference.

use super::*;

/// Ordinary reads through a statically false array element compile and warn at run time.
#[test]
fn test_nested_write_eleventh_review_false_read_warns_at_runtime() {
    expect_no_error("<?php $items = [false]; echo $items[0][0];");
}

/// A selector remains a read even while its containing target permits false conversion.
#[test]
fn test_nested_write_eleventh_review_false_selector_warns_at_runtime() {
    expect_no_error("<?php $items = [false]; $key = [false]; $items[0][$key[0][0]][1] = 9;");
}

/// Write-parent recursion keeps an undefined selector a runtime warning, not a compile error.
#[test]
fn test_nested_write_eleventh_review_undefined_selector_warns_at_runtime() {
    expect_no_error("<?php $items = [false]; $items[0][$missing][1] = 9;");
}

/// A deeper false ancestor is readable storage that warns at run time.
#[test]
fn test_nested_append_review_deep_false_read_warns_at_runtime() {
    expect_no_error("<?php $items = [false]; echo $items[0][0][1];");
}

/// An explicit RHS read is not the parser-generated read of an increment.
#[test]
fn test_nested_append_review_deep_false_rhs_warns_at_runtime() {
    expect_no_error("<?php $items = [false]; $items[0][0][1] = $items[0][0][1];");
}
