//! Purpose:
//! Diagnostic coverage for the scope builtins `extract()` and `compact()`: arity refusals and
//! statically-known argument type errors reported by the builtin contract and check hooks.
//!
//! Called from:
//! - `cargo test --test integration error_tests::extract_compact` through Rust's test harness.
//!
//! Key details:
//! - Run-time rejections (invalid flag bytes, missing or invalid prefixes, non-array `mixed`
//!   receivers) are catchable `ValueError`/`TypeError` diagnostics owned by the codegen tests in
//!   `tests/codegen/arrays/extract_compact.rs`, not compile-time errors here.

use super::*;

/// Verifies extract() refuses a missing array argument at compile time.
#[test]
fn test_error_extract_requires_at_least_one_argument() {
    expect_error("<?php extract();", "extract() takes 1 to 3 arguments");
}

/// Verifies extract() refuses more than three arguments at compile time.
#[test]
fn test_error_extract_rejects_too_many_arguments() {
    expect_error(
        r#"<?php extract([], 0, "p", "extra");"#,
        "extract() takes 1 to 3 arguments",
    );
}

/// Verifies extract() rejects a statically-known non-array first argument.
#[test]
fn test_error_extract_rejects_non_array_argument() {
    expect_error("<?php extract(5);", "extract() argument must be array");
    expect_error(r#"<?php extract("nope");"#, "extract() argument must be array");
}

/// Verifies extract() keeps accepting a boxed `mixed` receiver (the run-time guard owns it).
#[test]
fn test_error_extract_accepts_mixed_receiver_for_runtime_guard() {
    assert!(
        check_source(r#"<?php function f(mixed $a): int { return extract($a); }"#).is_ok(),
        "a mixed receiver must type-check so the run-time TypeError guard can own it",
    );
}

/// Verifies compact() refuses a call with no arguments at compile time.
#[test]
fn test_error_compact_requires_at_least_one_argument() {
    expect_error("<?php compact();", "compact() takes at least 1 argument");
}

/// Verifies compact() accepts any argument count above one (variadic shape).
#[test]
fn test_error_compact_accepts_many_arguments() {
    assert!(
        check_source(r#"<?php $a = 1; $r = compact("a", "b", "c", ["d"]);"#).is_ok(),
        "compact() is variadic and must accept any number of arguments",
    );
}
