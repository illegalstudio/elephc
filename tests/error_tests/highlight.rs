//! Purpose:
//! Verifies the signature diagnostics of `highlight_string()`, `highlight_file()`,
//! `show_source()` and `php_strip_whitespace()`.
//!
//! Called from:
//! - The frontend error integration suite (`cargo test --test integration -- error_tests::highlight::`).
//!
//! Key details:
//! - Signatures follow PHP 8.5: `string`, then `bool $return` for the three highlighters, and a
//!   single `string $filename` for `php_strip_whitespace()`.

use super::*;

/// Each function refuses a missing or a surplus argument before backend lowering, under any
/// case and from a namespace.
#[test]
fn test_highlight_arity_errors() {
    for (call, name) in [
        ("highlight_string()", "highlight_string"),
        ("highlight_string(\"a\", true, 1)", "highlight_string"),
        ("HIGHLIGHT_FILE()", "highlight_file"),
        ("highlight_file(\"a\", true, 1)", "highlight_file"),
        ("show_source()", "show_source"),
        ("\\Show_Source(\"a\", false, 1)", "show_source"),
        ("php_strip_whitespace()", "php_strip_whitespace"),
        ("php_strip_whitespace(\"a\", true)", "php_strip_whitespace"),
    ] {
        let error = check_source(&format!("<?php namespace App; {call};")).expect_err("a wrong argument count must fail");
        assert!(error.contains(name) && error.contains("argument"), "{call}: {error}");
    }
}

/// The parameters refuse an array with PHP's `TypeError` wording, and named arguments accept
/// only the PHP parameter names.
#[test]
fn test_highlight_argument_errors() {
    for (call, expected) in [
        ("highlight_string([])", "($string) must be of type string, array given"),
        ("highlight_string(\"a\", [])", "($return) must be of type bool, array given"),
        ("highlight_file([])", "($filename) must be of type string, array given"),
        ("show_source(\"a\", [])", "($return) must be of type bool, array given"),
        ("php_strip_whitespace([])", "($filename) must be of type string, array given"),
    ] {
        let error = check_source(&format!("<?php {call};")).expect_err("an array must fail");
        assert!(error.contains(expected), "{call}: {error}");
    }
    let error = check_source("<?php highlight_string(source: \"a\");").expect_err("an unknown name must fail");
    assert!(error.contains("$source"), "{error}");
    let error = check_source("<?php php_strip_whitespace(file: \"a\");").expect_err("an unknown name must fail");
    assert!(error.contains("$file"), "{error}");
    assert!(check_source(
        "<?php highlight_string(return: true, string: \"a\"); highlight_file(filename: \"a\", return: false); \
         show_source(\"a\", return: true); php_strip_whitespace(filename: \"a\");"
    )
    .is_ok());
}
