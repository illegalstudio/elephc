//! Purpose:
//! Regression tests for calls to functions that do not exist: PHP compiles them and raises a catchable
//! `Error: Call to undefined function name()` only when the call runs, before its arguments are evaluated.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Expected outputs were taken from `php -n` (PHP 8.5).
//! - Builtins the catalog marks unavailable for the compile target (the macOS gaps of `pcntl`) behave the same way.

use super::*;

/// Never-called wrappers around missing functions must not stop compilation (the `thecodingmachine/safe` shape).
#[test]
fn test_undefined_function_in_uncalled_function_compiles() {
    let out = compile_and_run(
        r#"<?php
function unused_a() { return apcu_cas_x("k", 1, 2); }
function unused_b() { return no_such_ext_fn(); }
echo "ok\n";
"#,
    );
    assert_eq!(out, "ok\n");
}

/// The error is catchable, names the function, and the arguments are never evaluated.
#[test]
fn test_undefined_function_call_throws_error_before_argument_evaluation() {
    let out = compile_and_run(
        r#"<?php
function f() { return nope_fn(side()); }
function side() { echo "side\n"; return 1; }
echo function_exists("nope_fn") ? "y" : "n", "\n";
try { f(); } catch (\Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
$x = 1;
try { echo nope_fn2($x++, side()); } catch (\Error $e) { echo $e->getMessage(), " x=$x\n"; }
"#,
    );
    assert_eq!(
        out,
        "n\nError: Call to undefined function nope_fn()\nCall to undefined function nope_fn2() x=1\n"
    );
}

/// Namespaced spellings follow PHP: unqualified and relative names are namespaced, fully qualified ones are not.
#[test]
fn test_undefined_function_message_follows_namespace_spelling() {
    let out = compile_and_run(
        r#"<?php
namespace Foo;
function t($f) { try { $f(); } catch (\Error $e) { echo $e->getMessage(), "\n"; } }
t(function () { bar(1); });
t(function () { \apcu_x(1); });
t(function () { \Foo\baz(1); });
t(function () { Sub\qux(1); });
t(function () { namespace\quux(); });
"#,
    );
    assert_eq!(
        out,
        "Call to undefined function Foo\\bar()\nCall to undefined function apcu_x()\nCall to undefined function Foo\\baz()\nCall to undefined function Foo\\Sub\\qux()\nCall to undefined function Foo\\quux()\n"
    );
}

/// A first-class callable over a missing function throws when it is evaluated, not at compile time.
#[test]
fn test_undefined_function_first_class_callable_throws_at_runtime() {
    let out = compile_and_run(
        r#"<?php
function g() { return nope_fcc(...); }
echo "compiled\n";
try { g(); } catch (\Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(out, "compiled\nError: Call to undefined function nope_fcc()\n");
}

/// A defined function with the same name keeps resolving normally, and a later declaration wins over nothing.
#[test]
fn test_defined_function_is_not_reported_undefined() {
    let out = compile_and_run(
        r#"<?php
echo later_fn(2), "\n";
function later_fn($v) { return $v * 2; }
"#,
    );
    assert_eq!(out, "4\n");
}

/// A builtin the catalog does not provide on the compile target (macOS has no CPU affinity) is an undefined function.
#[test]
fn test_target_unavailable_builtin_is_undefined_function_at_runtime() {
    if target().platform != Platform::MacOS {
        return;
    }
    let out = compile_and_run(
        r#"<?php
function unused() { return pcntl_getcpuaffinity(); }
foreach (['pcntl_getcpuaffinity', 'pcntl_setcpuaffinity', 'pcntl_sigwaitinfo', 'pcntl_sigtimedwait'] as $name) {
    echo $name, ": ", function_exists($name) ? "y" : "n", "\n";
}
var_dump(function_exists('pcntl_fork'));
function side() { echo "side\n"; return 1; }
try { pcntl_getcpuaffinity(side()); } catch (\Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { pcntl_sigtimedwait([side()]); } catch (\Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(
        out,
        "pcntl_getcpuaffinity: n\npcntl_setcpuaffinity: n\npcntl_sigwaitinfo: n\npcntl_sigtimedwait: n\nbool(true)\nError: Call to undefined function pcntl_getcpuaffinity()\nError: Call to undefined function pcntl_sigtimedwait()\n"
    );
}

/// With no argument that can throw, the try block still keeps its handler: the optimizer must not
/// treat a target-unavailable builtin as non-throwing, nor drop a discarded call to it.
#[test]
fn test_target_unavailable_builtin_without_arguments_stays_catchable() {
    if target().platform != Platform::MacOS {
        return;
    }
    let out = compile_and_run(
        r#"<?php
function aff() { return pcntl_getcpuaffinity(); }
function stmt() { pcntl_getcpuaffinity(); return 5; }
try { pcntl_getcpuaffinity(); } catch (\Error $e) { echo "direct: ", $e->getMessage(), "\n"; }
try { aff(); } catch (\Error $e) { echo "nested: ", $e->getMessage(), "\n"; }
try { echo stmt(), "\n"; } catch (\Error $e) { echo "discarded: ", $e->getMessage(), "\n"; }
echo "end\n";
"#,
    );
    assert_eq!(
        out,
        "direct: Call to undefined function pcntl_getcpuaffinity()\nnested: Call to undefined function pcntl_getcpuaffinity()\ndiscarded: Call to undefined function pcntl_getcpuaffinity()\nend\n"
    );
}
