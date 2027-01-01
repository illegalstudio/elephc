//! Purpose:
//! Regression tests for `exit()`/`die()` in an executable: the program unwinds to the end of the
//! script, so objects in locals, globals, statics and static properties run their destructors.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Expected output and exit statuses come from reference PHP.
//! - Every fixture runs under `--heap-debug` and must end with a clean summary.

use crate::support::*;

/// Classes shared by the fixtures: `N` prints `~name` when it is destroyed, `X` also exits.
const CLASSES: &str = r#"<?php
class N {
    public $name;
    function __construct($name) { $this->name = $name; }
    function __destruct() { echo "~", $this->name; }
}
class X extends N {
    function __destruct() { echo "~", $this->name; exit(7); }
}
"#;

/// Runs `body` after the shared classes and checks its output, its exit status and its heap.
fn assert_exit(body: &str, stdout: &str, status: i32) {
    let out = compile_and_run_with_heap_debug(&format!("{CLASSES}{body}"));
    assert_eq!(out.stdout, stdout, "{body}\n{}", out.stderr);
    assert_eq!(out.status.code(), Some(status), "{body}\n{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{body}\n{}", out.stderr);
}

/// Verifies: An object held by a global variable is destroyed.
#[test]
fn test_exit_releases_a_global() {
    assert_exit(
        r#"$g = new N("g");
exit(3);"#,
        "~g",
        3,
    );
}

/// Verifies: An object held by a static variable is destroyed.
#[test]
fn test_exit_releases_a_static_variable() {
    assert_exit(
        r#"function keep() { static $s; $s = new N("s"); }
keep();
exit(3);"#,
        "~s",
        3,
    );
}

/// Verifies: An object held by a static property is destroyed.
#[test]
fn test_exit_releases_a_static_property() {
    assert_exit(
        r#"class P { static $p; }
P::$p = new N("p");
exit(3);"#,
        "~p",
        3,
    );
}

/// Verifies: The locals of every active function are destroyed, the innermost first.
#[test]
fn test_exit_unwinds_every_active_function_first() {
    assert_exit(
        r#"function inner() { $x = new N("x"); $l = [new N("l")]; exit("bye"); }
function outer() { $y = new N("y"); inner(); }
$g = new N("g");
outer();"#,
        "bye~x~l~y~g",
        0,
    );
}

/// Verifies: `catch (Throwable)` and `finally` never see an exit, in `try`, `catch` or `finally`.
#[test]
fn test_exit_runs_no_catch_and_no_finally() {
    let body = r#"function f($where) {
    $x = new N("x");
    try {
        try {
            if ($where == 1) { exit(3); }
            throw new Exception("a");
        } catch (Exception $e) {
            echo $e->getMessage();
            if ($where == 2) { exit(4); }
        } finally {
            echo "F";
            if ($where == 3) { exit(5); }
        }
    } catch (Throwable $t) { echo "no"; } finally { echo "G"; }
}
$g = new N("g");
f(WHERE);"#;
    for (place, stdout, status) in [("1", "~x~g", 3), ("2", "a~x~g", 4), ("3", "aF~x~g", 5)] {
        assert_exit(&body.replace("WHERE", place), stdout, status);
    }
}

/// Verifies: An exit in a callback of a builtin releases what the builtin holds.
#[test]
fn test_exit_unwinds_native_callbacks() {
    assert_exit(
        r#"$g = new N("g");
$a = [3, 1, 2];
usort($a, function ($p, $q) { $l = new N("l"); exit(5); });"#,
        "~l~g",
        5,
    );
}

/// Verifies: An exit inside a fiber or a generator ends the whole program.
#[test]
fn test_exit_ends_fibers_and_generators() {
    assert_exit(
        r#"$g = new N("g");
function values() { $l = new N("l"); try { yield 1; exit(3); } finally { echo "F"; } }
$f = new Fiber(function () { $x = new N("x"); foreach (values() as $v) { echo $v; } });
$f->start();"#,
        "1~l~x~g",
        3,
    );
}

