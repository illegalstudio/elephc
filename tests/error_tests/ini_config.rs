//! Purpose:
//! Verifies the signature diagnostics of the ini configuration functions: `get_include_path()`,
//! `set_include_path()`, `ini_parse_quantity()`, `get_cfg_var()`, `php_ini_loaded_file()`,
//! `php_ini_scanned_files()`.
//!
//! Called from:
//! - The frontend error integration suite (`cargo test --test integration -- error_tests::ini_config::`).
//!
//! Key details:
//! - Signatures follow PHP 8.5: one `string` argument for the setters and readers and none for
//!   the three getters. `ini_alter()` is an injected PHP wrapper whose helpers only the full
//!   pipeline declares, so its diagnostics are pinned through the CLI in
//!   `tests/codegen/callables/core_ini_config.rs`.

use super::*;

/// Each function refuses a missing or a surplus argument before backend lowering.
#[test]
fn test_ini_config_arity_errors() {
    for (call, name) in [
        ("get_include_path(1)", "get_include_path"),
        ("set_include_path()", "set_include_path"),
        ("set_include_path(\"a\", \"b\")", "set_include_path"),
        ("ini_parse_quantity()", "ini_parse_quantity"),
        ("ini_parse_quantity(\"1K\", 2)", "ini_parse_quantity"),
        ("get_cfg_var()", "get_cfg_var"),
        ("php_ini_loaded_file(1)", "php_ini_loaded_file"),
        ("php_ini_scanned_files(1)", "php_ini_scanned_files"),
    ] {
        let error = check_source(&format!("<?php {call};")).expect_err("a wrong argument count must fail");
        assert!(error.contains(name) && error.contains("argument"), "{call}: {error}");
    }
}

/// The `string` parameters refuse an array with PHP's `TypeError` wording, and named arguments
/// accept only the PHP parameter names.
#[test]
fn test_ini_config_argument_errors() {
    for (call, param) in [
        ("set_include_path([])", "include_path"),
        ("ini_parse_quantity([])", "shorthand"),
        ("get_cfg_var([])", "option"),
    ] {
        let error = check_source(&format!("<?php {call};")).expect_err("an array must fail");
        assert!(error.contains(&format!("(${param}) must be of type string, array given")), "{call}: {error}");
    }
    let error = check_source("<?php set_include_path(path: \"x\");").expect_err("an unknown name must fail");
    assert!(error.contains("$path"), "{error}");
    assert!(check_source(
        "<?php set_include_path(include_path: \"x\"); GET_CFG_VAR(option: \"x\"); ini_parse_quantity(shorthand: \"1K\");"
    )
    .is_ok());
}
