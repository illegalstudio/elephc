//! Purpose:
//! Harness for the PHP 8.5.10 lazy-object cases migrated into Rust tests.
//!
//! Called from:
//! - `cargo test --test codegen_tests_oop lazy_objects_php_src`.
//!
//! Key details:
//! - Compiling, running and `--EXPECTF--` matching are those of `reflection_php_src`.
//! - `assert_strict_bytes` keeps object handles, unlike `reflection_php_src::assert_bytes`;
//!   it only restores PHP's blank line before diagnostics and rewrites fixture paths.

use super::reflection_php_src::{
    assert_format_bytes, normalize_fixture_paths, normalize_php_diagnostic_spacing_bytes, run_case,
    trim_ascii,
};

#[path = "lazy_objects_php_src_cases_a.rs"]
mod cases_a;

#[path = "lazy_objects_php_src_cases_b.rs"]
mod cases_b;

#[path = "lazy_objects_php_src_cases_c.rs"]
mod cases_c;

#[path = "lazy_objects_php_src_cases_d.rs"]
mod cases_d;

#[path = "lazy_objects_php_src_cases_e.rs"]
mod cases_e;

/// Asserts byte equality, object handles included, after diagnostic spacing and fixture paths.
pub(super) fn assert_strict_bytes(actual: &[u8], expected: &[u8]) {
    let actual = trim_ascii(&normalize_php_diagnostic_spacing_bytes(actual));
    let expected = trim_ascii(&normalize_php_diagnostic_spacing_bytes(&normalize_fixture_paths(
        expected,
    )));
    assert!(
        actual == expected,
        "--- expected ---\n{}\n--- actual ---\n{}",
        String::from_utf8_lossy(&expected),
        String::from_utf8_lossy(&actual)
    );
}
