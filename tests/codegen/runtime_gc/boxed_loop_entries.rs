//! Purpose:
//! Verifies that a value of another type that a loop stores into a local that entered as a scalar
//! reaches the next iteration's reads unchanged, and that every box is released.
//!
//! Called from:
//! - The runtime GC codegen integration suite.
//!
//! Key details:
//! - Every program asserts a clean heap summary along with PHP's output.
//! - Functions take runtime arguments so that constant folding cannot remove the loops.

use crate::support::*;

/// Asserts the output of a program and that it releases every heap block.
pub(super) fn assert_clean(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, expected, "wrong output for: {source}");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "leaked for: {source}\n{}",
        out.stderr
    );
}

/// `return $x` above the store returns the `mixed` value for every scalar type `$x` held first.
#[test]
fn test_boxed_loop_store_is_returned_by_a_later_iteration() {
    assert_clean(
        r#"<?php
function i(int $n, mixed $v) { $x = 5; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $x; } $x = $v; } return 9; }
function f(int $n, mixed $v) { $x = 1.5; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $x; } $x = $v; } return 9.5; }
function s(int $n, mixed $v) { $x = "s"; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $x; } $x = $v; } return "z"; }
function b(int $n, mixed $v) { $x = true; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $x; } $x = $v; } return false; }
$n = $argc + 1;
var_dump(i($n, "q"), i($n, null), i($n, [1, "a"])[1], i($argc, "q"), f($n, "q"), s($n, 7), b($n, "q"));
"#,
        "string(1) \"q\"\nNULL\nstring(1) \"a\"\nint(9)\nstring(1) \"q\"\nint(7)\nstring(1) \"q\"\n",
    );
}

/// Every loop form, store form and boxed source carries the value to the next iteration.
#[test]
fn test_boxed_loop_store_covers_loop_and_store_forms() {
    assert_clean(
        r#"<?php
class P { public mixed $m = "pm"; public static mixed $s = "ps"; public function g(): mixed { return $this->m; } }
function mk(int $n): mixed { return $n > 0 ? "mk" : 1; }
function w(int $n) { $x = 5; $i = 0; while ($i < $n) { if ($i == 1) { return $x; } $x = mk($n); $i++; } return 9; }
function d(int $n) { $x = 5; $i = 0; do { if ($i == 1) { return $x; } $x = mk($n); $i++; } while ($i < $n); return 9; }
function e(P $p) { $x = 5; foreach ([1, 2] as $k) { if ($k == 2) { return $x; } $x = $p->m; } return 9; }
function g(P $p) { $x = 5; foreach ([1, 2] as $k) { if ($k == 2) { return $x; } $x = $p->g(); } return 9; }
function h() { $x = 5; foreach ([1, 2] as $k) { if ($k == 2) { return $x; } $x = P::$s; } return 9; }
function l(array $a) { $x = 5; foreach ([1, 2] as $k) { if ($k == 2) { return $x; } [$x, $y] = $a; } return 9; }
function v(array $a) { $x = 5; foreach ([1, 2] as $k) { if ($k == 2) { return $x; } foreach ($a as $x) { break; } } return 9; }
function u(int $n, mixed $v) { $x = 5; for ($i = 0; $i < $n; $i++, $x = $v) { if ($i == 1) { return $x; } } return 9; }
function c(mixed $v) { $x = 5; $i = 0; while ($i < 1 || ($x = $v)) { if ($i == 1) { return $x; } $i++; } return 9; }
function nested(int $n, mixed $v) { $x = 5; for ($i = 0; $i < $n; $i++) { for ($j = 0; $j < 1; $j++) { if ($i == 1) { return $x; } } $x = $v; } return 9; }
function chain(int $n, mixed $v) { $x = 5; $w = 3; for ($i = 0; $i <= $n; $i++) { if ($i == 2) { return $x; } $x = $w; $w = $v; } return 9; }
$n = $argc + 1; $p = new P(); $a = ["e0", 2];
echo w($n), d($n), e($p), g($p), h(), l($a), v($a), u($n, "u"), c("c"), nested($n, "n"), chain($n, "ch");
"#,
        "mkmkpmpmpse0e0ucnch",
    );
}

