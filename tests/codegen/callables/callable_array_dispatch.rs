//! Purpose:
//! Regression tests for static-method callable arrays and `call_user_func*()` callbacks: variadic
//! binding through a callable array, named `callback:`/`args:` arguments, and the called class
//! of a static method reached only through runtime callable dispatch.
//!
//! Called from:
//! - `cargo test --test codegen_tests_core callable_array_dispatch` through Rust's test harness.
//!
//! Key details:
//! - Values that must stay unknown at compile time come from `$argc`.
//! - Expected output is PHP 8.5's.

use crate::support::*;

/// Verifies a static-method callable array binds each argument of a variadic method separately
/// (issue #2791) through `call_user_func_array()` and a direct `['A', 'm'](...)` call, with and
/// without leading regular parameters, instead of passing the packed argument array as one element.
#[test]
fn test_static_variadic_callable_array_binds_each_argument() {
    let out = compile_and_run(
        r#"<?php
class A {
    public static function who(...$a) { echo count($a), ":", json_encode($a), "\n"; }
    public static function two($x, ...$a) { return $x . "|" . json_encode($a); }
}
call_user_func_array(["A", "who"], [1]);
call_user_func_array(["A", "who"], []);
call_user_func_array(["A", "who"], [$argc, 2, 3]);
["A", "who"](1, 2);
$f = ["A", "who"];
$f($argc);
echo call_user_func_array(["A", "two"], [0, 1, 2]), "\n";
echo ["A", "two"]($argc), "\n";
"#,
    );
    assert_eq!(
        out,
        "1:[1]\n0:[]\n3:[1,2,3]\n2:[1,2]\n1:[1]\n0|[1,2]\n1|[]\n"
    );
}

/// Verifies `call_user_func_array()` accepts named `callback:` and `args:` arguments (issue
/// #2799) in either order, keeps PHP's evaluation order when `args:` is written first, and that
/// `call_user_func()` accepts a named `callback:`.
#[test]
fn test_call_user_func_array_named_arguments() {
    let out = compile_and_run(
        r#"<?php
function f($a, $b) { return "$a-$b"; }
function g(...$x) { return count($x) . ":" . implode(",", $x); }
echo call_user_func_array("f", args: [1, 2]), "\n";
echo call_user_func_array(callback: "f", args: [1, 2]), "\n";
echo call_user_func_array(args: [3, 4], callback: "f"), "\n";
$n = 0;
echo call_user_func_array(args: [++$n, ++$n], callback: $n > 1 ? "f" : "g"), "\n";
echo \CALL_USER_FUNC_ARRAY(args: [$argc, 5], callback: 'F'), "\n";
echo call_user_func(callback: "g"), "\n";
class K { public static function m(...$a) { return "K" . count($a); } }
echo call_user_func_array(["K", "m"], args: [1, 2, 3]), "\n";
"#,
    );
    assert_eq!(out, "1-2\n1-2\n3-4\n1-2\n1-5\n0:\nK3\n");
}

/// Verifies `static::class` and `get_called_class()` name the class of a static method that
/// the program reaches only through a runtime-dispatched callable (issue #2792): a callable
/// array lowered in a class scope, an array or `Class::method` string known only at run time,
/// and an inherited method selected through a subclass name.
#[test]
fn test_called_class_through_runtime_dispatched_callable() {
    let out = compile_and_run(
        r#"<?php
class Other { public static function who() { echo "other ", static::class, " ", get_called_class(), "\n"; } }
class Kid extends Other {}
class B {
    public static function t() { call_user_func(["Other", "who"]); }
    public static function run($cb) { call_user_func($cb); call_user_func_array($cb, []); }
}
B::t();
B::run($argc > 5 ? "x" : ["Kid", "who"]);
B::run($argc > 5 ? "x" : "Other::who");
"#,
    );
    assert_eq!(
        out,
        "other Other Other\nother Kid Kid\nother Kid Kid\nother Other Other\nother Other Other\n"
    );
}
