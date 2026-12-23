//! Purpose:
//! Verifies the signature diagnostics of `get_browser()`.
//!
//! Called from:
//! - The frontend error integration suite (`cargo test --test integration -- error_tests::get_browser::`).
//!
//! Key details:
//! - The signature follows PHP 8.5: `?string $user_agent = null`, then `bool $return_array =
//!   false`. A statically known array is refused at compile time, as the other builtins of the
//!   family refuse it; a value known only at run time throws php's `TypeError` instead.

use super::*;

/// A surplus argument is refused before backend lowering, under any case and from a namespace;
/// zero arguments are allowed.
#[test]
fn test_get_browser_arity_errors() {
    for call in ["get_browser(\"a\", true, 1)", "\\GET_BROWSER(null, false, 0)"] {
        let error = check_source(&format!("<?php namespace App; {call};")).expect_err("a surplus argument must fail");
        assert!(error.contains("get_browser") && error.contains("argument"), "{call}: {error}");
    }
    assert!(check_source("<?php namespace App; get_browser(); Get_Browser(null);").is_ok());
}

/// An array refuses either parameter with PHP's `TypeError` wording, and named arguments accept
/// only the PHP parameter names.
#[test]
fn test_get_browser_argument_errors() {
    for (call, expected) in [
        ("get_browser([])", "get_browser(): Argument #1 ($user_agent) must be of type ?string, array given"),
        ("get_browser(\"a\", [])", "get_browser(): Argument #2 ($return_array) must be of type bool, array given"),
        ("get_browser(return_array: [1])", "get_browser(): Argument #2 ($return_array) must be of type bool, array given"),
    ] {
        let error = check_source(&format!("<?php {call};")).expect_err("an array must fail");
        assert!(error.contains(expected), "{call}: {error}");
    }
    let error = check_source("<?php get_browser(agent: \"a\");").expect_err("an unknown name must fail");
    assert!(error.contains("$agent"), "{error}");
    assert!(check_source("<?php get_browser(return_array: true, user_agent: \"a\");").is_ok());
}
