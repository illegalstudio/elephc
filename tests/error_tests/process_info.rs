//! Purpose:
//! Verifies the signature diagnostics of ext/standard's process information builtins.
//!
//! Called from:
//! - The frontend error integration suite (`cargo test --test integration process_info::`).
//!
//! Key details:
//! - PHP declares `getmyuid()`, `getmygid()`, `getmyinode()`, `getlastmod()`,
//!   `get_current_user()` and `sys_getloadavg()` without parameters, and
//!   `getrusage(int $mode = 0)`.

use super::*;

/// A surplus argument fails before backend lowering, whatever the case of the name.
#[test]
fn test_process_info_arity_errors() {
    for call in [
        "getmyuid(1)",
        "GETMYGID(1)",
        "getmyinode(1)",
        "getlastmod(1)",
        "get_current_user(1)",
        "sys_getloadavg(1)",
        "getrusage(1, 2)",
    ] {
        let name = call.split('(').next().unwrap_or_default().to_ascii_lowercase();
        let error = check_source(&format!("<?php {call};")).expect_err("a wrong argument count must fail");
        assert!(error.to_ascii_lowercase().contains(&name) && error.contains("argument"), "{call}: {error}");
    }
}

/// `getrusage()`'s mode refuses what php's `int` parameter throws `TypeError` for, with php's
/// wording, and accepts only its canonical PHP parameter name.
#[test]
fn test_process_info_getrusage_argument_errors() {
    for (call, given) in [
        ("getrusage([])", "array"),
        ("getrusage(mode: [1])", "array"),
        ("getrusage(\"children\")", "string"),
    ] {
        let error = check_source(&format!("<?php {call};")).expect_err("php throws TypeError");
        assert!(
            error.contains(&format!("getrusage(): Argument #1 ($mode) must be of type int, {given} given")),
            "{call}: {error}"
        );
    }
    let error = check_source("<?php getrusage(who: 1);").expect_err("an unknown name must fail");
    assert!(error.contains("$who"), "{error}");
    assert!(check_source("<?php getrusage(); getrusage(mode: 1); GETRUSAGE(\"1\"); getrusage(true); getrusage(null);").is_ok());
}
