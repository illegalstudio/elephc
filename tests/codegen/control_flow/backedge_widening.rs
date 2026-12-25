//! Purpose:
//! Regression tests for the back-edge widening family of issue #562: a loop-carried local or an
//! untyped property whose later writes need another representation than its first one.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Expected output was produced by PHP 8.5.
//! - Loop bounds and branch conditions read a parameter so the AST optimizer cannot unroll or
//!   fold the loop away.

use super::*;

/// An `int` accumulator that stores a float keeps the fraction across iterations in every loop
/// form, at top level and in functions, and keeps `int(0)` when the loop never runs. Each
/// iteration read the stored float back through the `int` slot and lost its fraction (#950).
#[test]
fn test_loop_int_accumulator_keeps_float_store() {
    let out = compile_and_run(
        r#"<?php
$t = 0;
for ($i = 0; $i < 3; $i++) { $t = $t + 1.5; }
var_dump($t);
function while_acc(int $n) { $t = 0; $i = 0; while ($i < $n) { var_dump($t); $t += 1.5; $i++; } return $t; }
var_dump(while_acc(3));
var_dump(while_acc(0));
function do_acc() { $w = 0; do { $w = $w * 2 + 1.25; } while ($w < 3); return $w; }
var_dump(do_acc());
function foreach_acc(array $xs) { $u = 1; foreach ($xs as $x) { $u = $u * $x; } return $u; }
var_dump(foreach_acc([1.5, 2, 0.25]));
function branch_acc(int $n) { $c = 0; for ($i = 0; $i < $n; $i++) { if ($i % 2) { $c = $c + 0.5; } else { $c = $c + 1; } } return $c; }
var_dump(branch_acc(4));
function bool_store(int $n) { $b = true; for ($i = 0; $i < $n; $i++) { var_dump($b); $b = 1; } var_dump($b); }
bool_store(2);
function int_acc(int $n) { $s = 0; for ($i = 0; $i < $n; $i++) { $s = $s + $i; } return $s; }
var_dump(int_acc(4));
"#,
    );
    assert_eq!(
        out,
        "float(4.5)\nint(0)\nfloat(1.5)\nfloat(3)\nfloat(4.5)\nint(0)\nfloat(3.75)\nfloat(0.75)\n\
float(3)\nbool(true)\nint(1)\nint(1)\nint(6)\n"
    );
}

/// The widened accumulator's boxed slot releases every value it is given.
#[test]
fn test_loop_int_accumulator_float_store_heap_clean() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function acc(int $n) { $t = 0; for ($i = 0; $i < $n; $i++) { $t += 0.5; } return $t; }
echo acc($argc + 3), "\n";
"#,
    );
    assert_eq!(out.stdout, "2\n");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected clean heap summary, got: {}",
        out.stderr
    );
}

/// An `int|float` local (a counter, or an accumulator a loop widened) takes a `bool` or a
/// string inside a later loop, where no fresh binding can be made: it is one boxed cell, so the
/// store widens it to `mixed` instead of failing with `cannot reassign`. A closure called in the
/// widening loop still reads the stored float.
#[test]
fn test_loop_widened_local_takes_another_kind_later() {
    let out = compile_and_run(
        r#"<?php
for ($i = 0; $i < 3; $i++) {}
for ($k = 0; $k < 2; $k++) { $i = true; }
var_dump($i);
$v = 0; for ($k = 0; $k < 2; $k++) { $v += 0.5; }
for ($k = 0; $k < 2; $k++) { $v = "s"; }
var_dump($v);
$f = function ($x) { return $x + 1; }; $value = 10; $out = 0;
for ($i = 0; $i < 2; $i++) { $out = $f($value); $value = 1.5; }
echo $out, "\n";
"#,
    );
    assert_eq!(out, "bool(true)\nstring(1) \"s\"\n2.5\n");
}

