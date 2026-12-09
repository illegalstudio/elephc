//! Purpose:
//! End-to-end coverage for `filter_var()` in dynamically evaluated source.
//!
//! Called from:
//! - `tests/codegen/mod.rs` through the codegen integration suite.

use crate::support::*;

/// Eval supports the scalar validation filters and exposes the shared function
/// contract to dynamic lookup.
#[test]
fn test_eval_filter_var_scalar_validation_filters() {
    let out = compile_and_run(
        r#"<?php
eval('$bool = filter_var("yes", FILTER_VALIDATE_BOOL);
$int = filter_var("42", FILTER_VALIDATE_INT);
$float = filter_var("1.5e2", FILTER_VALIDATE_FLOAT);
echo ($bool ? "Y" : "?") . ":" . $int . ":" . $float . ":" . (function_exists("filter_var") ? "F" : "?");');
"#,
    );
    assert_eq!(out, "Y:42:150:F");
}

/// Eval's scalar validation filters keep php's exact result types and false answers.
///
/// php -n 8.5 prints `YFBILT`: `yes` is true, `off` and `invalid` are false, `42` is the int 42,
/// `1.5e2` is the float 150.0, and `filter_var` is callable by name.
#[test]
fn test_eval_filter_var_scalar_filters_keep_strict_result_types() {
    let out = compile_and_run(
        r#"<?php
eval('echo filter_var("yes", FILTER_VALIDATE_BOOL) ? "Y" : "?";
echo filter_var("off", FILTER_VALIDATE_BOOL) === false ? "F" : "?";
echo filter_var("invalid", FILTER_VALIDATE_BOOL) === false ? "B" : "?";
echo filter_var("42", FILTER_VALIDATE_INT) === 42 ? "I" : "?";
echo filter_var("1.5e2", FILTER_VALIDATE_FLOAT) === 150.0 ? "L" : "?";
echo function_exists("filter_var") ? "T" : "?";');
"#,
    );
    assert_eq!(out, "YFBILT");
}

/// Eval's `filter_var()` reads the options array, defaults, range limits and the IP range flags.
///
/// php -n 8.5 prints `false,3,false,'8.8.8.8',12,NULL` for these six calls. This is the end to
/// end form of the interpreter unit test that used FakeOps, which cannot host the compiled
/// filter prelude eval forwards to.
#[test]
fn test_eval_filter_var_reads_options_defaults_ranges_and_ip_flags() {
    let out = compile_and_run(
        r#"<?php
eval('echo var_export(filter_var("7", FILTER_VALIDATE_INT, ["options" => ["min_range" => 10]]), true), ",";
echo var_export(filter_var("x", FILTER_VALIDATE_INT, ["options" => ["default" => 3]]), true), ",";
echo var_export(filter_var("10.0.0.1", FILTER_VALIDATE_IP, FILTER_FLAG_NO_PRIV_RANGE), true), ",";
echo var_export(filter_var("8.8.8.8", FILTER_VALIDATE_IP, FILTER_FLAG_NO_PRIV_RANGE), true), ",";
echo var_export(filter_var("12", FILTER_VALIDATE_INT, ["options" => ["min_range" => 10, "max_range" => 20]]), true), ",";
echo var_export(filter_var("x", FILTER_VALIDATE_INT, ["flags" => FILTER_NULL_ON_FAILURE]), true);');
"#,
    );
    assert_eq!(out, "false,3,false,'8.8.8.8',12,NULL");
}

/// Every filter the extension has is available to eval, FILTER_VALIDATE_EMAIL included.
///
/// php -n 8.5 returns the address itself. The interpreter used to refuse this filter; the
/// compiled filter prelude implements it.
#[test]
fn test_eval_filter_var_validates_an_email_address() {
    let out = compile_and_run(
        r#"<?php
eval('echo var_export(filter_var("a@b.co", FILTER_VALIDATE_EMAIL), true);');
"#,
    );
    assert_eq!(out, "'a@b.co'");
}
