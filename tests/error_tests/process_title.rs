//! Purpose:
//! Verifies the signature diagnostics of `chroot()`, `cli_set_process_title()` and
//! `cli_get_process_title()`.
//!
//! Called from:
//! - The frontend error integration suite (`cargo test --test integration process_title::`).
//!
//! Key details:
//! - PHP declares `chroot(string $directory)`, `cli_set_process_title(string $title)` and
//!   `cli_get_process_title()`. A statically known array is refused at compile time with
//!   PHP's `TypeError` wording; the rest binds at run time.

use super::*;

/// A missing or surplus argument fails before backend lowering, whatever the case of the name.
#[test]
fn test_process_title_arity_errors() {
    for call in [
        "chroot()",
        "CHROOT(\"/\", 1)",
        "cli_set_process_title()",
        "Cli_Set_Process_Title(\"a\", \"b\")",
        "cli_get_process_title(1)",
    ] {
        let name = call.split('(').next().unwrap_or_default().to_ascii_lowercase();
        let error = check_source(&format!("<?php {call};")).expect_err("a wrong argument count must fail");
        assert!(error.to_ascii_lowercase().contains(&name) && error.contains("argument"), "{call}: {error}");
    }
}

/// Refuses an array where PHP's `string` parameters throw `TypeError`, naming the parameter a
/// named argument fills, and accepts only the canonical PHP parameter names.
#[test]
fn test_process_title_argument_errors() {
    for (call, message) in [
        ("chroot([])", "chroot(): Argument #1 ($directory) must be of type string, array given"),
        ("chroot(directory: [1])", "chroot(): Argument #1 ($directory) must be of type string, array given"),
        ("cli_set_process_title([])", "cli_set_process_title(): Argument #1 ($title) must be of type string, array given"),
    ] {
        let error = check_source(&format!("<?php {call};")).expect_err("php throws TypeError");
        assert!(error.contains(message), "{call}: {error}");
    }
    let error = check_source("<?php chroot(path: \"/\");").expect_err("an unknown name must fail");
    assert!(error.contains("$path"), "{error}");
    let error = check_source("<?php cli_set_process_title(name: \"x\");").expect_err("an unknown name must fail");
    assert!(error.contains("$name"), "{error}");
    assert!(check_source(
        "<?php chroot(\"/\"); chroot(directory: \"/tmp\"); \\CHROOT(1); cli_set_process_title(\"t\"); \
         cli_set_process_title(title: 5); cli_set_process_title(null); $t = cli_get_process_title(); \
         $a = [\"x\"]; cli_set_process_title(...$a);"
    )
    .is_ok());
}