/// A function-body local set to an `int` and reassigned a `float` in one branch is read back
/// as the value of the arm that ran (#770; already fixed, kept as a regression test).
#[test]
fn test_branch_int_then_float_in_function_body() {
    let out = compile_and_run(
        r#"<?php
function g(int $n) { $m = 1; if ($n > 1) { $m = 1.5; } return $m; }
var_dump(g(2), g(1));
function h(int $n) { $m = 2; if ($n > 1) { $m = 0.25; } else { $m = 3; } var_dump($m); return $m * 2; }
var_dump(h(5), h(0));
class C770 { function m(int $n) { $m = 1; if ($n > 1) { $m = 1.5; } return $m; } }
var_dump((new C770)->m(2), (new C770)->m(0));
"#,
    );
    assert_eq!(
        out,
        "float(1.5)\nint(1)\nfloat(0.25)\nint(3)\nfloat(0.5)\nint(6)\nfloat(1.5)\nint(1)\n"
    );
}

/// A raw scalar local a loop stores a `mixed` value read from storage into (an untyped closure
/// result, an untyped array element, a property) reads back the `null`, string or float it was
/// given, and keeps its entry value when the loop never runs. The `int` slot read them back as
/// `int(0)` (#2572).
#[test]
fn test_loop_mixed_value_store_keeps_its_kind() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function mk() { return function ($i) { return $i % 2 ? null : $i; }; }
function opaque_closure(int $n) { $f = mk(); $t = 5; for ($i = 0; $i < $n; $i++) { var_dump($t); $t = $f($i); } var_dump($t); }
opaque_closure(3);
function local_closure(int $n) { $f = fn($i) => $i == 1 ? null : $i * 2; $t = 5; for ($i = 0; $i < $n; $i++) { $t = $f($i); var_dump($t); } }
local_closure(3);
function element(array $arr) { $u = 7; for ($i = 0; $i < count($arr); $i++) { var_dump($u); $u = $arr[$i]; } var_dump($u); }
element([1, null, "s", 2.5]);
function never_runs(array $arr) { $u = 7; foreach ($arr as $k => $_) { $u = $arr[$k]; } var_dump($u); }
never_runs([]);
function prop_store(int $n) { $o = new stdClass; $o->v = "x"; $b = true; for ($i = 0; $i < $n; $i++) { $b = $o->v; } var_dump($b); }
prop_store(2);
"#,
    );
    assert_eq!(
        out.stdout,
        "int(5)\nint(0)\nNULL\nint(2)\nint(0)\nNULL\nint(4)\nint(7)\nint(1)\nNULL\n\
string(1) \"s\"\nfloat(2.5)\nint(7)\nstring(1) \"x\"\n"
    );
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected clean heap summary, got: {}",
        out.stderr
    );
}

/// A loop that copies a widened local into another raw scalar local hands the widening on:
/// the copy reads back the float, `null` or string its source took one iteration earlier, also
/// through a chain of copies. The copy was checked against the source's entry kind only, so
/// its `int` slot truncated the float and read `null` back as `int(0)`.
#[test]
fn test_loop_copy_of_widened_local_keeps_its_kind() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function float_copy(int $n) { $a = 0; $b = 0; for ($i = 0; $i < $n; $i++) { var_dump($a); $a = $b; $b = 1.5; } }
float_copy(3);
function element_copy(array $arr) { $u = 0; $v = 0; for ($i = 0; $i < count($arr); $i++) { var_dump($u); $u = $v; $v = $arr[$i]; } var_dump($u); }
element_copy([1, null, "s", 2.5]);
function chain(int $n) { $x = 0; $y = 0; $z = false; for ($i = 0; $i < $n; $i++) { var_dump($z); $z = $y; $y = $x; $x = 0.5; } }
chain(4);
"#,
    );
    assert_eq!(
        out.stdout,
        "int(0)\nint(0)\nfloat(1.5)\nint(0)\nint(0)\nint(1)\nNULL\nstring(1) \"s\"\n\
bool(false)\nint(0)\nint(0)\nfloat(0.5)\n"
    );
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected clean heap summary, got: {}",
        out.stderr
    );
}