/// Verifies: Shutdown functions run between the locals and the globals, and one of them may exit again.
#[test]
fn test_exit_runs_shutdown_functions_before_destructors() {
    assert_exit(
        r#"$g = new N("g");
register_shutdown_function(function () { $q = new N("q"); echo "S"; exit(5); });
register_shutdown_function(function () { echo "skipped"; });
function f() { $x = new N("x"); exit(2); }
f();"#,
        "~xS~q~g",
        5,
    );
}

/// Verifies: A string status in a shutdown function keeps the earlier status.
#[test]
fn test_exit_keeps_the_status_for_a_string() {
    assert_exit(
        r#"$g = new N("g");
register_shutdown_function(function () { exit("m"); });
exit(2);"#,
        "m~g",
        2,
    );
}

/// Verifies: An exit in a destructor passes a `catch (Throwable)` around the release.
#[test]
fn test_exit_in_a_destructor_during_the_script() {
    assert_exit(
        r#"$g = new N("g");
function f() { $t = new X("t"); try { $t = null; } catch (Throwable $e) { echo "no"; } echo "no"; }
f();"#,
        "~t~g",
        7,
    );
}

/// Verifies: PHP runs no destructor after one that exits at shutdown.
#[test]
fn test_exit_in_a_shutdown_destructor_skips_the_later_ones() {
    assert_exit(
        r#"$list = [new N("a"), new X("x"), new N("c")];
$g = null;
exit(2);"#,
        "~a~x",
        7,
    );
}

/// Verifies: An exception thrown while an exit unwinds replaces it, and the status stays.
#[test]
fn test_exit_replaced_by_a_destructor_exception() {
    assert_exit(
        r#"class T { function __destruct() { echo "~T"; throw new Exception("t"); } }
function f() { $t = new T(); exit(2); }
$g = new N("g");
try { f(); } catch (Exception $e) { echo "caught ", $e->getMessage(); }"#,
        "~Tcaught t~g",
        2,
    );
}

/// Verifies: An exit in an output callback during the final flush drops the buffered bytes.
#[test]
fn test_exit_in_an_output_callback_drops_the_buffer() {
    assert_exit(
        r#"ob_start(function ($bytes) { exit(4); });
echo "lost";
exit(1);"#,
        "",
        4,
    );
}

/// Verifies: An exit in an eval fragment skips its `catch` and `finally` and unwinds the compiled callers.
#[test]
fn test_exit_in_eval_unwinds_compiled_and_eval_frames() {
    assert_exit(
        r#"$g = new N("g");
function f($argc) {
    $x = new N("x");
    try {
        eval($argc > 0 ? 'try { exit(3); } catch (Throwable $e) { echo "no"; } finally { echo "no"; }' : '');
    } catch (Throwable $e) { echo "no"; } finally { echo "no"; }
}
f($argc);"#,
        "~x~g",
        3,
    );
}

/// Verifies: An exit in a compiled function called by an eval fragment skips the handlers of the fragment.
#[test]
fn test_exit_in_a_compiled_function_called_by_eval() {
    assert_exit(
        r#"$g = new N("g");
function h($n) { $x = new N("x"); exit($n); }
eval($argc > 0 ? 'try { h(4); } catch (Throwable $e) { echo "no"; } finally { echo "no"; }' : '');"#,
        "~x~g",
        4,
    );
}

/// Verifies: An exit in the destructor of an eval-declared class ends the program.
#[test]
fn test_exit_in_an_eval_destructor() {
    assert_exit(
        r#"$g = new N("g");
eval($argc > 0 ? 'class E { function __destruct() { echo "~E"; exit(6); } } $e = new E; $e = null; echo "no";' : '');"#,
        "~E~g",
        6,
    );
}
