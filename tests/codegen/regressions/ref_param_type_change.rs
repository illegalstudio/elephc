//! Purpose:
//! A write through a by-reference parameter, or through a local bound to it with `$a =& $p`,
//! that changes the value's type must reach the caller like php's does.
//!
//! Called from:
//! - `cargo test --test codegen_tests` through Rust's test harness.
//!
//! Key details:
//! - Every expected string is `php -n` 8.5's output on the same program.
//! - php checks a by-reference parameter's declared type on entry only; a later write may store
//!   any type, so the cell has to be boxed for a callee and its callers to agree.

use crate::support::*;

/// Any store whose type is not the declared plain scalar's has to widen the parameter, not only
/// the ones that merge to a union: `$x = null` into `int &$x` printed `int(9223372036854775806)`
/// and the same store through an alias exited 139.
#[test]
fn test_ref_param_store_outside_declared_scalar() {
    let out = compile_and_run(
        r#"<?php
function t_nil(int &$x) { $x = null; var_dump($x); }
function t_nil_alias(int &$x) { $a =& $x; $a = null; var_dump($x); }
function t_str(int &$x) { $x = "s"; var_dump($x); }
function t_float(int &$x) { $x = 1.5; var_dump($x); }
function t_int_in_float(float &$x) { $x = 2; var_dump($x); }
function t_nil_str(string &$x) { $x = null; var_dump($x); }
function t_keep(int &$x) { $x = $x + 1; var_dump($x); }
$a = 1; t_nil($a); var_dump($a);
$b = 1; t_nil_alias($b); var_dump($b);
$c = 1; t_str($c); var_dump($c);
$d = 1; t_float($d); var_dump($d);
$e = 1.5; t_int_in_float($e); var_dump($e);
$f = "x"; t_nil_str($f); var_dump($f);
$g = 1; t_keep($g); var_dump($g);
"#,
    );
    assert_eq!(
        out,
        "NULL\nNULL\nNULL\nNULL\nstring(1) \"s\"\nstring(1) \"s\"\nfloat(1.5)\nfloat(1.5)\n\
int(2)\nint(2)\nNULL\nNULL\nint(2)\nint(2)\n"
    );
}

/// An `int &$x` that can overflow follows the rule int locals follow: it stays a raw cell only
/// when every observation is an int, and otherwise promotes to float at PHP_INT_MAX like php.
/// It used to stop with "integer overflow in arithmetic whose result is used as an int".
#[test]
fn test_ref_param_overflow_promotes_when_observed() {
    let out = compile_and_run(
        r#"<?php
function inc(int &$x) { $x++; var_dump($x); }
function add(int &$x) { $x += 1; var_dump($x); }
function bump(int &$x) { $x++; }
function bump_loop(int &$x, int $n) { for ($i = 0; $i < $n; $i++) { $x++; } }
$c = PHP_INT_MAX; inc($c); var_dump($c);
$d = PHP_INT_MAX; add($d); var_dump($d);
$e = PHP_INT_MAX; bump($e); var_dump($e);
$f = 5; bump_loop($f, 1000); echo $f, "\n";
$g = 0; bump($g); bump($g); $h = $g + 1; echo $h, "\n";
"#,
    );
    assert_eq!(
        out,
        "float(9.223372036854776E+18)\nfloat(9.223372036854776E+18)\n\
float(9.223372036854776E+18)\nfloat(9.223372036854776E+18)\n\
float(9.223372036854776E+18)\n1005\n3\n"
    );
}

/// A mixed or unknown value stored into an `int &$x` reaches the caller as php stores it. Its type
/// is only known once the body is walked, so the check runs again with the parameter widened;
/// `$x = $arr['k']` and `$x = f()` both read back `int(0)` before.
#[test]
fn test_ref_param_mixed_store_keeps_value() {
    let out = compile_and_run(
        r#"<?php
function f_mixed() { return $GLOBALS['argc'] > 5 ? 1 : "str"; }
function m1(int &$x, array $arr) { $x = $arr['k']; var_dump($x); }
function m2(int &$x) { $x = f_mixed(); var_dump($x); }
$a = 1; m1($a, ['k' => 'abc']); var_dump($a);
$b = 1; m2($b); var_dump($b);
"#,
    );
    assert_eq!(
        out,
        "string(3) \"abc\"\nstring(3) \"abc\"\nstring(3) \"str\"\nstring(3) \"str\"\n"
    );
}

