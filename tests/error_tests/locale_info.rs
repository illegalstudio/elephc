//! Purpose:
//! Verifies the signature diagnostics of ext/standard's locale queries `nl_langinfo()` and
//! `localeconv()`.
//!
//! Called from:
//! - The frontend error integration suite (`cargo test --test integration locale_info::`).
//!
//! Key details:
//! - PHP declares `nl_langinfo(int $item): string|false` and `localeconv(): array`. Both are
//!   ordinary builtins, so a user function of either name is a redeclaration, as in PHP.

use super::*;

/// A missing or surplus argument fails before backend lowering, whatever the case of the name.
#[test]
fn test_locale_info_arity_errors() {
    for call in ["nl_langinfo()", "NL_LANGINFO(1, 2)", "localeconv(1)", "LocaleConv(1, 2)"] {
        let name = call.split('(').next().unwrap_or_default().to_ascii_lowercase();
        let error = check_source(&format!("<?php {call};")).expect_err("a wrong argument count must fail");
        assert!(error.to_ascii_lowercase().contains(&name) && error.contains("argument"), "{call}: {error}");
    }
}

/// `nl_langinfo()`'s item refuses what php's `int` parameter throws `TypeError` for, with php's
/// wording, and accepts only its canonical PHP parameter name.
#[test]
fn test_locale_info_nl_langinfo_argument_errors() {
    for (call, given) in [
        ("nl_langinfo([])", "array"),
        ("nl_langinfo(item: [1])", "array"),
        ("nl_langinfo(\"codeset\")", "string"),
    ] {
        let error = check_source(&format!("<?php {call};")).expect_err("php throws TypeError");
        assert!(
            error.contains(&format!("nl_langinfo(): Argument #1 ($item) must be of type int, {given} given")),
            "{call}: {error}"
        );
    }
    let error = check_source("<?php nl_langinfo(name: 1);").expect_err("an unknown name must fail");
    assert!(error.contains("$name"), "{error}");
    assert!(check_source(
        "<?php nl_langinfo(CODESET); nl_langinfo(item: 1); NL_LANGINFO(\"1\"); nl_langinfo(true); nl_langinfo(null); localeconv(); \\LOCALECONV();"
    )
    .is_ok());
}

/// A user function named like either builtin is refused, as PHP's `Cannot redeclare function`.
#[test]
fn test_locale_info_cannot_be_redeclared() {
    for (source, name) in [
        ("<?php function nl_langinfo(int $item): string|false { return \"custom\"; }", "nl_langinfo"),
        ("<?php function LOCALECONV(): array { return []; }", "localeconv"),
    ] {
        expect_error(source, &format!("Cannot redeclare built-in function: {name}"));
    }
}
