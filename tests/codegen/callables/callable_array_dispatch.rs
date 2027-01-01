//! Purpose:
//! Regression tests for static-method callable arrays and `call_user_func*()` callbacks: variadic
//! and by-reference binding through a callable array, named `callback:`/`args:` arguments (with
//! forwarded named arguments, int-keyed hashes and namespaced callback names), and the called
//! class of a static method reached only through runtime callable dispatch.
//!
//! Called from:
//! - `cargo test --test codegen_tests_core callable_array_dispatch` through Rust's test harness.
//!
//! Key details:
//! - Values that must stay unknown at compile time come from `$argc`.
//! - Expected output is PHP 8.5's, except the namespaced callback name, which follows elephc's
//!   documented function-call resolution for string callbacks.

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

/// Verifies a static-method callable array to a variadic method with a by-reference parameter
/// binds that parameter in place and collects every surplus argument into the variadic.
#[test]
fn test_static_variadic_callable_array_with_reference_parameter() {
    let out = compile_and_run(
        r#"<?php
class A {
    static function m(&$x, ...$r) { $x = 9; echo count($r), "\n"; }
    static function n($a, &$x, ...$r) { $x .= $a; return count($r); }
}
$v = 0; ['A', 'm']($v, 1, 2); echo $v, "\n";
$f = ['A', 'm']; $w = 0; $f($w, $argc); echo $w, "\n";
$s = "s"; echo ['A', 'n']('x', $s, 1, 2, 3), $s, "\n";
"#,
    );
    assert_eq!(out, "2\n9\n1\n9\n3sx\n");
}

/// Verifies a named `args:` argument array that is an int-keyed hash reaches the callback
/// through its values, exactly as the positional spelling does.
#[test]
fn test_call_user_func_array_named_args_int_keyed_hash() {
    let out = compile_and_run(
        r#"<?php
function f($a, $b) { return "$a-$b"; }
$h = [5 => 'a', 9 => 'b'];
if ($argc > 5) { $h[1] = 'z'; }
echo call_user_func_array('f', $h), "\n";
echo call_user_func_array('f', args: $h), "\n";
echo call_user_func_array(args: $h, callback: 'f'), "\n";
"#,
    );
    assert_eq!(out, "a-b\na-b\na-b\n");
}

/// Verifies `call_user_func()` with its callback named anywhere forwards the other named
/// arguments to the callback, evaluated in source order.
#[test]
fn test_call_user_func_named_callback_with_named_arguments() {
    let out = compile_and_run(
        r#"<?php
function f($a) { return "f$a"; }
function g($a, $b) { return "g$a$b"; }
function s($m) { echo $m; return $m; }
echo call_user_func(callback: 'f', a: 1), "\n";
echo call_user_func(a: 1, callback: 'f'), "\n";
echo call_user_func(callback: 'g', b: 2, a: 1), "\n";
echo call_user_func(b: s(2), callback: s('g'), a: s(1)), "\n";
$cb = $argc > 5 ? 'f' : 'g';
echo call_user_func(b: 4, callback: $cb, a: 3), "\n";
"#,
    );
    assert_eq!(out, "f1\nf1\ng12\n2g1g12\ng34\n");
}

/// Verifies `static::class` names a class reached only through a runtime callable even when
/// some of its methods (and its parent's) are never emitted.
#[test]
fn test_called_class_through_runtime_callable_with_pruned_methods() {
    let out = compile_and_run(
        r#"<?php
interface I { public function need(); }
class P { public function unused() { return 1; } public static function helper() { return 2; } }
class C extends P implements I {
    public static function who() { echo static::class, "\n"; }
    public function need() { return 3; }
    public function other() {}
}
class B { public static function t() { call_user_func(["C", "who"]); } }
$f = $argc > 5 ? 'x' : 'C::who';
$f();
call_user_func($f);
B::t();
"#,
    );
    assert_eq!(out, "C\nC\nC\n");
}

/// Verifies a named `callback:` string inside a namespace resolves like the positional one
/// (elephc resolves string callbacks with the function-call rules, see docs/php/namespaces.md).
#[test]
fn test_named_callback_literal_resolves_in_namespace() {
    let out = compile_and_run(
        r#"<?php
namespace N;
function helper($x) { return "helper $x"; }
echo call_user_func('helper', 0), "\n";
echo call_user_func(callback: 'helper', x: 1), "\n";
echo call_user_func_array(callback: 'helper', args: [2]), "\n";
echo call_user_func_array(args: [3], callback: 'helper'), "\n";
echo \array_map(callback: 'helper', array: [4])[0], "\n";
"#,
    );
    assert_eq!(out, "helper 0\nhelper 1\nhelper 2\nhelper 3\nhelper 4\n");
}

/// Verifies a static-method callable array with a by-reference parameter keeps the method's
/// declared return type, in arithmetic, a typed property and a typed return.
#[test]
fn test_static_variadic_callable_array_with_reference_parameter_keeps_return_type() {
    let out = compile_and_run(
        r#"<?php
class A { static function n($a, &$x, ...$r): int { return 1 + count($r); } }
class H { public int $p = 0; }
$s = 0; $n = ['A', 'n']('x', $s, 1) + 1; var_dump($n);
$h = new H; $h->p = ['A', 'n']('y', $s, 1, $argc); var_dump($h->p);
function t(): int { $s = 0; return ['A', 'n']('z', $s); }
var_dump(t());
"#,
    );
    assert_eq!(out, "int(3)\nint(3)\nint(1)\n");
}

/// Verifies `call_user_func()` named arguments written before the callback are evaluated first
/// and released exactly once: scalars keep no owner record, a refcounted string is released
/// after the call.
#[test]
fn test_call_user_func_leading_named_arguments_are_released_once() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function f($a) { return is_string($a) ? "s$a" : "i$a"; }
function pick() { echo "p"; return 'f'; }
function lead($v) { echo "l"; return $v; }
echo call_user_func(a: lead(7), callback: pick()), "\n";
echo call_user_func(a: lead(2.5), callback: pick()), "\n";
echo call_user_func(a: lead(true), callback: pick()), "\n";
echo call_user_func(a: lead(str_repeat("x", $argc + 2)), callback: pick()), "\n";
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "lpi7\nlpi2.5\nlpi1\nlpsxxx\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies a `call_user_func()` named argument written before the callback runs first, so a
/// callback variable it assigns (or first defines) is the one called, as in PHP.
#[test]
fn test_call_user_func_leading_named_argument_assigns_callback() {
    let out = compile_and_run(
        r#"<?php
function f($a) { return "f$a"; }
function g($a) { return "g$a"; }
$cb = 'g'; echo call_user_func(a: $cb = 'f', callback: $cb), "\n";
$cb = 'g'; echo call_user_func(callback: $cb, a: $cb = 'f'), "\n";
echo call_user_func(a: $first = 'f', callback: $first), "\n";
function t() { echo call_user_func(a: $n = 5, callback: fn($a) => $a + $n), "\n"; }
t();
"#,
    );
    assert_eq!(out, "ff\ngf\nff\n10\n");
}
