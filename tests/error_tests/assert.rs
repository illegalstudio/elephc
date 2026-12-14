//! Purpose:
//! Verifies the `assert()` and `assert_options()` signature diagnostics.
//!
//! Called from:
//! - The frontend error integration suite (`cargo test --test integration error_tests::assert::`).
//!
//! Key details:
//! - PHP declares `assert(mixed $assertion, Throwable|string|null $description = null): bool`
//!   and `assert_options(int $option, mixed $value = null): mixed`.

use super::*;

/// A call without the assertion or with a surplus argument fails before backend lowering.
#[test]
fn test_assert_arity_errors() {
    for call in ["assert()", "assert(true, 'a', 'b')", "assert_options()", "assert_options(1, 2, 3)"] {
        let error = check_source(&format!("<?php {call};")).expect_err("a wrong argument count must fail");
        assert!(error.contains("assert") && error.contains("argument"), "{call}: {error}");
    }
}

/// An array description is the one value php's `Throwable|string|null` parameter always
/// refuses, whatever the file's mode, and the parameters accept only their PHP names.
#[test]
fn test_assert_argument_errors() {
    for call in ["assert(false, [])", "assert(false, description: ['x'])"] {
        let error = check_source(&format!("<?php {call};")).expect_err("php throws TypeError");
        assert!(
            error.contains("assert(): Argument #2 ($description) must be of type Throwable|string|null, array given"),
            "{call}: {error}"
        );
    }
    let error = check_source("<?php assert(true, message: 'x');").expect_err("an unknown name must fail");
    assert!(error.contains("$message"), "{error}");
    assert!(check_source(
        "<?php assert(assertion: true, description: 'x'); ASSERT(1, new Exception()); assert(0, null);"
    )
    .is_ok());
}