/// A `bool` or `string` local a loop stores a number into reads back the number, whether the
/// store is typed `int`, `int|float` or the plain `mixed` checked arithmetic can produce. The
/// string slot read `$i + 1` back as `"1"`.
#[test]
fn test_loop_bool_or_string_local_keeps_number_store() {
    let out = compile_and_run(
        r#"<?php
function bool_sum(int $n) { $b = false; $i = 0; while ($i < $n) { var_dump($b); $b = $i + 1; $i++; } }
bool_sum(3);
function string_sum(int $n) { $s = "a"; $i = 0; while ($i < $n) { var_dump($s); $s = $i + 1; $i++; } var_dump($s); }
string_sum(3);
string_sum(0);
function string_choice(int $n) { $b = "x"; $i = 0; while ($i < $n) { var_dump($b); $b = ($i % 2 == 0) ? $i : $i + 0.5; $i++; } }
string_choice(3);
function string_flag(int $n) { $s = ""; $i = 0; while ($i < $n) { var_dump($s); $s = $i > 0; $i++; } }
string_flag(3);
function bool_acc(int $n) { $f = false; $acc = 0; for ($i = 0; $i < $n; $i++) { var_dump($f); $f = $acc; $acc += 0.5; } var_dump($f); }
bool_acc(3);
"#,
    );
    assert_eq!(
        out,
        "bool(false)\nint(1)\nint(2)\nstring(1) \"a\"\nint(1)\nint(2)\nint(3)\nstring(1) \"a\"\n\
string(1) \"x\"\nint(0)\nfloat(1.5)\nstring(0) \"\"\nbool(false)\nbool(true)\n\
bool(false)\nint(0)\nfloat(0.5)\nfloat(1)\n"
    );
}

/// A declared local (`bool $b`, `string $s`, `int $u`) keeps converting each loop store to its
/// declared kind, like a parameter, instead of taking the widening an untyped local gets; a
/// declared copy of a widened local converts the float it is handed, with PHP's deprecation.
#[test]
fn test_loop_declared_local_converts_other_kind_stores() {
    let out = compile_and_run(
        r#"<?php
function f(int $n) { bool $b = false; for ($i = 0; $i < $n; $i++) { var_dump($b); $b = $i + 1; } var_dump($b); }
f(3);
function g(int $n) { string $s = "a"; for ($i = 0; $i < $n; $i++) { var_dump($s); $s = $i + 1; } var_dump($s); }
g(3);
function h(array $arr) { int $u = 7; for ($i = 0; $i < count($arr); $i++) { var_dump($u); $u = $arr[$i]; } var_dump($u); }
h([1, "2", 3]);
"#,
    );
    assert_eq!(
        out,
        "bool(false)\nbool(true)\nbool(true)\nbool(true)\nstring(1) \"a\"\nstring(1) \"1\"\n\
string(1) \"2\"\nstring(1) \"3\"\nint(7)\nint(1)\nint(2)\nint(3)\n"
    );
    let out = compile_and_run_capture(
        r#"<?php
function k(int $n) { int $a = 0; $b = 0; for ($i = 0; $i < $n; $i++) { var_dump($a); $a = $b; $b = 1.5; } }
k(3);
"#,
    );
    assert_eq!(out.stdout, "int(0)\nint(0)\nint(1)\n");
    assert!(
        out.stderr.contains("Deprecated: Implicit conversion from float 1.5 to int loses precision"),
        "{}",
        out.stderr
    );
}

