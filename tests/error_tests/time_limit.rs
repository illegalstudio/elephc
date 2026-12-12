//! Purpose:
//! Verifies the `set_time_limit()` signature diagnostics.
//!
//! Called from:
//! - The frontend error integration suite (`cargo test --test error_tests time_limit::`).
//!
//! Key details:
//! - PHP declares `set_time_limit(int $seconds): bool`: exactly one argument, named `seconds`.

use super::*;

/// A call without the seconds or with a surplus argument fails before backend lowering.
#[test]
fn test_time_limit_arity_errors() {
    for call in ["set_time_limit()", "set_time_limit(1, 2)"] {
        let error = check_source(&format!("<?php {call};")).expect_err("a wrong argument count must fail");
        assert!(error.contains("set_time_limit") && error.contains("argument"), "{call}: {error}");
    }
}

/// The seconds refuse what php's `int` parameter throws `TypeError` for, with php's wording,
/// and accept only their canonical PHP parameter name.
#[test]
fn test_time_limit_argument_errors() {
    for (call, given) in [
        ("set_time_limit([])", "array"),
        ("set_time_limit(seconds: [1])", "array"),
        ("set_time_limit(\"5x\")", "string"),
    ] {
        let error = check_source(&format!("<?php {call};")).expect_err("php throws TypeError");
        assert!(
            error.contains(&format!("set_time_limit(): Argument #1 ($seconds) must be of type int, {given} given")),
            "{call}: {error}"
        );
    }
    let error = check_source("<?php set_time_limit(secs: 5);").expect_err("an unknown name must fail");
    assert!(error.contains("$secs"), "{error}");
    assert!(check_source("<?php set_time_limit(seconds: 5); SET_TIME_LIMIT(\"7\"); set_time_limit(true);").is_ok());
}
