//! Purpose:
//! Regression tests for scalar conversion when an array builtin invokes its callback.
//!
//! Called from:
//! - `cargo test --test codegen_tests_data` through Rust's test harness.
//!
//! Key details:
//! - PHP binds such callbacks in coercive mode, even from a `strict_types=1` file.
//! - Expected text is PHP 8.3's output, deprecation notices aside.

use crate::support::*;

/// Elements convert to the callback's scalar parameter type, and a value PHP cannot convert
/// raises `TypeError` at the call, for literal and variable sources.
#[test]
fn test_array_callback_scalar_elements_convert_like_php() {
    let out = compile_and_run(
        r#"<?php
declare(strict_types=1);
function text(string $s) { return "<$s>"; }
function number(int $i) { return $i; }
function real(float $f) { return $f; }
function join_text(string $c, string $x) { return $c . $x; }
echo json_encode(array_map('text', [123, 4])), "\n";
echo json_encode(array_map(fn(int $x) => $x + 1, ["5"])), "\n";
echo json_encode(array_map('number', ["7", " 8"])), "\n";
echo json_encode(array_map('text', [1.5, 2.0])), "\n";
try { array_map('number', ["9", "abc"]); } catch (TypeError $e) { echo "TypeError\n"; }
$mixed = ["1.5", "x"];
try { array_map(real(...), $mixed); } catch (TypeError $e) { echo "TypeError\n"; }
echo array_reduce([1, 2], 'join_text', ""), "\n";
$sorted = [10, 9];
usort($sorted, fn(string $x, string $y) => strcmp($x, $y));
echo json_encode($sorted), "\n";
"#,
    );
    assert_eq!(
        out,
        "[\"<123>\",\"<4>\"]\n[6]\n[7,8]\n[\"<1.5>\",\"<2>\"]\nTypeError\nTypeError\n12\n[10,9]\n"
    );
}

/// A by-reference walk callback of another scalar type converts each element where it is stored,
/// refuses a value PHP cannot convert, and leaves nothing allocated.
#[test]
fn test_array_walk_by_reference_converts_elements_like_php() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function suffix(string &$v) { $v .= "!"; }
function run() {
    $a = [1, 2]; array_walk($a, 'suffix'); echo json_encode($a), "\n";
    $b = ["3", "4"]; array_walk($b, function (int &$v) { $v *= 2; }); echo json_encode($b), "\n";
    $c = ["1.5", 2]; array_walk($c, function (float &$v) { $v += 1; }); var_dump($c[0], $c[1]);
    $d = [0, "a"]; array_walk($d, function (bool &$v) {}); echo json_encode($d), "\n";
    $e = ["5", "abc"];
    try { array_walk($e, function (int &$v) { $v *= 2; }); } catch (TypeError $x) { echo "TypeError\n"; }
    echo json_encode($e), "\n";
    $f = [new class { function __toString() { return str_repeat("o", 3); } }];
    array_walk($f, function (string &$v) { $v .= "?"; }); echo $f[0], "\n";
    $g = [new class { function __toString() { return str_repeat("p", 3); } }, "z"];
    array_walk($g, function (string $v) { echo $v, "\n"; });
}
run();
"#,
    );
    assert_eq!(
        out.stdout,
        "[\"1!\",\"2!\"]\n[6,8]\nfloat(2.5)\nfloat(3)\n[false,true]\nTypeError\n[10,\"abc\"]\nooo?\nppp\nz\n"
    );
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// `array_walk()` visits string, float, mixed and nested lists, and `usort()` orders float and
/// `bool` lists, releasing the boxed storage they need.
#[test]
fn test_array_walk_and_usort_accept_every_scalar_list() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function order(float $x, float $y): int { return $x <=> $y; }
function run() {
    $a = ["b", "a"]; array_walk($a, function (&$v, $k) { $v = $v . $k; }); echo json_encode($a), "\n";
    $f = [1.5]; array_walk($f, function ($v) { echo $v, "\n"; });
    $m = [1, "x"]; array_walk($m, function ($v, $k) { echo $k, $v; }); echo "\n";
    $n = [[1], [2]]; array_walk($n, function ($v) { echo $v[0]; }); echo "\n";
    $s = [2.5, 1.5, 3.0]; usort($s, fn($x, $y) => $x <=> $y); echo implode(",", $s), "\n";
    $t = [true, false]; usort($t, fn($x, $y) => $x <=> $y); var_dump($t[0], $t[1]);
    $u = [2.5, 1.5]; usort($u, 'order'); echo implode(",", $u), " ", array_sum($u), "\n";
}
run();
run();
"#,
    );
    let once = "[\"b0\",\"a1\"]\n1.5\n011x\n12\n1.5,2.5,3\nbool(false)\nbool(true)\n1.5,2.5 4\n";
    assert_eq!(out.stdout, format!("{once}{once}"));
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// Closures, first-class callables and `call_user_func*()` accept the same statically known
/// scalar conversions as a direct call.
#[test]
fn test_callable_calls_convert_scalars_like_direct_calls() {
    let out = compile_and_run(
        r#"<?php
function number(int $i) { var_dump($i); }
function real(float $f) { var_dump($f); }
function text(string $s) { var_dump($s); }
$g = function (int $x) { var_dump($x); };
$g("42"); $g(true); $g(2.0);
$h = real(...); $h("2.5"); $h(3);
$k = text(...); $k(5);
call_user_func('text', 1.5);
call_user_func_array('number', ["42"]);
call_user_func($g, "8");
"#,
    );
    assert_eq!(
        out,
        "int(42)\nint(1)\nint(2)\nfloat(2.5)\nfloat(3)\nstring(1) \"5\"\nstring(3) \"1.5\"\nint(42)\nint(8)\n"
    );
}

/// A by-reference element a typed property still holds is never converted for a callback's scalar
/// parameter: the call raises PHP's `TypeError` and the property keeps its value and type.
#[test]
fn test_callbacks_refuse_to_retype_references_typed_properties_hold() {
    let out = compile_and_run(
        r#"<?php
class P { public int $n = 5; }
function text(string &$v) { $v .= "x"; }
$p = new P;
$number = [&$p->n];
try { call_user_func_array('text', $number); echo "ok\n"; }
catch (TypeError $e) { echo $e->getMessage(), "\n"; }
var_dump($p->n);
$plain = 7;
$list = [&$plain];
call_user_func_array('text', $list);
var_dump($plain);
"#,
    );
    assert_eq!(
        out,
        "text(): Argument #1 ($v) must be of type string, int given\nint(5)\nstring(2) \"7x\"\n"
    );
}
