//! Purpose:
//! Verifies the signature diagnostics of ext/standard's `time_nanosleep()` and
//! `time_sleep_until()`.
//!
//! Called from:
//! - The frontend error integration suite (`cargo test --test integration time_sleep::`).
//!
//! Key details:
//! - PHP declares `time_nanosleep(int $seconds, int $nanoseconds)` and
//!   `time_sleep_until(float $timestamp)`. A statically known array or non-numeric string
//!   literal is refused at compile time with PHP's `TypeError` wording; the rest binds at run
//!   time.

use super::*;

/// A missing or surplus argument fails before backend lowering, whatever the case of the name.
#[test]
fn test_time_sleep_arity_errors() {
    for call in [
        "time_nanosleep(1)",
        "TIME_NANOSLEEP(1, 2, 3)",
        "time_sleep_until()",
        "time_sleep_until(1, 2)",
    ] {
        let name = call.split('(').next().unwrap_or_default().to_ascii_lowercase();
        let error = check_source(&format!("<?php {call};")).expect_err("a wrong argument count must fail");
        assert!(error.to_ascii_lowercase().contains(&name) && error.contains("argument"), "{call}: {error}");
    }
}

/// Refuses what PHP's `int` and `float` parameters throw `TypeError` for, naming the parameter a
/// named argument fills, and accepts only the canonical PHP parameter names.
#[test]
fn test_time_sleep_argument_errors() {
    for (call, message) in [
        ("time_nanosleep([], 0)", "time_nanosleep(): Argument #1 ($seconds) must be of type int, array given"),
        ("time_nanosleep(0, \"abc\")", "time_nanosleep(): Argument #2 ($nanoseconds) must be of type int, string given"),
        (
            "time_nanosleep(nanoseconds: \"5x\", seconds: 0)",
            "time_nanosleep(): Argument #2 ($nanoseconds) must be of type int, string given",
        ),
        ("time_sleep_until(\"soon\")", "time_sleep_until(): Argument #1 ($timestamp) must be of type float, string given"),
        ("time_sleep_until(timestamp: [1])", "time_sleep_until(): Argument #1 ($timestamp) must be of type float, array given"),
    ] {
        let error = check_source(&format!("<?php {call};")).expect_err("php throws TypeError");
        assert!(error.contains(message), "{call}: {error}");
    }
    let error = check_source("<?php time_nanosleep(seconds: 0, nanos: 1);").expect_err("an unknown name must fail");
    assert!(error.contains("$nanos"), "{error}");
    let error = check_source("<?php time_sleep_until(time: 1);").expect_err("an unknown name must fail");
    assert!(error.contains("$time"), "{error}");
    assert!(check_source(
        "<?php time_nanosleep(0, 1); time_nanosleep(\"0\", \" 5\"); time_nanosleep(...[0, 1]); \
         $pair = [0, 1]; time_nanosleep(...$pair); time_sleep_until(1); time_sleep_until(\"1e3\"); \
         TIME_SLEEP_UNTIL(null); time_sleep_until(timestamp: true);"
    )
    .is_ok());
}
