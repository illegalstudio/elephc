//! Purpose:
//! Verifies the signature diagnostics of ext/standard's `crypt()`.
//!
//! Called from:
//! - The frontend error integration suite (`cargo test --test integration crypt::`).
//!
//! Key details:
//! - PHP declares `crypt(string $string, string $salt): string`. It is an ordinary builtin,
//!   so a user function of that name is a redeclaration, as in PHP.

use super::*;

/// A missing or surplus argument fails before backend lowering, whatever the case of the name.
#[test]
fn test_crypt_arity_errors() {
    for call in ["crypt(\"x\")", "CRYPT(\"x\", \"ab\", 1)", "\\Crypt()"] {
        let error = check_source(&format!("<?php {call};")).expect_err("a wrong argument count must fail");
        assert!(error.to_ascii_lowercase().contains("crypt") && error.contains("argument"), "{call}: {error}");
    }
}

/// An array for either parameter is refused with php's `TypeError` wording, an unknown name
/// is refused, and the canonical names bind in any order.
#[test]
fn test_crypt_argument_errors() {
    for (call, message) in [
        ("crypt([], \"ab\")", "crypt(): Argument #1 ($string) must be of type string, array given"),
        ("crypt(\"x\", [1])", "crypt(): Argument #2 ($salt) must be of type string, array given"),
        ("crypt(salt: [], string: \"x\")", "crypt(): Argument #2 ($salt) must be of type string, array given"),
    ] {
        let error = check_source(&format!("<?php {call};")).expect_err("php throws TypeError");
        assert!(error.contains(message), "{call}: {error}");
    }
    let error = check_source("<?php crypt(password: \"x\", salt: \"ab\");").expect_err("an unknown name must fail");
    assert!(error.contains("$password"), "{error}");
    assert!(check_source(
        "<?php crypt(salt: \"ab\", string: \"x\"); crypt(1, 2.5); CRYPT(true, \"ab\"); echo CRYPT_SALT_LENGTH;"
    )
    .is_ok());
}

/// A user function named `crypt` is refused, as PHP's `Cannot redeclare function`.
#[test]
fn test_crypt_cannot_be_redeclared() {
    expect_error(
        "<?php function Crypt(string $string, string $salt): string { return $salt; }",
        "Cannot redeclare built-in function: crypt",
    );
}
