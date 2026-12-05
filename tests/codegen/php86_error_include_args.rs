//! Purpose:
//! PHP 8.6's `error_include_args` formatting on native docref warnings.
//!
//! Called from:
//! - `cargo test --test codegen_tests_ext php86_error_include_args`.
//!
//! Key details:
//! - The first covered warning is `file_get_contents()`'s "Failed to open stream";
//!   the formatter is injected only on the 8.6 profile and reads the directive through
//!   `ini_get()`, so both `ini_set()` and `--ini` move the warning text.
//! - PHP 8.5 has no such directive and always keeps the static `function(): message`
//!   shape.

use elephc::php_version::PhpVersion;

use crate::support::*;

/// Formats the evaluated arguments and honours runtime `ini_set()` toggles.
#[test]
fn test_error_include_args_formats_docref_warning_php86() {
    let out = compile_and_run_capture_with_php_version(
        r#"<?php
ini_set('error_include_args', '1');
file_get_contents('/missing-file');
file_get_contents('/missing-file', false, null, 10, 5);
file_get_contents("/a\tb");
ini_set('error_include_args', '0');
file_get_contents('/missing-file');
"#,
        PhpVersion::Php86,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert!(
        out.stderr.contains("Warning: file_get_contents('/missing-file'): Failed to open stream"),
        "{}",
        out.stderr
    );
    assert!(
        out.stderr
            .contains("Warning: file_get_contents('/missing-file', false, NULL, 10, 5): Failed to open stream"),
        "{}",
        out.stderr
    );
    assert!(
        out.stderr.contains("Warning: file_get_contents('/a\\tb'): Failed to open stream"),
        "{}",
        out.stderr
    );
    assert_eq!(
        out.stderr
            .matches("Warning: file_get_contents(): Failed to open stream")
            .count(),
        1,
        "{}",
        out.stderr
    );
}

/// `--ini error_include_args=1` selects the formatter, and `ini_set()` can turn it off.
#[test]
fn test_error_include_args_honours_compile_time_ini_php86() {
    let out = compile_and_run_capture_with_php_version_and_ini(
        r#"<?php
file_get_contents('/missing-file');
ini_set('error_include_args', '0');
file_get_contents('/missing-file');
"#,
        PhpVersion::Php86,
        &[("error_include_args".to_string(), "1".to_string())],
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert!(
        out.stderr.contains("Warning: file_get_contents('/missing-file'): Failed to open stream"),
        "{}",
        out.stderr
    );
    assert_eq!(
        out.stderr
            .matches("Warning: file_get_contents(): Failed to open stream")
            .count(),
        1,
        "{}",
        out.stderr
    );
}

/// The 8.5 profile has no directive: warnings keep their static shape.
#[test]
fn test_error_include_args_is_absent_php85() {
    let out = compile_and_run_capture_with_php_version(
        r#"<?php
ini_set('error_include_args', '1');
file_get_contents('/missing-file');
"#,
        PhpVersion::Php85,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert!(
        out.stderr.contains("Warning: file_get_contents(): Failed to open stream"),
        "{}",
        out.stderr
    );
    assert!(
        !out.stderr.contains("Warning: file_get_contents('/missing-file')"),
        "{}",
        out.stderr
    );
}

/// Formats `fopen()`'s evaluated arguments and falls back to the static shape.
#[test]
fn test_error_include_args_formats_fopen_warning_php86() {
    let out = compile_and_run_capture_with_php_version(
        r#"<?php
ini_set('error_include_args', '1');
fopen('/missing-file', 'r');
fopen('/missing-file', 'r', false, null);
ini_set('error_include_args', '0');
fopen('/missing-file', 'r');
"#,
        PhpVersion::Php86,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert!(
        out.stderr.contains("Warning: fopen('/missing-file', 'r'): Failed to open stream"),
        "{}",
        out.stderr
    );
    assert!(
        out.stderr.contains(
            "Warning: fopen('/missing-file', 'r', false, NULL): Failed to open stream"
        ),
        "{}",
        out.stderr
    );
    assert_eq!(
        out.stderr
            .matches("Warning: fopen(): Failed to open stream")
            .count(),
        1,
        "{}",
        out.stderr
    );
}

/// The 8.5 profile keeps `fopen()`'s static warning even with the directive set.
#[test]
fn test_error_include_args_fopen_is_absent_php85() {
    let out = compile_and_run_capture_with_php_version(
        r#"<?php
ini_set('error_include_args', '1');
fopen('/missing-file', 'r');
"#,
        PhpVersion::Php85,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert!(
        out.stderr.contains("Warning: fopen(): Failed to open stream"),
        "{}",
        out.stderr
    );
    assert!(
        !out.stderr.contains("Warning: fopen('/missing-file'"),
        "{}",
        out.stderr
    );
}

/// `unlink()` always names the path and adds the evaluated arguments on 8.6.
#[test]
fn test_error_include_args_formats_unlink_warning_php86() {
    let out = compile_and_run_capture_with_php_version(
        r#"<?php
ini_set('error_include_args', '1');
unlink('/missing-file');
ini_set('error_include_args', '0');
unlink('/missing-file');
"#,
        PhpVersion::Php86,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert!(
        out.stderr
            .contains("Warning: unlink('/missing-file'): No such file or directory"),
        "{}",
        out.stderr
    );
    assert!(
        out.stderr
            .contains("Warning: unlink(/missing-file): No such file or directory"),
        "{}",
        out.stderr
    );
}

/// The 8.5 profile keeps the unquoted filename and ignores the directive.
#[test]
fn test_error_include_args_unlink_is_absent_php85() {
    let out = compile_and_run_capture_with_php_version(
        r#"<?php
ini_set('error_include_args', '1');
unlink('/missing-file');
"#,
        PhpVersion::Php85,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert!(
        out.stderr
            .contains("Warning: unlink(/missing-file): No such file or directory"),
        "{}",
        out.stderr
    );
    assert!(
        !out.stderr.contains("Warning: unlink('/missing-file')"),
        "{}",
        out.stderr
    );
}

/// `zend.exception_string_param_max_len` bounds the rendered argument strings.
#[test]
fn test_error_include_args_respects_string_param_max_len_php86() {
    let out = compile_and_run_capture_with_php_version(
        r#"<?php
ini_set('error_include_args', '1');
ini_set('zend.exception_string_param_max_len', '3');
file_get_contents('/missing-file');
ini_set('zend.exception_string_param_max_len', '0');
file_get_contents('/missing-file');
ini_set('zend.exception_string_param_max_len', '1000000');
file_get_contents('/missing-file');
"#,
        PhpVersion::Php86,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert!(
        out.stderr
            .contains("Warning: file_get_contents('/mi...'): Failed to open stream"),
        "{}",
        out.stderr
    );
    assert!(
        out.stderr
            .contains("Warning: file_get_contents('...'): Failed to open stream"),
        "{}",
        out.stderr
    );
    assert!(
        out.stderr
            .contains("Warning: file_get_contents('/missing-file'): Failed to open stream"),
        "{}",
        out.stderr
    );
}

/// The same directive moves through compile-time `--ini`.
#[test]
fn test_error_include_args_max_len_from_ini_php86() {
    let out = compile_and_run_capture_with_php_version_and_ini(
        r#"<?php
ini_set('error_include_args', '1');
file_get_contents('/missing-file');
"#,
        PhpVersion::Php86,
        &[
            ("error_include_args".to_string(), "1".to_string()),
            ("zend.exception_string_param_max_len".to_string(), "2".to_string()),
        ],
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert!(
        out.stderr
            .contains("Warning: file_get_contents('/m...'): Failed to open stream"),
        "{}",
        out.stderr
    );
}
