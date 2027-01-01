//! Purpose:
//! Regression tests for an exception nothing catches in an executable: its frames are unwound,
//! it is reported or handed to the `set_exception_handler()` callback, and the remaining objects
//! still run their destructors.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Expected output and exit statuses come from reference PHP.
//! - Every fixture runs under `--heap-debug` and must end with a clean summary.
//! - The fixtures hide the report text, which holds the path of the source file;
//!   `test_uncaught_report_comes_between_locals_and_globals` checks where it is printed.

use crate::support::*;

/// Shared declarations: `N` prints `~name` when it is destroyed, `T` also throws, `bad()` throws.
const CLASSES: &str = r#"<?php
ini_set("display_errors", "0");
class N {
    public $name;
    function __construct($name) { $this->name = $name; }
    function __destruct() { echo "~", $this->name; }
}
class T extends N {
    function __destruct() { echo "~", $this->name; throw new Exception("t" . $this->name); }
}
function bad($message = "u") { throw new Exception($message); }
"#;

/// Runs `body` after the shared declarations and checks its output, exit status and heap.
fn assert_uncaught(body: &str, stdout: &str, status: i32) {
    let out = compile_and_run_with_heap_debug(&format!("{CLASSES}{body}"));
    assert_eq!(out.stdout, stdout, "{body}\n{}", out.stderr);
    assert_eq!(out.status.code(), Some(status), "{body}\n{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{body}\n{}", out.stderr);
}

/// Verifies: PHP destroys the locals of the active functions before the report, and the script's
/// variables after it.
#[test]
fn test_uncaught_report_comes_between_locals_and_globals() {
    let out = compile_and_run_capture_raw(&format!(
        r#"{CLASSES}ini_set("display_errors", "1");
$g = new N("g");
function f() {{ $x = new N("x"); bad("boom"); }}
f();"#,
    ));
    let (before, report) = out
        .stdout
        .split_once("\nFatal error: Uncaught Exception: boom")
        .unwrap_or_else(|| panic!("no report in {:?}\n{}", out.stdout, out.stderr));
    assert_eq!(before, "~x");
    assert!(report.contains("): f()\n#2 {main}\n  thrown in "), "{report}");
    assert!(report.ends_with("\n~g"), "{report}");
    assert_eq!(out.status.code(), Some(255));
}

/// Verifies: The script's variables, static variables and static properties are destroyed.
#[test]
fn test_uncaught_releases_globals_statics_and_static_properties() {
    assert_uncaught(
        r#"$g = new N("g");
bad();"#,
        "~g",
        255,
    );
    assert_uncaught(
        r#"function keep() { static $s; $s = new N("s"); }
keep();
bad();"#,
        "~s",
        255,
    );
    assert_uncaught(
        r#"class P { static $p; }
P::$p = new N("p");
bad();"#,
        "~p",
        255,
    );
}

/// Verifies: The locals of every active function are destroyed, the innermost first, and `finally`
/// runs.
#[test]
fn test_uncaught_unwinds_every_active_function_first() {
    assert_uncaught(
        r#"function inner() { $x = new N("x"); try { bad(); } finally { echo "F"; } }
function outer() { $y = new N("y"); inner(); }
$g = new N("g");
outer();"#,
        "F~x~y~g",
        255,
    );
}

/// Verifies: An error the runtime raises, in a program without any `throw` of its own in reach,
/// does the same.
#[test]
fn test_uncaught_error_of_the_runtime_unwinds_too() {
    assert_uncaught(
        r#"$g = new N("g");
function f($n) { $x = new N("x"); return intdiv($n, $n - 1); }
f($argc);"#,
        "~x~g",
        255,
    );
}

/// Verifies: Shutdown functions still run, before the script's variables are destroyed.
#[test]
fn test_uncaught_runs_shutdown_functions_before_the_last_destructors() {
    assert_uncaught(
        r#"$g = new N("g");
register_shutdown_function(function () { $q = new N("q"); echo "S"; });
bad();"#,
        "S~q~g",
        255,
    );
}

/// Verifies: An exception in a shutdown function skips the ones still queued, but no destructor.
#[test]
fn test_uncaught_in_a_shutdown_function() {
    assert_uncaught(
        r#"$g = new N("g");
register_shutdown_function(function () { $q = new N("q"); bad(); });
register_shutdown_function(function () { echo "S2"; });
echo "e";"#,
        "e~q~g",
        255,
    );
}

