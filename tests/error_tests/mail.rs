//! Purpose:
//! Verifies the signature diagnostics of ext/standard's `mail()`.
//!
//! Called from:
//! - The frontend error integration suite (`cargo test --test integration mail::`).
//!
//! Key details:
//! - PHP declares `mail(string $to, string $subject, string $message,
//!   array|string $additional_headers = [], string $additional_params = ""): bool`.
//! - The message is piped to a command, so the call is refused for a target whose sandbox
//!   forbids spawning a process, as `popen()` is.

use super::*;

/// A missing or surplus argument fails before backend lowering, whatever the case of the name.
#[test]
fn test_mail_arity_errors() {
    for call in ["mail(\"a\", \"s\")", "MAIL(\"a\", \"s\", \"m\", [], \"\", 6)", "\\Mail()"] {
        let error = check_source(&format!("<?php {call};")).expect_err("a wrong argument count must fail");
        assert!(error.contains("mail() takes 3 to 5 arguments"), "{call}: {error}");
    }
}

/// An array for a `string` parameter is refused with php's `TypeError` wording, an unknown name
/// is refused, and both header types and the canonical names are accepted.
#[test]
fn test_mail_argument_errors() {
    for (call, message) in [
        ("mail([], \"s\", \"m\")", "mail(): Argument #1 ($to) must be of type string, array given"),
        ("mail(\"a\", [1], \"m\")", "mail(): Argument #2 ($subject) must be of type string, array given"),
        ("mail(\"a\", \"s\", [])", "mail(): Argument #3 ($message) must be of type string, array given"),
        (
            "mail(\"a\", \"s\", \"m\", [], [])",
            "mail(): Argument #5 ($additional_params) must be of type string, array given",
        ),
    ] {
        let error = check_source(&format!("<?php {call};")).expect_err("php throws TypeError");
        assert!(error.contains(message), "{call}: {error}");
    }
    let error = check_source("<?php mail(\"a\", \"s\", \"m\", headers: []);").expect_err("an unknown name must fail");
    assert!(error.contains("$headers"), "{error}");
    assert!(check_source(
        "<?php mail(\"a\", \"s\", \"m\", [\"X\" => [\"1\"]]); mail(\"a\", \"s\", \"m\", \"X: 1\", \"-f\"); \
         $rest = [\"s\", \"m\"]; mail(\"a\", ...$rest); mail(message: \"m\", subject: \"s\", to: \"a\", additional_params: \"\"); mail(1, 2.5, true);"
    )
    .is_ok());
}

/// A user function named `mail` is refused, as PHP's `Cannot redeclare function`.
#[test]
fn test_mail_cannot_be_redeclared() {
    expect_error("<?php function Mail(string $to): bool { return true; }", "Cannot redeclare built-in function: mail");
}

/// An iOS build refuses the call where it is written, and a macOS build accepts it.
#[test]
fn test_mail_is_refused_where_processes_cannot_spawn() {
    let program = parse(&tokenize("<?php mail(\"a\", \"s\", \"m\");").unwrap()).unwrap();
    for (name, refused) in [("ios-arm64", true), ("ios-sim-arm64", true), ("macos-aarch64", false)] {
        let target = elephc::codegen::platform::Target::parse(name).unwrap();
        match types::check_with_target(&program, target) {
            Ok(_) => assert!(!refused, "{name} must refuse mail()"),
            Err(error) => {
                assert!(refused, "{name}: {}", error.message);
                assert!(error.message.contains(&format!("mail() is not available for the {name} target")), "{name}: {}", error.message);
            }
        }
    }
}
