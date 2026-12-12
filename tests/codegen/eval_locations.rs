//! Purpose:
//! End-to-end tests for the file and line a diagnostic raised inside `eval()` reports.
//!
//! Called from:
//! - `cargo test --test codegen_tests_eval` through Rust's test harness.
//!
//! Key details:
//! - Expected output is php 8.5's, captured with `php -n` on the same fixture: the file is
//!   `FILE(N) : eval()'d code` and the line is the one inside the evaluated string.
//! - The evaluated source is built from `$argc` so it stays opaque to the compiler and runs
//!   through the interpreter instead of being inlined.
//! - The default diagnostic display goes to stderr here, so the fixtures read stdout and stderr
//!   merged in write order; the program prints `__FILE__` first so the test can normalize it.

use crate::support::*;

/// Runs a fixture with stderr merged onto stdout and replaces its script path with `F`.
fn run_normalized(source: &str) -> String {
    let out = compile_and_run_capture_merged(source);
    assert!(out.success, "fixture failed: {}", out.stderr);
    let (path, rest) = out.stdout.split_once('\n').expect("fixture prints its path first");
    rest.replace(path, "F")
}

/// Warnings, `trigger_error`, `error_get_last` and handlers inside eval report the eval'd code
/// location, with php's blank line before the default display.
#[test]
fn test_eval_diagnostics_report_the_evald_code_location() {
    let out = run_normalized(
        r#"<?php
echo __FILE__, "\n";
$c = $argc > 0 ? '
echo $undef;
$arr = [1];
echo $arr["k"];
trigger_error("hi", E_USER_WARNING);
$e = error_get_last();
echo "|", $e["file"], ":", $e["line"], "|\n";
set_error_handler(function ($no, $msg, $file, $line) { echo "H:$msg@$file:$line\n"; return true; });
echo $undef2;
eval("echo \$undef3;");
' : '';
eval($c);
"#,
    );
    assert_eq!(
        out,
        "\nWarning: Undefined variable $undef in F(14) : eval()'d code on line 2\n\
         \nWarning: Undefined array key \"k\" in F(14) : eval()'d code on line 4\n\
         \nWarning: hi in F(14) : eval()'d code on line 5\n\
         |F(14) : eval()'d code:5|\n\
         H:Undefined variable $undef2@F(14) : eval()'d code:9\n\
         H:Undefined variable $undef3@F(14) : eval()'d code(10) : eval()'d code:1\n"
    );
}

/// Reads that must stay silent do not warn: stored nulls, `??`, `isset`, `empty`, and numeric
/// string keys that exist; missing keys warn like php.
#[test]
fn test_eval_array_reads_warn_only_for_missing_keys() {
    let out = run_normalized(
        r#"<?php
echo __FILE__, "\n";
$c = $argc > 0 ? '
$arr = ["a" => null, 5 => 1];
echo $arr["a"] ?? "d", isset($arr["z"]) ? 1 : 0, empty($arr["q"]) ? "e" : "n", "\n";
echo $arr["5"], "\n";
echo $arr["a"], "|\n";
echo $arr[7];
echo $arr["k"];
' : '';
eval($c);
"#,
    );
    assert_eq!(
        out,
        "d0e\n1\n|\n\
         \nWarning: Undefined array key 7 in F(11) : eval()'d code on line 6\n\
         \nWarning: Undefined array key \"k\" in F(11) : eval()'d code on line 7\n"
    );
}

/// A warning raised in eval right after a compiled function ran (same line and next line) keeps
/// the eval'd code location instead of the callee's own file and line.
#[test]
fn test_eval_warning_after_a_compiled_callee_keeps_the_eval_location() {
    let out = run_normalized(
        r#"<?php
echo __FILE__, "\n";
function cf() { $a = []; $q = @$a["m"]; echo $nope; return 1; }
$c = $argc > 0 ? '
$x = cf(); echo $undef1;
$y = cf();
echo $undef2;
' : '';
eval($c);
"#,
    );
    assert_eq!(
        out,
        "\nWarning: Undefined variable $nope in F on line 3\n\
         \nWarning: Undefined variable $undef1 in F(9) : eval()'d code on line 2\n\
         \nWarning: Undefined variable $nope in F on line 3\n\
         \nWarning: Undefined variable $undef2 in F(9) : eval()'d code on line 4\n"
    );
}