/// Copies, array elements, ternaries and closure captures of the local read the boxed value too,
/// in functions, methods, closures and at top level.
#[test]
fn test_boxed_loop_store_reaches_every_destination_and_scope() {
    assert_clean(
        r#"<?php
function copy_it(int $n, mixed $v) { $x = 5; $y = 0; for ($i = 0; $i < $n; $i++) { $y = $x; $x = $v; } return $y; }
function element(int $n, mixed $v) { $x = 5; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return ["k" => $x]; } $x = $v; } return ["k" => 9]; }
function pick(int $n, mixed $v) { $x = 5; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $i > 0 ? $x : 3; } $x = $v; } return 9; }
function capture(int $n, mixed $v) { $x = 5; for ($i = 0; $i < $n; $i++) { if ($i == 1) { $f = function () use ($x) { return $x; }; return $f(); } $x = $v; } return 9; }
class C {
    public function m(int $n, mixed $v) { $x = 5; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $x; } $x = $v; } return 9; }
    public static function s(int $n, mixed $v) { $x = 5; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $x; } $x = $v; } return 9; }
}
$n = $argc + 1;
$g = function (int $n, mixed $v) { $x = 5; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $x; } $x = $v; } return 9; };
echo copy_it($n, "a"), element($n, "b")["k"], pick($n, "c"), capture($n, "d"), (new C())->m($n, "e"), C::s($n, "f"), $g($n, "g");
function mk(int $n): mixed { return $n > 0 ? "h" : 1; }
$x = 5; $y = 0; for ($i = 0; $i < $n; $i++) { $y = $x; $x = mk($n); } echo $y;
"#,
        "abcdefgh",
    );
}

/// A store that a guard narrows to the local's own type keeps the integer.
#[test]
fn test_guarded_loop_store_keeps_the_scalar_local() {
    assert_clean(
        r#"<?php
function g(int $n, mixed $v): int { $x = 5; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $x; } if (is_int($v)) { $x = $v; } } return 9; }
var_dump(g($argc + 1, 7), g($argc + 1, "q"));
"#,
        "int(7)\nint(5)\n",
    );
}

/// The string a local enters the loop with is released when it is boxed, wherever it came from.
#[test]
fn test_boxed_loop_entry_releases_the_string_it_boxes() {
    assert_clean(
        r#"<?php
function literal(int $n, mixed $v) { $x = "s"; for ($i = 0; $i < $n; $i++) { echo $x; $x = $v; } return $x; }
function built(int $n, mixed $v) { $x = "s" . $n; for ($i = 0; $i < $n; $i++) { echo $x; $x = $v; } return $x; }
function param(int $n, string $x, mixed $v) { for ($i = 0; $i < $n; $i++) { echo $i; $y = $x; $x = "p" . $i; } return $y; }
function mk(int $n): mixed { return $n > 0 ? "m" : 1; }
$n = $argc + 1;
echo literal($n, 7), " ", built($n, "q"), " ", param($n, "a", 1), " ";
$t = "t" . $n; for ($i = 0; $i < $n; $i++) { echo $t; $t = mk($n); }
"#,
        "s77 s2qq 01p0 t2m",
    );
}

