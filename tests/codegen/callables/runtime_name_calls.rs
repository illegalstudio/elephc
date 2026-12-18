//! Purpose:
//! Regression tests for functions called through a name known only at run time: builtins of a
//! finite candidate set, the catchable errors of an unknown name, callback hosts reached through
//! a name, surplus builtin arguments and untyped variadics behind a runtime callable.
//!
//! Called from:
//! - `cargo test --test codegen_tests_core runtime_name_calls` through Rust's test harness.
//!
//! Key details:
//! - Names come from `$argc`/`$argv` so constant folding cannot resolve them at compile time.
//! - Expected output is PHP 8.5's, except the documented "not linked" error of a builtin named
//!   in an open name set that has no generic runtime wrapper.

use crate::support::*;

/// Verifies a builtin selected at run time from a finite set of literal names is linked even
/// without a generic runtime wrapper (issue #1493), through `$f()` and `call_user_func()`.
#[test]
fn test_runtime_name_builtin_from_finite_candidate_set() {
    let out = compile_and_run(
        r#"<?php
$fn = $argc > 5 ? 'array_key_last' : 'array_key_first';
var_dump($fn([3 => "a", 1 => "b"]));
var_dump(call_user_func($fn, [7 => "x", 2 => "y"]));
$g = $argc > 5 ? 'ucfirst' : 'lcfirst';
echo $g("ABC"), "\n";
"#,
    );
    assert_eq!(out, "int(3)\nint(7)\naBC\n");
}

