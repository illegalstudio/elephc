//! Purpose:
//! Checks ftp arity, argument-type and class diagnostics before linking.
//!
//! Called from:
//! - The compiler error integration suite.
//!
//! Key details:
//! - Requires no server and no executable fixture: every program is only type-checked.
//! - The `$ftp` parameter is `mixed` and checked at run time, so a wrong connection
//!   argument is not a compile error; the codegen tests cover that `TypeError`.

use super::*;

/// A call with too few or too many arguments reports the function's PHP arity.
#[test]
fn test_ftp_arity_errors() {
    for (source, expected) in [
        ("<?php ftp_connect();", "Function 'ftp_connect' expects 1 to 3 arguments, got 0"),
        ("<?php FTP_SSL_Connect();", "Function 'ftp_ssl_connect' expects 1 to 3 arguments, got 0"),
        (
            "<?php $c = ftp_connect('h'); ftp_login($c);",
            "Function 'ftp_login' expects 3 arguments, got 1",
        ),
        (
            "<?php $c = ftp_connect('h'); ftp_get($c, 'local');",
            "Function 'ftp_get' expects 3 to 5 arguments, got 2",
        ),
        (
            "<?php $c = ftp_connect('h'); ftp_pwd($c, 1);",
            "Function 'ftp_pwd' expects 1 arguments, got 2",
        ),
        ("<?php ftp_close();", "Function 'ftp_close' expects 1 arguments, got 0"),
        (
            "<?php namespace App; $c = ftp_connect('h'); ftp_nb_continue();",
            "Function 'ftp_nb_continue' expects 1 arguments, got 0",
        ),
    ] {
        expect_error(source, expected);
    }
}

/// A scalar parameter rejects an array, an unknown named argument is refused, and the
/// by-reference `$response` of `ftp_alloc()` needs a variable.
#[test]
fn test_ftp_argument_errors() {
    for (source, expected) in [
        (
            "<?php ftp_connect([]);",
            "Function 'ftp_connect' parameter $hostname expects string",
        ),
        (
            "<?php $c = ftp_connect('h'); ftp_chdir($c, []);",
            "Function 'ftp_chdir' parameter $directory expects string",
        ),
        (
            "<?php $c = ftp_connect('h'); ftp_login($c, user: 'u', password: 'p');",
            "Function 'ftp_login' has no parameter $user",
        ),
        (
            "<?php $c = ftp_connect('h'); ftp_alloc($c, 10, 5);",
            "Function 'ftp_alloc' parameter $response must be passed a variable",
        ),
    ] {
        expect_error(source, expected);
    }
}

/// Under `strict_types` the declared scalar parameters accept no weak conversion.
#[test]
fn test_ftp_strict_types_reject_weak_scalars() {
    for source in [
        "<?php declare(strict_types=1); ftp_connect(21);",
        "<?php declare(strict_types=1); ftp_connect('h', '21');",
        "<?php declare(strict_types=1); $c = ftp_connect('h'); ftp_chmod($c, '0644', 'f');",
        "<?php declare(strict_types=1); $c = ftp_connect('h'); ftp_pasv($c, 1);",
    ] {
        let error = check_source(source).expect_err("strict ftp must reject a weak scalar");
        assert!(error.contains("declare(strict_types=1)"), "{error}");
    }
}

/// `FTP\Connection` is final, and a function outside the catalog stays undefined even
/// when it shares the `ftp_` prefix.
#[test]
fn test_ftp_class_and_unknown_function_errors() {
    expect_error(
        "<?php class Mine extends FTP\\Connection {}",
        "Class Mine cannot extend final class FTP\\Connection",
    );
    expect_error("<?php ftp_connect('h'); ftp_nope();", "Undefined function: ftp_nope");
}

/// Direct source cannot name the prelude's session factory or native entry points.
#[test]
fn test_ftp_private_implementation_is_unavailable_to_user_source() {
    for (source, expected) in [
        ("<?php ftp_connect('h'); FTP\\Connection::__elephc_create(0);", "private"),
        ("<?php ftp_connect('h'); new __elephc_ftp_session(0);", "private constructor"),
        ("<?php ftp_connect('h'); elephc_ftp_warnings_clear();", "Undefined function"),
        ("<?php ftp_connect('h'); $f = elephc_ftp_warnings_clear(...);", "Undefined function"),
        ("<?php ftp_connect('h'); __elephc_ftp_out(0);", "Undefined function"),
    ] {
        expect_error(source, expected);
    }
}

/// Valid programs type-check: defaults, named arguments, the class as a type, and a
/// connection passed on without narrowing.
#[test]
fn test_ftp_valid_programs_type_check() {
    for source in [
        "<?php $c = ftp_connect('h', 21, 5); var_dump(ftp_login($c, 'u', 'p'), ftp_pwd($c));",
        "<?php $c = ftp_ssl_connect(hostname: 'h', timeout: 5); ftp_close(ftp: $c);",
        "<?php function f(FTP\\Connection $c): string|false { return ftp_systype($c); } \
         $c = ftp_connect('h'); if ($c instanceof FTP\\Connection) { f($c); }",
        "<?php $c = ftp_connect('h'); $s = fopen('php://memory', 'w+'); \
         ftp_fget($c, $s, 'remote', FTP_ASCII, FTP_AUTORESUME); ftp_alloc($c, 10, $reply);",
        "<?php $c = ftp_connect('h'); ftp_set_option($c, FTP_TIMEOUT_SEC, 10); \
         ftp_set_option($c, FTP_AUTOSEEK, false);",
    ] {
        expect_no_error(source);
    }
}

/// The injected declarations raise no compiler warning of their own: a user sees only
/// diagnostics about the program's code.
#[test]
fn test_ftp_prelude_is_warning_free() {
    let source = "<?php $c = ftp_connect('h'); var_dump(ftp_put($c, 'r', 'l'), ftp_get($c, 'l', 'r'));";
    let result = check_source_full(source).expect("the program must type-check");
    let messages: Vec<String> = result
        .warnings
        .iter()
        .map(|warning| warning.message.clone())
        .collect();
    assert!(messages.is_empty(), "unexpected warnings {messages:?}");
}