/// `function t(int &$x) { $a =& $x; $a = "s"; }` exited 139 and `array &$x` was refused with
/// "cannot reassign $a from array to string".
#[test]
fn test_ref_param_alias_write_changes_type() {
    let out = compile_and_run(
        r#"<?php
function t_int(int &$x) { $a =& $x; $a = "s"; var_dump($x); }
function t_arr(array &$x) { $a =& $x; $a = "s"; var_dump($x); }
function t_any(&$x) { $a =& $x; $a = "s"; var_dump($x); }
function t_null(?int &$x) { $a =& $x; $a = [1]; var_dump($x); }
$v = 1; t_int($v); var_dump($v);
$w = [1]; t_arr($w); var_dump($w);
$u = 1.5; t_any($u); var_dump($u);
$n = 4; t_null($n); var_dump($n);
"#,
    );
    assert_eq!(
        out,
        "string(1) \"s\"\nstring(1) \"s\"\nstring(1) \"s\"\nstring(1) \"s\"\nstring(1) \"s\"\nstring(1) \"s\"\n\
array(1) {\n  [0]=>\n  int(1)\n}\narray(1) {\n  [0]=>\n  int(1)\n}\n"
    );
}

/// A cursor stored from a local that is only ever an int stays a raw int cell, and a local that
/// may hold a string widens the parameter: both read back as php prints them.
#[test]
fn test_ref_param_store_from_typed_local() {
    let out = compile_and_run(
        r#"<?php
function lex(string $s, int &$i): int {
    $j = $i;
    while ($j < strlen($s) && $s[$j] !== ',') { $j = $j + 1; }
    $i = $j;
    return $j;
}
function lex2(int &$i, $m) {
    $j = $i;
    if ($m) { $j = $m; }
    $i = $j;
}
function skip(string $s, int &$cursor): bool {
    $n = 0;
    do {
        $len = strspn($s, " \t", $cursor);
        $n += $len;
        $cursor += $len;
        if (isset($s[$cursor])) { return 0 < $n; }
    } while (false);
    return 0 < $n;
}
function tag(string $v, int &$i): int {
    $tagLength = strcspn($v, ",", $i + 1);
    $next = $i + $tagLength + 1;
    $next += strspn($v, " ", $next);
    $i = $next;
    return $tagLength;
}
$sc = 1; var_dump(skip("a  b", $sc), $sc);
$tc = 0; tag("!ab, c", $tc); var_dump($tc);
$p = 0; lex("ab,c", $p); var_dump($p);
$q = 1; lex2($q, "str"); var_dump($q);
"#,
    );
    assert_eq!(out, "bool(true)\nint(3)\nint(3)\nint(2)\nstring(3) \"str\"\n");
}

/// `sort()` / `rsort()` over a by-reference variadic collector move the callers' references, so a
/// write through an element after the sort reaches the variable now at that position, as php's.
#[test]
fn test_ref_variadic_collector_keeps_its_references_through_sort() {
    let out = compile_and_run(
        r#"<?php
function a8(int &...$xs) { sort($xs); $xs[0] = "s0"; }
$k = 2; $l = 1; a8($k, $l); var_dump($k, $l);
function a9(int &...$xs) { rsort($xs); $xs[0] = "r0"; }
$m = 1; $n = 2; a9($m, $n); var_dump($m, $n);
"#,
    );
    assert_eq!(out, "int(2)\nstring(2) \"s0\"\nint(1)\nstring(2) \"r0\"\n");
}