/// Verifies a runtime name that names nothing throws PHP's catchable errors with the real name
/// (issue #2789): `TypeError` worded for `call_user_func()` and `call_user_func_array()`, and
/// `Error` "Call to undefined function" for `$f()`, instead of an uncatchable fatal.
#[test]
fn test_runtime_name_unknown_function_throws_catchable_errors() {
    let out = compile_and_run(
        r#"<?php
function known($x) { return $x; }
$cb = $argv[0] === 'zz' ? 'known' : 'nope';
try { var_dump(call_user_func($cb, "abc")); }
catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { var_dump(call_user_func_array($cb, ["abc"])); }
catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { var_dump($cb("abc")); }
catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
$open = 'missing_' . $argc;
try { $open(); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
echo "after\n";
"#,
    );
    assert_eq!(
        out,
        "TypeError: call_user_func(): Argument #1 ($callback) must be a valid callback, function \"nope\" not found or invalid function name\n\
TypeError: call_user_func_array(): Argument #1 ($callback) must be a valid callback, function \"nope\" not found or invalid function name\n\
Error: Call to undefined function nope()\n\
Error: Call to undefined function missing_1()\n\
after\n"
    );
}

/// Verifies an uncaught unknown runtime name reports PHP's `Error` with the name instead of the
/// old `Call to undefined function <dynamic>()` fatal.
#[test]
fn test_runtime_name_unknown_function_uncaught_names_the_function() {
    let out = compile_and_run_capture(
        r#"<?php
$f = $argc > 5 ? 'strlen' : 'nope';
$f(1);
"#,
    );
    assert!(!out.success);
    assert!(
        out.stderr.contains("Uncaught Error: Call to undefined function nope()")
            || out.stdout.contains("Uncaught Error: Call to undefined function nope()"),
        "stdout: {}\nstderr: {}",
        out.stdout,
        out.stderr
    );
}

/// Verifies a builtin named in an open runtime name set that has no generic runtime wrapper
/// raises a catchable `Error` naming it, rather than a fatal. This is a documented elephc limit:
/// PHP calls `ucfirst`, but linking a wrapper for every builtin would bloat every binary.
#[test]
fn test_runtime_name_unwrapped_builtin_in_open_set_raises_named_error() {
    let out = compile_and_run(
        r#"<?php
$name = strrev("tsrifcu");
try { echo $name("abc"), "\n"; } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
echo "after\n";
"#,
    );
    assert_eq!(
        out,
        "Error: Cannot call ucfirst() by a name known only at run time: the builtin is not linked \
into this program; call it directly, or pass its name as a string literal or as a first-class callable\nafter\n"
    );
}

/// Verifies `call_user_func()` and `call_user_func_array()` reached through a variable function
/// name or through another `call_user_func()` run the callback (issue #2793) instead of failing
/// to compile with a builtin dispatcher escape.
#[test]
fn test_runtime_name_callback_host_through_a_name() {
    let out = compile_and_run(
        r#"<?php
function who($x) { echo "who $x\n"; return $x * 10; }
$f = "call_user_func";
$f("who", 1);
call_user_func("call_user_func_array", "who", [2]);
$g = "CALL_USER_FUNC_ARRAY";
echo $g("who", [3]), "\n";
"#,
    );
    assert_eq!(out, "who 1\nwho 2\nwho 3\n30\n");
}

/// Verifies a callback host named through a variable still refuses an argument count that
/// cannot bind with PHP's run-time `ArgumentCountError`, rather than failing to compile.
#[test]
fn test_runtime_name_callback_host_keeps_its_arity_errors() {
    let out = compile_and_run(
        r#"<?php
function who($x) { return $x; }
$f = 'call_user_func';
try { $f(); } catch (ArgumentCountError $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
$g = 'call_user_func_array';
try { $g('who'); } catch (ArgumentCountError $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
$h = 'call_user_func_array';
try { $h('who', [1], 3); } catch (ArgumentCountError $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
$k = 'call_user_func_array';
echo $k('who', [4]), "\n";
"#,
    );
    assert_eq!(
        out,
        "ArgumentCountError: call_user_func() expects at least 1 argument, 0 given\n\
ArgumentCountError: call_user_func_array() expects exactly 2 arguments, 1 given\n\
ArgumentCountError: call_user_func_array() expects exactly 2 arguments, 3 given\n\
4\n"
    );
}

/// Verifies a builtin invoked through a runtime name refuses surplus arguments with PHP's
/// `ArgumentCountError` wording (issue #2782), for exact and optional-parameter signatures, while
/// an accepted count still calls it.
#[test]
fn test_runtime_name_builtin_rejects_surplus_arguments() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
$names = ["strlen", "cb"];
$f = $names[count($argv) - 1];
try { var_dump(call_user_func_array($f, ["ab", 2, 3])); }
catch (ArgumentCountError $e) { echo $e->getMessage(), "\n"; }
$t = ["trim", "cb"][count($argv) - 1];
try { var_dump(call_user_func($t, "a", "b", "c")); }
catch (ArgumentCountError $e) { echo $e->getMessage(), "\n"; }
try { var_dump($f("ab", 1)); }
catch (ArgumentCountError $e) { echo $e->getMessage(), "\n"; }
var_dump(call_user_func_array($f, ["abc"]));
var_dump($t(" x ", " "));
"#,
    );
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        "strlen() expects exactly 1 argument, 3 given\n\
trim() expects at most 2 arguments, 3 given\n\
strlen() expects exactly 1 argument, 2 given\n\
int(3)\n\
string(1) \"x\"\n"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies an untyped variadic reached through a runtime callable receives every argument with
/// its own type (issue #2781), whether or not a direct call taught the collector an element
/// type, while a typed variadic keeps coercing to its declared element type.
#[test]
fn test_runtime_name_untyped_variadic_keeps_argument_types() {
    let out = compile_and_run(
        r#"<?php
function cb(...$args) { var_dump($args); }
function direct(...$args) { var_dump($args); }
function typed(int ...$n) { var_dump($n); }
direct("direct");
$f = ["cb", "strlen"][count($argv) - 1];
call_user_func_array($f, ["F", 12, null, "desc"]);
$d = ["direct", "strlen"][count($argv) - 1];
call_user_func_array($d, ["s", 1.5, null]);
$t = ["typed", "strlen"][count($argv) - 1];
call_user_func_array($t, [1, "2"]);
"#,
    );
    assert_eq!(
        out,
        "array(1) {\n  [0]=>\n  string(6) \"direct\"\n}\n\
array(4) {\n  [0]=>\n  string(1) \"F\"\n  [1]=>\n  int(12)\n  [2]=>\n  NULL\n  [3]=>\n  string(4) \"desc\"\n}\n\
array(3) {\n  [0]=>\n  string(1) \"s\"\n  [1]=>\n  float(1.5)\n  [2]=>\n  NULL\n}\n\
array(2) {\n  [0]=>\n  int(1)\n  [1]=>\n  int(2)\n}\n"
    );
}