/// A closure that returns more than integer arithmetic boxes the local it is stored in, and so
/// does arithmetic on a `mixed` operand. The arithmetic of a numeric closure stays an integer.
#[test]
fn test_boxed_loop_store_judges_closure_results_and_arithmetic() {
    assert_clean(
        r#"<?php
function picked(int $n) { $f = function ($v) { return $v > 0 ? "s" : 1; }; $x = 5; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $x; } $x = $f($n); } return 9; }
function same(int $n) { $f = function ($v) { return $v; }; $x = 5; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $x; } $x = $f("q"); } return 9; }
function rebound(int $n) { $f = function ($v) { return $v + 1; }; $x = 5; for ($i = 0; $i < $n; $i++) { if ($i == 2) { return $x; } $x = $f($i); $f = function ($v) { return "r"; }; } return 9; }
function added(int $n, mixed $v) { $x = 5; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $x; } $x = $x + $v; } return 9; }
function total(int $n) { $f = function ($v) { return $v + 1; }; $x = 5; for ($i = 0; $i < $n; $i++) { if ($i == 2) { return $x; } $x += $f($i); } return 9; }
$n = $argc + 2;
var_dump(picked($n), same($n), rebound($n), added($n, 1.5), total($n));
"#,
        "string(1) \"s\"\nstring(1) \"q\"\nstring(1) \"r\"\nfloat(6.5)\nint(8)\n",
    );
}

/// A concrete number or boolean of another type than the local entered with is returned as itself.
#[test]
fn test_concrete_loop_store_is_returned_by_a_later_iteration() {
    assert_clean(
        r#"<?php
function if_(int $n, float $v) { $x = 5; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $x; } $x = $v; } return 9; }
function ib(int $n, bool $v) { $x = 5; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $x; } $x = $v; } return 9; }
function in(int $n, ?int $v) { $x = 5; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $x; } $x = $v; } return 9; }
function iz(int $n) { $x = 5; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $x; } $x = null; } return 9; }
function fi(int $n, int $v) { $x = 2.5; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $x; } $x = $v; } return 9.5; }
function fa(int $n, int $v) { $x = 2.5; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $x; } $x = $v * 2; } return 9.5; }
function fb(int $n, bool $v) { $x = 2.5; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $x; } $x = $v; } return 9.5; }
function bi(int $n, int $v) { $x = false; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $x; } $x = $v; } return true; }
function bf(int $n, float $v) { $x = false; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $x; } $x = $v; } return true; }
$n = $argc + 1;
var_dump(if_($n, 1.5), if_($argc, 1.5), ib($n, true), in($n, null), in($n, 7), iz($n));
var_dump(fi($n, 7), fa($n, 7), fb($n, true), bi($n, 7), bf($n, 1.5));
"#,
        "float(1.5)\nint(9)\nbool(true)\nNULL\nint(7)\nNULL\n\
         int(7)\nint(14)\nbool(true)\nint(7)\nfloat(1.5)\n",
    );
}

/// Arithmetic with a float operand, or with one that may be a float, stores a float in an integer
/// accumulator, however it reaches the local.
#[test]
fn test_float_arithmetic_in_an_integer_loop_local_keeps_the_fraction() {
    assert_clean(
        r#"<?php
function f(int $n, float $v) { $x = 5; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $x; } $x = $x + $v; } return 9; }
function acc(int $n, float $v) { $x = 0; for ($i = 0; $i < $n; $i++) { $x += $v; } return $x; }
function either(int $n, int|float $v) { $x = 5; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $x; } $x = $x + $v; } return 9; }
function store(int $n, int|float $v) { $x = 5; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $x; } $x = $v; } return 9; }
function half(int $n, int $v) { $x = 5; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $x; } $x = $x / $v; } return 9; }
function via(int $n, float $v) { $x = 5; $y = 1; for ($i = 0; $i <= $n; $i++) { if ($i == 2) { return $x; } $x = $y; $y = $y * $v; } return 9; }
function pick(int $n, float $v) { $x = 5; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $x; } $x = $n > 9 ? 3 : $v; } return 9; }
$n = $argc + 1;
var_dump(f($n, 1.5), acc($n, 1.25), acc(0, 1.25), either($n, 1.5), either($n, 2), store($n, 1.5), store($n, 2), half($n, 2), via($n, 1.5), pick($n, 1.5));
"#,
        "float(6.5)\nfloat(2.5)\nint(0)\nfloat(6.5)\nint(7)\nfloat(1.5)\nint(2)\nfloat(2.5)\nfloat(1.5)\nfloat(1.5)\n",
    );
}