/// An untyped static property with a `null` default that later holds an array answers
/// `=== null` and `isset()` from the value it holds, so the lazy-init idiom runs its
/// initializer instead of returning the null slot as an array and crashing (#1933).
#[test]
fn test_untyped_null_static_property_lazy_array() {
    let out = compile_and_run(
        r#"<?php
class L {
    public static $n = null;
    public static function names() {
        if (self::$n === null) { self::$n = ['a', 'b']; }
        return self::$n;
    }
}
var_dump(L::$n === null, isset(L::$n));
echo json_encode(L::names()), json_encode(L::names()), "\n";
var_dump(L::$n === null, isset(L::$n));
"#,
    );
    assert_eq!(
        out,
        "bool(true)\nbool(false)\n[\"a\",\"b\"][\"a\",\"b\"]\nbool(false)\nbool(true)\n"
    );
}

/// The instance and object forms of #1933, and every null probe on a container slot that
/// still holds its `null` default: `===`/`!==` either way round, `==`, `isset`, `empty`,
/// `is_null`, `is_array`, `gettype` and `??`. A concrete array or object is never null.
#[test]
fn test_untyped_null_property_container_null_probes() {
    let out = compile_and_run(
        r#"<?php
class X { public $v = 1; }
class L {
    public static $n = null; public $p = null; public $o = null;
    static function init() { self::$n = ['k' => 1]; }
    static function lazy() { if (self::$n === null) { self::$n = new X; } return self::$n; }
    function set() { $this->p = [1, 2]; $this->o = new X; }
}
$l = new L;
var_dump(null === L::$n, L::$n !== null, L::$n == null, is_array(L::$n), empty(L::$n), gettype(L::$n));
var_dump(L::$n ?? 'dflt', $l->p ?? 'p-dflt', $l->o === null, $l->o !== null, isset($l->o), isset($l->p[0]), is_null($l->o));
L::init(); $l->set();
var_dump(null === L::$n, L::$n !== null, isset(L::$n), is_array(L::$n), empty(L::$n), gettype($l->o));
var_dump($l->p === null, isset($l->p), isset($l->p[1]), $l->o === null, isset($l->o), $l->o->v);
$a = []; $b = [1]; $o = new X;
var_dump($a === null, $b !== null, isset($a), isset($o), $o === null, null !== $o, is_array($a));
"#,
    );
    assert_eq!(
        out,
        "bool(true)\nbool(false)\nbool(true)\nbool(false)\nbool(true)\nstring(4) \"NULL\"\n\
string(4) \"dflt\"\nstring(6) \"p-dflt\"\nbool(true)\nbool(false)\nbool(false)\nbool(false)\nbool(true)\n\
bool(false)\nbool(true)\nbool(true)\nbool(true)\nbool(false)\nstring(6) \"object\"\n\
bool(false)\nbool(true)\nbool(true)\nbool(false)\nbool(true)\nint(1)\n\
bool(false)\nbool(true)\nbool(true)\nbool(true)\nbool(false)\nbool(true)\nbool(true)\n"
    );
}

/// A lazily created object in a `null`-defaulted untyped static or instance property is
/// created once and reused, with a clean heap (#1933).
#[test]
fn test_untyped_null_property_lazy_object_heap_clean() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class X { public $v = 1; }
class L {
    public static $n = null; public $p = null;
    static function f() { if (self::$n === null) { self::$n = new X; self::$n->v++; } return self::$n; }
    function g() { if ($this->p === null) { $this->p = [str_repeat("x", 3)]; } return $this->p; }
}
echo L::f()->v, L::f()->v, "\n";
$l = new L; echo $l->g()[0], count($l->g()), "\n";
"#,
    );
    assert_eq!(out.stdout, "22\nxxx1\n");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected clean heap summary, got: {}",
        out.stderr
    );
}

/// String keys written into an untyped static property initialised with `[]` are kept as an
/// associative array (#1934; already fixed, kept as a regression test).
#[test]
fn test_untyped_empty_static_array_property_string_keys() {
    let out = compile_and_run(
        r#"<?php
class L1934 {
    public static $c = [];
    public static function run(string $k) { self::$c[$k] = 1; }
}
L1934::run('a'); L1934::run('bb');
echo json_encode(L1934::$c), "\n";
"#,
    );
    assert_eq!(out, "{\"a\":1,\"bb\":1}\n");
}
