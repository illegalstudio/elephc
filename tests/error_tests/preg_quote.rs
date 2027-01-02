//! Purpose:
//! Diagnostic coverage for the `preg_quote()` builtin: arity refusals and statically-known
//! argument type errors reported by the builtin contract.
//!
//! Called from:
//! - `cargo test --test integration error_tests::preg_quote` through Rust's test harness.
//!
//! Key details:
//! - php-src performs NO delimiter validation, so no compile-time or run-time diagnostic
//!   exists for alphanumeric, backslash, NUL, empty, or multi-byte delimiters; those shapes
//!   are accepted and pinned by the codegen tests in `tests/codegen/preg_quote.rs`.

use super::*;

/// Verifies preg_quote() refuses a missing subject argument at compile time.
#[test]
fn test_error_preg_quote_requires_at_least_one_argument() {
    expect_error("<?php preg_quote();", "preg_quote() takes 1 or 2 arguments");
}

/// Verifies preg_quote() refuses more than two arguments at compile time.
#[test]
fn test_error_preg_quote_rejects_too_many_arguments() {
    expect_error(
        r#"<?php preg_quote("a", "/", "extra");"#,
        "preg_quote() takes 1 or 2 arguments",
    );
}

/// Verifies preg_quote() rejects a statically-known non-string subject.
#[test]
fn test_error_preg_quote_rejects_non_string_subject() {
    expect_error(
        "<?php preg_quote([\"a\"]);",
        "preg_quote(): Argument #1 ($str) must be of type string, array given",
    );
}

/// Verifies preg_quote() rejects a statically-known non-string delimiter.
#[test]
fn test_error_preg_quote_rejects_non_string_delimiter() {
    expect_error(
        r#"<?php preg_quote("a", ["/"]);"#,
        "preg_quote(): Argument #2 ($delimiter) must be of type string, array given",
    );
}

/// Verifies preg_quote() keeps accepting coercible scalars and a null delimiter, whose
/// run-time coercion owns the PHP string conversion.
#[test]
fn test_error_preg_quote_accepts_coercible_and_null_arguments() {
    assert!(
        check_source(r#"<?php $r = preg_quote(123); $s = preg_quote("a.b", null);"#).is_ok(),
        "scalar coercion and a null delimiter must type-check",
    );
}
