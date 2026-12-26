//! Purpose:
//! Verifies the signature diagnostics of `openlog()`, `syslog()` and `closelog()`.
//!
//! Called from:
//! - The frontend error integration suite (`cargo test --test integration syslog::`).
//!
//! Key details:
//! - PHP declares `openlog(string $prefix, int $flags, int $facility)`,
//!   `syslog(int $priority, string $message)` and `closelog()`. A statically known array, or a
//!   non-numeric string literal at an `int`, is refused at compile time with PHP's `TypeError`
//!   wording; the rest binds at run time.

use super::*;

/// A missing or surplus argument fails before backend lowering, whatever the case of the name.
#[test]
fn test_syslog_arity_errors() {
    for (call, message) in [
        ("openlog()", "openlog() takes exactly 3 arguments"),
        ("OPENLOG(\"a\", 1)", "openlog() takes exactly 3 arguments"),
        ("openlog(\"a\", 1, 2, 3)", "openlog() takes exactly 3 arguments"),
        ("syslog(1)", "syslog() takes exactly 2 arguments"),
        ("Syslog(1, \"m\", 2)", "syslog() takes exactly 2 arguments"),
        ("closelog(1)", "closelog() takes no arguments"),
    ] {
        let error = check_source(&format!("<?php {call};")).expect_err("a wrong argument count must fail");
        assert!(error.contains(message), "{call}: {error}");
    }
}

/// Refuses what PHP's parameters throw `TypeError` for when it is known statically, naming the
/// parameter a named argument fills, and accepts only the canonical PHP parameter names.
#[test]
fn test_syslog_argument_errors() {
    for (call, message) in [
        ("openlog([], 0, 0)", "openlog(): Argument #1 ($prefix) must be of type string, array given"),
        ("openlog(\"a\", [], 0)", "openlog(): Argument #2 ($flags) must be of type int, array given"),
        ("openlog(\"a\", 0, \"user\")", "openlog(): Argument #3 ($facility) must be of type int, string given"),
        ("openlog(facility: [1], flags: 0, prefix: \"a\")", "openlog(): Argument #3 ($facility) must be of type int, array given"),
        ("syslog([], \"m\")", "syslog(): Argument #1 ($priority) must be of type int, array given"),
        ("syslog(\"err\", \"m\")", "syslog(): Argument #1 ($priority) must be of type int, string given"),
        ("syslog(1, [])", "syslog(): Argument #2 ($message) must be of type string, array given"),
        ("syslog(message: [], priority: 1)", "syslog(): Argument #2 ($message) must be of type string, array given"),
    ] {
        let error = check_source(&format!("<?php {call};")).expect_err("php throws TypeError");
        assert!(error.contains(message), "{call}: {error}");
    }
    // Through a first-class callable the literal is refused as well; strict mode names the
    // conversion PHP refuses.
    let error = check_source("<?php declare(strict_types=1); $open = openlog(...); $open(\"a\", \"x\", 0);")
        .expect_err("php throws TypeError");
    assert!(error.contains("parameter $flags expects int, got string"), "{error}");
    let error = check_source("<?php openlog(ident: \"a\", flags: 0, facility: 0);").expect_err("an unknown name must fail");
    assert!(error.contains("$ident"), "{error}");
    let error = check_source("<?php syslog(1, msg: \"m\");").expect_err("an unknown name must fail");
    assert!(error.contains("$msg"), "{error}");
    assert!(check_source(
        "<?php openlog(\"a\", LOG_PID, LOG_USER); openlog(prefix: \"b\", facility: LOG_LOCAL0, flags: \"1\"); \
         \\OPENLOG(1, 1.5, true); syslog(LOG_ERR, \"m\"); syslog(\"3\", 42); syslog(null, null); closelog(); \
         $a = [LOG_ERR, \"x\"]; syslog(...$a); $b = [\"p\", \"f\", 0]; openlog(...$b);"
    )
    .is_ok());
}