/// `unset($xs[$i])` on a by-reference variadic collector removes the element and leaves the other
/// elements bound to the callers' variables, so a later write reaches them.
#[test]
fn test_ref_variadic_collector_supports_unset_of_an_element() {
    let out = compile_and_run(
        r#"<?php
function p1(int &...$xs) { unset($xs[1]); $xs[2] = "w2"; return count($xs); }
$c1 = 1; $d1 = 2; $e1 = 3; var_dump(p1($c1, $d1, $e1)); var_dump($c1, $d1, $e1);
function p2(int &...$xs) { unset($xs[1]); $xs[0] = "w0"; return array_keys($xs); }
$c2 = 1; $d2 = 2; $e2 = 3; var_dump(p2($c2, $d2, $e2)); var_dump($c2, $d2, $e2);
function p3(int &...$xs) { unset($xs[0]); $xs[2] = "w2"; $xs[1] = "w1"; }
$c3 = 1; $d3 = 2; $e3 = 3; p3($c3, $d3, $e3); var_dump($c3, $d3, $e3);
"#,
    );
    let expected = "int(2)\nint(1)\nint(2)\nstring(2) \"w2\"\narray(2) {\n  [0]=>\n  int(0)\n  [1]=>\n  int(2)\n}\nstring(2) \"w0\"\nint(2)\nint(3)\nint(1)\nstring(2) \"w1\"\nstring(2) \"w2\"\n";
    assert_eq!(out, expected);
}

/// A by-value foreach over a collector that wrote into it kept walking its own snapshot: the write
/// split the table and the cell write-back freed the table the loop was on.
#[test]
fn test_foreach_over_ref_variadic_collector_survives_writes_in_the_body() {
    let out = compile_and_run(
        r#"<?php
function f1(int &...$xs) { unset($xs[0]); $n = 0; foreach ($xs as $k => $v) { $n++; $xs[$k] = "f$k"; } echo "n=$n\n"; }
function g1() { $a = 1; $b = 2; $c = 3; $d = 4; f1($a, $b, $c, $d); var_dump($a, $b, $c, $d); }
g1();
function f2(int &...$xs) { unset($xs[3]); $n = 0; foreach ($xs as $k => $v) { $n++; $xs[99] = 5; } echo "n=$n\n"; }
function g2() { $a = 1; $b = 2; $c = 3; $d = 4; f2($a, $b, $c, $d); var_dump($a, $b, $c, $d); }
g2();
"#,
    );
    assert_eq!(
        out,
        "n=3\nint(1)\nstring(2) \"f1\"\nstring(2) \"f2\"\nstring(2) \"f3\"\nn=3\nint(1)\nint(2)\nint(3)\nint(4)\n"
    );
}

/// Under `strict_types` a mixed variable binds to `int &$x` only when it already is an int, and a
/// fractional float binds weakly with php's deprecation, converting the variable.
#[test]
fn test_ref_param_scalar_entry_follows_the_callers_strict_types() {
    let strict = compile_and_run(
        r#"<?php
declare(strict_types=1);
function f(int &$x) { var_dump($x); }
function viaMixed(mixed $v) { try { f($v); } catch (TypeError $e) { echo substr($e->getMessage(), 0, 62), "\n"; } }
viaMixed(1.5); viaMixed("7"); viaMixed(5);
"#,
    );
    assert_eq!(
        strict,
        "f(): Argument #1 ($x) must be of type int, float given, called\nf(): Argument #1 ($x) must be of type int, string given, calle\nint(5)\n"
    );
    let weak = compile_and_run(
        r#"<?php
function f(int &$x) { var_dump($x); }
function viaMixed(mixed $v) { f($v); var_dump($v); }
viaMixed(2.0); viaMixed("7");
"#,
    );
    assert_eq!(weak, "int(2)\nint(2)\nint(7)\nint(7)\n");
}