/// Every loop form, binding form, destination and scope sees the float a loop stored.
#[test]
fn test_float_loop_store_covers_loops_destinations_and_scopes() {
    assert_clean(
        r#"<?php
function w(int $n, float $v) { $x = 5; $i = 0; while ($i < $n) { if ($i == 1) { return $x; } $x = $v; $i++; } return 9; }
function d(int $n, float $v) { $x = 5; $i = 0; do { if ($i == 1) { return $x; } $x = $v; $i++; } while ($i < $n); return 9; }
function u(int $n, float $v) { $x = 5; for ($i = 0; $i < $n; $i++, $x = $v) { if ($i == 1) { return $x; } } return 9; }
function e() { $x = 5; foreach ([1, 2] as $k) { if ($k == 2) { return $x; } foreach ([1.5, 2.5] as $x) { break; } } return 9; }
function l() { $x = 5; foreach ([1, 2] as $k) { if ($k == 2) { return $x; } [$x, $y] = [1.5, 2.5]; } return 9; }
function nested(int $n, float $v) { $x = 5; for ($i = 0; $i < $n; $i++) { for ($j = 0; $j < 2; $j++) { if ($i == 1) { return $x; } } $x = $v; } return 9; }
function elements(int $n, float $v) { $x = 5; $a = []; for ($i = 0; $i < $n; $i++) { $a[] = $x; $x = $v; } return $a; }
function keyed(int $n, float $v) { $x = 5; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return ["k" => $x]; } $x = $v; } return ["k" => 9]; }
function id($q) { return $q; }
function arg(int $n, float $v) { $x = 5; $r = 0; for ($i = 0; $i < $n; $i++) { $r = id($x); $x = $v; } return $r; }
function capture(int $n, float $v) { $x = 5; for ($i = 0; $i < $n; $i++) { if ($i == 1) { $f = function () use ($x) { return $x; }; return $f(); } $x = $v; } return 9; }
class C {
    public float $p = 1.5;
    public function m(int $n) { $x = 5; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $x; } $x = $this->p; } return 9; }
    public static function s(int $n, float $v) { $x = 5; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $x; } $x = $v; } return 9; }
}
$n = $argc + 1; $v = $argc + 0.5;
$g = function (int $n, float $v) { $x = 5; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $x; } $x = $v; } return 9; };
echo w($n, $v), " ", d($n, $v), " ", u($n, $v), " ", e(), " ", l(), " ", nested($n, $v), " ", implode(",", elements($n, $v)), " ";
echo keyed($n, $v)["k"], " ", arg($n, $v), " ", capture($n, $v), " ", (new C())->m($n), " ", C::s($n, $v), " ", $g($n, $v), " ";
$x = 5; $y = 0; for ($i = 0; $i < $n; $i++) { $y = $x; $x = $x * $v; } var_dump($y);
"#,
        "1.5 1.5 1.5 1.5 1.5 1.5 5,1.5 1.5 1.5 1.5 1.5 1.5 1.5 float(7.5)\n",
    );
}

/// Reads through a type test see the float too, and a loop of integer arithmetic stays an integer.
#[test]
fn test_float_loop_store_changes_type_tests_but_not_integer_loops() {
    assert_clean(
        r#"<?php
function kinds(int $n, float $v) { $x = 5; for ($i = 0; $i < $n; $i++) { echo gettype($x), is_int($x) ? "+" : "-", " "; $x = $x + $v; } }
function find(array $h, int $k): int { $i = 0; while ($i < count($h)) { if ($h[$i] === $k) { return $i; } $i++; } return -1; }
function sum(int $n) { $s = 0; for ($i = 0; $i < $n; $i++) { if ($s > 5) { return $s; } $s += $i * 2; } return $s; }
kinds($argc + 1, 1.5);
var_dump(find([4, 5, 6], $argc + 5), sum($argc + 9));
"#,
        "integer+ double- int(2)\nint(6)\n",
    );
}
