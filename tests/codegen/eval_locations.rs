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

/// Runs a fixture that ends in an uncaught exception, merged output with the path replaced by `F`.
fn run_normalized_fatal(source: &str) -> String {
    let out = compile_and_run_capture_merged(source);
    assert!(!out.success, "the fixture must end in an uncaught exception");
    let (path, rest) = out.stdout.split_once('\n').expect("fixture prints its path first");
    rest.replace(path, "F")
}

/// An exception created inside eval reports the eval'd code file and line; one created by a
/// compiled function that eval calls keeps the compiled file and line; nested evals chain.
#[test]
fn test_eval_exceptions_report_the_evald_code_location() {
    let out = run_normalized(
        r#"<?php
echo __FILE__, "\n";
function mk() { return new RuntimeException("c"); }
$c = $argc > 0 ? '
try { throw new Exception("a"); } catch (Exception $e) { echo $e->getFile(), ":", $e->getLine(), "\n"; }
$z = mk(); echo $z->getFile(), ":", $z->getLine(), "\n";
try { eval("throw new LogicException(\"n\");"); } catch (Exception $e) { echo $e->getFile(), ":", $e->getLine(), "\n"; }
class MyEx extends Exception {}
function thrower() { throw new MyEx("m"); }
try { throw new MyEx("x"); } catch (Exception $e) { echo $e->getFile(), ":", $e->getLine(), "\n"; }
try { thrower(); } catch (Exception $e) { echo $e->getFile(), ":", $e->getLine(), "\n"; }
$p = new Exception("prev"); $o = new RuntimeException("o", 0, $p); echo $o->getPrevious()->getLine(), "\n";
' : '';
eval($c);
"#,
    );
    assert_eq!(
        out,
        "F(14) : eval()'d code:2\n\
         F:3\n\
         F(14) : eval()'d code(4) : eval()'d code:1\n\
         F(14) : eval()'d code:7\n\
         F(14) : eval()'d code:6\n\
         9\n"
    );
}

/// An uncaught exception raised by eval code names the eval'd code in `in` and `thrown in`.
#[test]
fn test_eval_uncaught_exception_names_the_evald_code_location() {
    let out = run_normalized_fatal(
        r#"<?php
echo __FILE__, "\n";
$c = $argc > 0 ? '
$x = 1;
throw new Exception("boom");
' : '';
eval($c);
"#,
    );
    assert!(
        out.contains("Uncaught Exception: boom in F(7) : eval()'d code:3\n")
            && out.contains("  thrown in F(7) : eval()'d code on line 3\n"),
        "{out}"
    );
}

/// debug_print_backtrace() and debug_backtrace() list the eval() frames like php, nested ones too.
#[test]
fn test_eval_frames_appear_in_backtraces() {
    let out = run_normalized(
        r#"<?php
echo __FILE__, "\n";
function f($a) { debug_print_backtrace(); foreach (debug_backtrace() as $fr) { echo ($fr['file'] ?? '-'), ':', $fr['line'] ?? '-', ' ', $fr['function'], "\n"; } }
$c = $argc > 0 ? '
echo "a\n";
f(1);
eval($argc > 0 ? "\n\nf(2);" : "");
' : '';
eval($c);
"#,
    );
    assert_eq!(
        out,
        "a\n\
         #0 F(9) : eval()'d code(3): f(1)\n\
         #1 F(9): eval()\n\
         F(9) : eval()'d code:3 f\n\
         F:9 eval\n\
         #0 F(9) : eval()'d code(4) : eval()'d code(3): f(2)\n\
         #1 F(9) : eval()'d code(4): eval()\n\
         #2 F(9): eval()\n\
         F(9) : eval()'d code(4) : eval()'d code:3 f\n\
         F(9) : eval()'d code:4 eval\n\
         F:9 eval\n"
    );
}