/// A function reached by name binds the caller's variable through php's coercion rules and
/// rewrites it, whatever the variable's static type; a use(&$x) closure, a re-entrant write and
/// array_walk all see the converted cell.
#[test]
fn test_dynamic_call_binds_by_ref_scalar_param_like_php() {
    let out = compile_and_run(
        r#"<?php
function f(int &$x) { var_dump($x); }
function bump(int &$x) { $x++; }
function viaClosure(int &$x) { $c = function () use (&$x) { $x = 77; }; $c(); }
function reenter(int &$x) { global $outer; $outer = 42; var_dump($x); }
function run(mixed $v, mixed $w) { $fn = 'f'; $fn($v); var_dump($v); $fn($w); var_dump($w); }
run("7", 1.5);
$g = "10"; $f2 = 'bump'; $f2($g); var_dump($g);
$z = "1"; $f3 = 'viaClosure'; $f3($z); var_dump($z);
$outer = "4"; $f4 = 'reenter'; $f4($outer); var_dump($outer);
$arr = ["1", "2"]; array_walk($arr, 'bump'); var_dump($arr);
"#,
    );
    assert!(out.starts_with("int(7)\nint(7)\n"), "{out}");
    assert!(out.contains("int(1)\nint(1)\nint(11)\nint(77)\nint(42)\nint(42)\n"), "{out}");
    assert!(out.ends_with("array(2) {\n  [0]=>\n  int(2)\n  [1]=>\n  int(3)\n}\n"), "{out}");
}

/// A method reached as an array callable, a first-class callable or `Closure::fromCallable`
/// binds the caller's variable like a function does, including a method that keeps the
/// reference (`$this->r = &$x`).
#[test]
fn test_method_callable_binds_by_ref_scalar_param_like_php() {
    let out = compile_and_run(
        r#"<?php
class K {
    public $r;
    function bump(int &$x) { $x++; }
    function keep(int &$x) { $this->r = &$x; }
    static function sbump(int &$x) { $x += 2; }
}
function go(K $k, mixed $a, mixed $b, mixed $c) {
    $f = [$k, 'bump']; $f($a); var_dump($a);
    $g = $k->bump(...); $g($b); var_dump($b);
    $h = Closure::fromCallable([$k, 'keep']); $h($c); $k->r = 99; var_dump($c);
    $s = 'K::sbump'; $d = "4"; $s($d); var_dump($d);
}
go(new K, "5", "6", "7");
$arr = ["1", "2"]; array_walk($arr, [new K, 'bump']); var_dump($arr);
"#,
    );
    assert_eq!(
        out,
        "int(6)\nint(7)\nint(99)\nint(6)\narray(2) {\n  [0]=>\n  int(2)\n  [1]=>\n  int(3)\n}\n"
    );
}

/// The same check names a method `C::m()` and a static method `C::s()`, as php does.
#[test]
fn test_ref_param_scalar_entry_type_error_names_the_method() {
    let out = compile_and_run(
        r#"<?php
class C {
    public function m(int &$x): void { }
    public static function s(string &$x): void { }
}
function mk(mixed $v): mixed { return $v; }
$o = new C();
$a = mk("abc"); $b = mk([1]);
try { $o->m($a); echo "ok\n"; } catch (TypeError $e) { echo str_replace(__FILE__, 'F', $e->getMessage()), "\n"; }
try { C::s($b); echo "ok\n"; } catch (TypeError $e) { echo str_replace(__FILE__, 'F', $e->getMessage()), "\n"; }
"#,
    );
    assert_eq!(
        out,
        "C::m(): Argument #1 ($x) must be of type int, string given, called in F on line 9\nC::s(): Argument #1 ($x) must be of type string, array given, called in F on line 10\n"
    );
}

