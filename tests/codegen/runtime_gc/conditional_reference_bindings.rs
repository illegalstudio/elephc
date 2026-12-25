//! Purpose:
//! Heap-debug regressions for locals that only some paths bind with `=&`.
//!
//! Called from:
//! - `tests/codegen/runtime_gc.rs` in the codegen integration test suite.
//!
//! Key details:
//! - The slot holds the name's own value on one path and a cell address on the other. The raw
//!   scalar slot could not hold `null`, so the skipping path read it as an arbitrary integer,
//!   `0.0`, `true` or stale stack bytes.
//! - Expected output was cross-checked against PHP 8.3.

use crate::support::compile_and_run_with_heap_debug;

/// Runs one fixture and asserts its stdout, a clean exit and a clean heap summary.
fn assert_binding_output(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, expected, "stderr: {}", out.stderr);
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "a conditionally bound local leaked: {}",
        out.stderr
    );
}

/// A local that is `null` reads `null` on the path that skips its `=&` binding, for every raw cell
/// type, a property cell, an ordinary local source, a closure, a generator and the top level.
#[test]
fn test_null_kept_where_a_branch_skips_the_binding() {
    assert_binding_output(
        r#"<?php
class O { public int $p = 7; }
function i(bool $c, int &$y) { $x = null; if ($c) { $x = &$y; } var_dump($x); return $x; }
function d(bool $c, float &$y) { $x = null; if ($c) { $x = &$y; } var_dump($x); return $x; }
function s(bool $c, string &$y) { $x = null; if ($c) { $x = &$y; } var_dump($x); return $x; }
function b(bool $c, bool &$y) { $x = null; if ($c) { $x = &$y; } var_dump($x); return $x; }
function own(int $k) {
    $y = 7; $o = new O; $x = null;
    if ($k === 1) { $x = &$y; } elseif ($k === 2) { $x = &$o->p; }
    var_dump($x); if ($x !== null) { $x = 9; } var_dump($y, $o->p);
}
function used(bool $c, int &$y) { $x = null; if ($c) { $x = &$y; } $g = function () use ($x) { return $x; }; return [$g(), $x . "s", $x ?? "d"]; }
function g(bool $c, int &$y) { $x = null; if ($c) { $x = &$y; } yield $x; $x = 8; yield $x; }
$i = 7; $d = 7.5; $s = str_repeat("a", 3); $b = true;
foreach ([true, false] as $c) { var_dump(i($c, $i), d($c, $d), s($c, $s), b($c, $b), used($c, $i)); }
own(0); own(1); own(2);
foreach ([false, true] as $c) { foreach (g($c, $i) as $v) { var_dump($v); } var_dump($i); }
$top = null; if ($argc > 5) { $top = &$i; } var_dump($top); $top = 1; var_dump($top, $i);
"#,
        r#"int(7)
float(7.5)
string(3) "aaa"
bool(true)
int(7)
float(7.5)
string(3) "aaa"
bool(true)
array(3) {
  [0]=>
  int(7)
  [1]=>
  string(2) "7s"
  [2]=>
  int(7)
}
NULL
NULL
NULL
NULL
NULL
NULL
NULL
NULL
array(3) {
  [0]=>
  NULL
  [1]=>
  string(1) "s"
  [2]=>
  string(1) "d"
}
NULL
int(7)
int(7)
int(7)
int(9)
int(7)
int(7)
int(7)
int(9)
NULL
int(8)
int(7)
int(7)
int(8)
int(8)
NULL
int(1)
int(8)
"#,
    );
}

/// The binding path can also be a loop pass, a `switch` case or a `try` body, and the local can have
/// no value at all on the other paths.
#[test]
fn test_unassigned_and_loop_switch_try_bindings() {
    assert_binding_output(
        r#"<?php
function none(bool $c, string &$y) { if ($c) { $x = &$y; } var_dump($x ?? null, isset($x)); }
function noneBool(bool $c, bool &$y) { if ($c) { $x = &$y; } var_dump($x ?? null); }
function noneArray(bool $c, array &$y) { if ($c) { $x = &$y; } var_dump($x ?? null); }
function dirty(int $n) { $a = $n; $b = $n + 1; $e = [$a, $b, $n * 3]; $s = "q" . $n; return count($e) . $s; }
function pass(int $n, int &$y) { $x = null; for ($i = 0; $i < $n; $i++) { var_dump($x); if ($i === 1) { $x = &$y; } } var_dump($x); }
function first(int $n, float &$y) { foreach ([1, 2, 3] as $i) { if ($i === $n) { $x = &$y; break; } } var_dump($x ?? null); $x = 1.5; }
function cases(int $k, bool &$y) { switch ($k) { case 1: $x = &$y; case 2: $z = 1; break; default: $x = null; } var_dump($x ?? "unset"); }
function boom(bool $c) { if ($c) { throw new Exception("e"); } }
function tried(bool $c, bool $t, string &$y) {
    $x = null;
    try { if ($c) { $x = &$y; } boom($t); echo "ok "; } catch (Exception $e) { echo "caught "; }
    var_dump($x); $x = str_repeat("z", 2);
}
$s = str_repeat("a", 3); $b = true; $l = [1]; $i = 7; $d = 7.5;
foreach ([true, false] as $c) { dirty(5); none($c, $s); dirty(6); noneBool($c, $b); dirty(7); noneArray($c, $l); }
pass(0, $i); pass(1, $i); pass(3, $i);
first(9, $d); var_dump($d); first(2, $d); var_dump($d);
cases(1, $b); cases(2, $b); cases(3, $b);
tried(false, true, $s); tried(false, false, $s); var_dump($s); tried(true, true, $s); var_dump($s); tried(true, false, $s);
"#,
        r#"string(3) "aaa"
bool(true)
bool(true)
array(1) {
  [0]=>
  int(1)
}
NULL
bool(false)
NULL
NULL
NULL
NULL
NULL
NULL
NULL
int(7)
int(7)
NULL
float(7.5)
float(7.5)
float(1.5)
bool(true)
string(5) "unset"
string(5) "unset"
caught NULL
ok NULL
string(3) "aaa"
caught string(3) "aaa"
string(2) "zz"
ok string(2) "zz"
"#,
    );
}