/// Verifies: A callback of a builtin, a fiber and a generator release what they hold.
#[test]
fn test_uncaught_unwinds_callbacks_fibers_and_generators() {
    assert_uncaught(
        r#"$g = new N("g");
$a = [3, 1];
usort($a, function ($p, $q) { $l = new N("l"); bad(); });"#,
        "~l~g",
        255,
    );
    assert_uncaught(
        r#"$g = new N("g");
$f = new Fiber(function () { $x = new N("x"); bad(); });
$f->start();"#,
        "~x~g",
        255,
    );
    assert_uncaught(
        r#"$g = new N("g");
function h() { $l = new N("l"); yield 1; bad(); }
foreach (h() as $v) { echo $v; }"#,
        "1~l~g",
        255,
    );
}

/// Verifies: A generator the script still holds runs its `finally` block.
#[test]
fn test_uncaught_runs_finally_of_an_unfinished_generator() {
    assert_uncaught(
        r#"function gen() { try { yield 1; } finally { echo "F"; } }
$g = gen();
echo $g->current();
bad();"#,
        "1F",
        255,
    );
}

/// Verifies: The exception object is destroyed after the report and before the script's variables.
#[test]
fn test_uncaught_releases_the_exception_object_first() {
    assert_uncaught(
        r#"class E extends Exception { public $o; function __destruct() { echo "~E"; } }
$g = new N("g");
function f() { $e = new E("u"); $e->o = new N("o"); throw $e; }
f();"#,
        "~E~o~g",
        255,
    );
}

/// Verifies: A local's destructor that throws replaces the exception, which becomes its previous
/// one.
#[test]
fn test_uncaught_chains_a_destructor_that_throws_while_unwinding() {
    assert_uncaught(
        r#"set_exception_handler(function ($e) { echo "H", $e->getMessage(), $e->getPrevious()->getMessage(); });
$g = new N("g");
function f() { $x = new T("x"); bad(); }
f();"#,
        "~xHtxu~g",
        0,
    );
}

/// Verifies: Without a handler, a destructor that throws at the end of the script is the last one
/// to run.
#[test]
fn test_uncaught_in_a_shutdown_destructor_stops_the_later_ones() {
    assert_uncaught(
        r#"$a = [new N("a"), new T("t"), new N("c")];
echo "e";"#,
        "e~a~t",
        255,
    );
    assert_uncaught(
        r#"$g = new T("g");
bad();"#,
        "~g",
        255,
    );
}

/// Verifies: An exception in an `eval()` fragment does the same.
#[test]
fn test_uncaught_in_eval() {
    assert_uncaught(
        r#"$g = new N("g");
eval($argc > 0 ? 'function f() { $l = new N("l"); bad(); } f();' : '');"#,
        "~l~g",
        255,
    );
}

/// Verifies: The handler runs once the locals are destroyed, then the shutdown functions, then the
/// script's variables; the status is zero.
#[test]
fn test_uncaught_handler_runs_after_the_unwinding() {
    assert_uncaught(
        r#"set_exception_handler(function ($e) { $h = new N("h"); echo "H", $e->getMessage(); });
$g = new N("g");
register_shutdown_function(function () { $q = new N("q"); echo "S"; });
function f() { $x = new N("x"); bad(); }
f();"#,
        "~xHu~hS~q~g",
        0,
    );
}

/// Verifies: A handler that throws is reported, and one that exits sets the status; both still
/// destroy the script's variables.
#[test]
fn test_uncaught_handler_that_throws_or_exits() {
    assert_uncaught(
        r#"set_exception_handler(function ($e) { $h = new N("h"); echo "H"; bad("v"); });
$g = new N("g");
bad();"#,
        "H~h~g",
        255,
    );
    assert_uncaught(
        r#"set_exception_handler(function ($e) { $h = new N("h"); echo "H"; exit(3); });
$g = new N("g");
bad();"#,
        "H~h~g",
        3,
    );
}

/// Verifies: The handler also gets what a shutdown function or a destructor throws, and the later
/// ones still run.
#[test]
fn test_uncaught_handler_is_called_again_during_the_shutdown() {
    assert_uncaught(
        r#"set_exception_handler(function ($e) { $h = new N("h"); echo "H", $e->getMessage(); });
$g = new N("g");
register_shutdown_function(function () { bad("s"); });
register_shutdown_function(function () { echo "S2"; });
echo "e";"#,
        "eHs~hS2~g",
        0,
    );
    assert_uncaught(
        r#"set_exception_handler(function ($e) { $h = new N("h"); echo "H", $e->getMessage(); });
$a = [new N("1"), new T("2"), new N("3")];
echo "e";"#,
        "e~1~2Ht2~h~3",
        0,
    );
}

/// Verifies: An object only the registered handler still holds is destroyed when the script ends.
#[test]
fn test_uncaught_handler_captures_are_destroyed_at_the_end() {
    assert_uncaught(
        r#"$k = new N("k");
set_exception_handler(function ($e) use ($k) { echo "H"; });
set_error_handler(function () use ($k) { return true; });
unset($k);
echo "e";"#,
        "e~k",
        0,
    );
}