/// A `mixed` variable bound to a plain scalar by-reference parameter is checked at the call: php
/// raises `g(): Argument #N ($x) must be of type T, U given, called in F on line N` for a
/// non-numeric string, null or an array, and converts a numeric string, a bool or a whole float
/// in place (the caller reads the converted value afterwards).
#[test]
fn test_ref_param_scalar_entry_type_error_from_mixed_variable() {
    let out = compile_and_run(
        r#"<?php
function g(int &$x): void { $x = $x . "" === "x" ? 0 : $x; }
function r(int &$x): int { return $x + 1; }
function t(string &$s): void { }
function mk(mixed $v): mixed { return $v; }
$s = mk("abc"); $ns = mk("12"); $fl = mk(2.0); $nu = mk(null); $arr = mk([1]); $b = mk(true); $i = mk(7);
try { g($s); echo "ok\n"; } catch (TypeError $e) { echo str_replace(__FILE__, 'F', $e->getMessage()), "\n"; }
var_dump($s);
try { g($nu); echo "ok\n"; } catch (TypeError $e) { echo str_replace(__FILE__, 'F', $e->getMessage()), "\n"; }
var_dump($nu);
try { g($arr); echo "ok\n"; } catch (TypeError $e) { echo str_replace(__FILE__, 'F', $e->getMessage()), "\n"; }
try { var_dump(r($ns)); } catch (TypeError $e) { echo str_replace(__FILE__, 'F', $e->getMessage()), "\n"; }
var_dump($ns);
try { var_dump(r($fl)); } catch (TypeError $e) { echo str_replace(__FILE__, 'F', $e->getMessage()), "\n"; }
var_dump($fl);
try { var_dump(r($b)); } catch (TypeError $e) { echo str_replace(__FILE__, 'F', $e->getMessage()), "\n"; }
var_dump($b);
try { t($i); echo "ok\n"; } catch (TypeError $e) { echo str_replace(__FILE__, 'F', $e->getMessage()), "\n"; }
var_dump($i);
try { t($arr); echo "ok\n"; } catch (TypeError $e) { echo str_replace(__FILE__, 'F', $e->getMessage()), "\n"; }
"#,
    );
    assert_eq!(
        out,
        "g(): Argument #1 ($x) must be of type int, string given, called in F on line 7\nstring(3) \"abc\"\ng(): Argument #1 ($x) must be of type int, null given, called in F on line 9\nNULL\ng(): Argument #1 ($x) must be of type int, array given, called in F on line 11\nint(13)\nint(12)\nint(3)\nint(2)\nint(2)\nint(1)\nok\nstring(1) \"7\"\nt(): Argument #1 ($s) must be of type string, array given, called in F on line 20\n"
    );
}

/// A local that is by-ref bound, captured by reference, a list()/foreach target or stored a
/// string on a branch, and a by-value parameter the body overwrites, stay unknown: the by-ref
/// int parameter widens and reads back what php prints. A plain counting loop reads back an int.
#[test]
fn test_ref_param_store_from_unprovable_local() {
    let out = compile_and_run(
        r#"<?php
function byref(&$z) { $z = "s"; }
function a(int &$i, $m) { $j = 5; byref($j); $i = $j; }
function b(int &$i) { $j = 5; $r =& $j; $r = "x"; $i = $j; }
function c(int &$i) { $j = 5; $f = function () use (&$j) { $j = "cap"; }; $f(); $i = $j; }
function d(int &$i, array $p) { $j = 5; [$j] = $p; $i = $j; }
function e(int &$i, array $p) { $j = 5; foreach ($p as $j) {} $i = $j; }
function f(int &$i, $m) { if ($m) { $j = "late"; } $i = $j; }
function g(int &$i, int $x) { $x = "str"; $i = $x; }
function h(int &$i, string $s) { $cur = $i; $n = strlen($s); while ($cur < $n) { $cur = $cur + 1; } $i = $cur; }
$v=1; a($v,1); var_dump($v);
$v=1; b($v); var_dump($v);
$v=1; c($v); var_dump($v);
$v=1; d($v,["l"]); var_dump($v);
$v=1; e($v,["l"]); var_dump($v);
$v=1; f($v,1); var_dump($v);
$v=1; g($v,2); var_dump($v);
$v=1; h($v,"abcd"); var_dump($v);
"#,
    );
    assert_eq!(
        out,
        "string(1) \"s\"\nstring(1) \"x\"\nstring(3) \"cap\"\nstring(1) \"l\"\nstring(1) \"l\"\nstring(4) \"late\"\nstring(3) \"str\"\nint(4)\n"
    );
}