/// A write after the paths meet reaches the shared cell only where the binding ran, and `++`,
/// `unset()`, a second binding and a by-value parameter release what the slot owned.
#[test]
fn test_writes_after_a_conditional_binding() {
    assert_binding_output(
        r#"<?php
function put(bool $c, string &$y) { $x = null; if ($c) { $x = &$y; } $x = str_repeat("b", 4); var_dump($x, $y); }
function step(bool $c, int &$y) { $x = 5; if ($c) { $x = &$y; } $x++; $x += 2; var_dump($x); }
function param(int $x, bool $c, int &$y) { if ($c) { $x = &$y; } var_dump($x); $x = 9; }
function boxedStep(int &$y, int $k) { $y = mixedValue(2); $y++; $v = mixedValue($k); $v++; var_dump($y, $v); }
function mixedValue(int $k): mixed { return $k > 1 ? 4 : "a9"; }
function dropped(bool $c, bool $d, int &$y) { $x = null; if ($c) { $x = &$y; } if ($d) { unset($x); } var_dump($x ?? null); $x = 9; var_dump($x); }
function which(int $k, string &$a, string &$b) {
    $x = str_repeat("n", 3);
    if ($k === 1) { $x = &$a; } elseif ($k === 2) { $x = &$b; } else { $x = null; }
    var_dump($x); $x = str_repeat("w", 2);
}
function thrown(bool $c, string &$y) { if ($c) { $x = &$y; } else { $x = null; } $x = str_repeat("r", 4); throw new Exception($x); }
$s = str_repeat("a", 3); $t = str_repeat("t", 3); $i = 7;
put(false, $s); put(true, $s); var_dump($s);
step(true, $i); var_dump($i); step(false, $i); var_dump($i);
param(1, false, $i); var_dump($i); param(1, true, $i); var_dump($i);
$i = 7; boxedStep($i, 1); boxedStep($i, 2); $i = 7;
dropped(true, true, $i); var_dump($i); dropped(false, true, $i); dropped(false, false, $i); dropped(true, false, $i); var_dump($i);
which(0, $s, $t); which(1, $s, $t); which(2, $s, $t); var_dump($s, $t);
foreach ([false, true] as $c) { try { thrown($c, $t); } catch (Exception $e) { var_dump($e->getMessage(), $t); } unset($e); }
"#,
        r#"string(4) "bbbb"
string(3) "aaa"
string(4) "bbbb"
string(4) "bbbb"
string(4) "bbbb"
int(10)
int(10)
int(8)
int(10)
int(1)
int(10)
int(10)
int(9)
int(5)
string(2) "b0"
int(5)
int(5)
NULL
int(9)
int(7)
NULL
int(9)
NULL
int(9)
int(7)
int(9)
int(9)
NULL
string(4) "bbbb"
string(3) "ttt"
string(2) "ww"
string(2) "ww"
string(4) "rrrr"
string(2) "ww"
string(4) "rrrr"
string(4) "rrrr"
"#,
    );
}

/// A binding repeated by a loop leaves the value of the cell it already joined alone. It used to
/// release the caller's string, array or object on the second pass.
#[test]
fn test_rebinding_in_a_loop_keeps_the_shared_value() {
    assert_binding_output(
        r#"<?php
class D { public int $v = 1; function __destruct() { echo "d", $this->v, "\n"; } }
function strings(int $n, string &$a, string &$b) {
    $x = null;
    for ($i = 0; $i < $n; $i++) { if ($i % 2) { $x = &$a; } else { $x = &$b; } $x .= $i; }
    var_dump($x);
}
function ints(int $n, int &$a, int &$b) { $x = null; for ($i = 0; $i < $n; $i++) { if ($i % 2) { $x = &$a; } else { $x = &$b; } $x = $i; } var_dump($x); }
function same(int $n, string &$a) { $x = str_repeat("s", 3); while ($n-- > 0) { $x = &$a; $x .= "k"; } var_dump($x); }
function arrays(int $n, array &$a) { $x = [0]; for ($i = 0; $i < $n; $i++) { $x = &$a; $x[] = $i; } var_dump(count($x)); }
function objects(int $n, D &$a) { $x = new D; $x->v = 2; for ($i = 0; $i < $n; $i++) { $x = &$a; $x->v++; } var_dump($x->v); }
$a = str_repeat("a", 2); $b = str_repeat("b", 2);
strings(0, $a, $b); strings(1, $a, $b); strings(4, $a, $b); same(0, $a); same(3, $a); var_dump($a, $b);
$i = 5; $j = 6; ints(0, $i, $j); ints(4, $i, $j); var_dump($i, $j);
$l = [str_repeat("l", 2)]; arrays(0, $l); arrays(1, $l); arrays(4, $l); var_dump(count($l), $l[0]);
$o = new D; objects(0, $o); objects(1, $o); objects(3, $o); var_dump($o->v);
"#,
        r#"NULL
string(3) "bb0"
string(4) "aa13"
string(3) "sss"
string(7) "aa13kkk"
string(7) "aa13kkk"
string(5) "bb002"
NULL
int(3)
int(3)
int(2)
int(1)
int(2)
int(6)
int(6)
string(2) "ll"
int(2)
d2
d2
int(2)
d2
int(5)
int(5)
d5
"#,
    );
}
