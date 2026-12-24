//! Purpose:
//! Heap-debug regressions for ordinary locals whose value changes type through a reference.
//!
//! Called from:
//! - `tests/codegen/runtime_gc.rs` in the codegen integration test suite.
//!
//! Key details:
//! - The names of one reference cell are separate locals to the checker, so a store through one
//!   used to leave the others at their old type: floats were truncated and `null` read as an
//!   arbitrary integer.
//! - Expected output was cross-checked against PHP 8.3.

use crate::support::compile_and_run_with_heap_debug;

/// Runs one fixture and asserts its stdout, a clean exit and a clean heap summary.
fn assert_reference_output(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, expected, "stderr: {}", out.stderr);
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "a referenced local leaked: {}",
        out.stderr
    );
}

/// A local reads what an `=&` alias stored: a float, `null`, a container, an object or an
/// overflowed counter, also when only one branch or loop pass creates the alias.
#[test]
fn test_local_retyped_through_an_alias() {
    assert_reference_output(
        r#"<?php
class D { public $p = 3; }
function toFloat() { $x = 0; $a = &$x; $a = 1.5; return $x; }
function toNull() { $x = "a"; $a = &$x; $a = null; return $x; }
function fromNull() { $x = null; $a = &$x; $a = 5; return $x; }
function throughSource() { $x = 0; $a = &$x; $x = 1.5; return $a; }
function chained() { $x = 0; $a = &$x; $b = &$a; $b = 2.5; $x += 1; return $a; }
function conditional(bool $c) { $x = 0; if ($c) { $a = &$x; $a = 1.5; } return $x; }
function overflow() { $x = PHP_INT_MAX; $a = &$x; $a++; return $x; }
function listed() { [$x, $y] = [1, 2]; $a = &$x; $a = 1.5; return $x + $y; }
function looped() { $x = 0; $a = &$x; for ($i = 0; $i < 3; $i++) { $a += 0.5; } return $x; }
function kept(): int { $x = 0; $a = &$x; $a++; $a += 4; return $x; }
function container() { $x = null; $a = &$x; $a = [1, "b"]; $n = count($x); $a = "s"; return $n . $x; }
function object() { $o = new D; $x = null; $a = &$x; $a = $o; $r = $x->p; $a = null; return [$r, $x]; }
var_dump(toFloat(), toNull(), fromNull(), throughSource(), chained());
var_dump(conditional(true), conditional(false), overflow(), listed(), looped(), kept());
var_dump(container(), object());
$top = 0; $alias = &$top; $alias = 1.5; var_dump($top);
$write = function () use (&$top) { $top = null; }; $write(); var_dump($top);
"#,
        r#"float(1.5)
NULL
int(5)
float(1.5)
float(3.5)
float(1.5)
int(0)
float(9.223372036854776E+18)
float(3.5)
float(1.5)
int(5)
string(2) "2s"
array(2) {
  [0]=>
  int(3)
  [1]=>
  NULL
}
float(1.5)
NULL
"#,
    );
}

/// A by-reference capture and an array element reference (`[&$x]`) store into the local.
#[test]
fn test_local_retyped_through_a_capture_or_element() {
    assert_reference_output(
        r#"<?php
function captured() { $x = 0; $g = function () use (&$x) { $x += 1.5; }; $g(); return $x; }
function nested() {
    $x = 0;
    $g = function () use (&$x) { $h = function () use (&$x) { $x += 1.5; }; $h(); };
    $g();
    return $x;
}
function readLater() { $x = 0; $g = function () use (&$x) { return $x; }; $x = 1.5; return $g(); }
function element() { $x = 0; $o = [&$x]; $o[0] = 1.5; return $x; }
function appended() { $x = 0; $o = [5]; $o[0] = &$x; $o[0] = "s"; return $x; }
var_dump(captured(), nested(), readLater(), element(), appended());
"#,
        r#"float(1.5)
float(1.5)
float(1.5)
float(1.5)
string(1) "s"
"#,
    );
}

/// A by-value parameter read at the top of a loop sees what the alias below it stored.
#[test]
fn test_parameter_retyped_through_an_alias() {
    assert_reference_output(
        r#"<?php
function readFirst(int $x) {
    for ($i = 0; $i < 3; $i++) { echo $x, ","; $a = &$x; $a += 0.5; }
    return $x;
}
function strings(string $x, bool $z) {
    for ($i = 0; $i < 2; $i++) {
        echo $x, $z ? "t" : "f", ",";
        $a = &$x; $c = &$z; $a = null; $c = 7;
        unset($a, $c);
    }
    return [$x, $z];
}
function element(int $x) { $o = [&$x]; $o[0] = 1.5; return $x; }
var_dump(readFirst(1), strings("a" . "b", false), element(3));
"#,
        r#"1,1.5,2,abf,t,float(2.5)
array(2) {
  [0]=>
  NULL
  [1]=>
  int(7)
}
float(1.5)
"#,
    );
}

/// A `?int` parameter read at the top of a loop sees the value of another type that an element or
/// a `foreach` alias below it stored, whether the call passed an integer or `null`.
#[test]
fn test_nullable_int_parameter_retyped_through_a_reference() {
    assert_reference_output(
        r#"<?php
function element(?int $x) {
    for ($i = 0; $i < 2; $i++) { echo $x, ","; $r = [&$x]; $r[0] = 1.5; }
    return $x;
}
function each(?int $x) {
    for ($i = 0; $i < 2; $i++) { echo $x ?? "nul", ","; $a = &$x; foreach (["s" . $i] as $a) {} unset($a); }
    return $x;
}
function arithmetic(?int $x) {
    while (true) {
        echo $x === null ? "N" : $x + 1, ",";
        $r = [&$x];
        if ($r[0] === 2.5) { return $x; }
        $r[0] = 2.5;
    }
}
function kept(?int $x) {
    for ($i = 0; $i < 2; $i++) { echo $x ?? "nul", ","; $a = &$x; $a = $i ? 5 : null; }
    return $x;
}
var_dump(element(1), element(null), each(1), each(null));
var_dump(arithmetic(1), arithmetic(null), kept(1), kept(null));
"#,
        r#"1,1.5,,1.5,1,s0,nul,s0,float(1.5)
float(1.5)
string(2) "s1"
string(2) "s1"
2,3.5,N,3.5,1,nul,nul,nul,float(2.5)
float(2.5)
int(5)
int(5)
"#,
    );
}

/// A layout change through one name is visible through the other, and a by-reference variadic,
/// whose slot holds the argument array itself, keeps its storage.
#[test]
fn test_array_layout_changed_through_an_alias() {
    assert_reference_output(
        r#"<?php
function keyed() { $x = [1, 2]; $a = &$x; $x["k"] = 2; return json_encode($a); }
function mixed() { $x = []; $a = &$x; $a[] = 1; $a[] = "z"; return json_encode($x); }
function cleared() { $x = [1]; $a = &$x; $a = null; return $x; }
function sorted() { $x = [3, 1, 2]; $a = &$x; sort($a); $a[] = 9; return json_encode($x); }
echo keyed(), mixed(), sorted(); var_dump(cleared());
function variadic(&...$items): void { $alias =& $items; $alias[1] .= '-g'; echo count($alias), "|"; }
$a = "A"; $b = "B"; variadic($a, $b); echo $a, $b;
"#,
        r#"{"0":1,"1":2,"k":2}[1,"z"][1,2,3,9]NULL
2|AB-g"#,
    );
}

/// `=&` to a cell of another type leaves a slot that `int &` already addressed: the earlier
/// call still writes an `int`, and the abandoned value is released.
#[test]
fn test_reference_rebinding_to_another_type() {
    assert_reference_output(
        r#"<?php
class D { function __destruct() { echo "D"; } }
function inc(int &$a): void { $a += 2; }
function afterCall() { $x = 0; $y = 7; inc($x); echo $x; $x = &$y; $x = 1.5; return $y; }
function widened(mixed $m) { $x = 0; $y = $m; inc($x); echo $x; $x = &$y; $x = 1.5; return $y; }
function counted(): int { static $x = 0; $y = 7; inc($x); $x = &$y; $x++; return $y; }
function branch(bool $c) { $x = 0; $y = 7; inc($x); if ($c) { $x = &$y; } $x++; return "$x $y"; }
function owned() { $x = new D; $y = 5; $x = &$y; $x = 1.5; echo "."; return $y; }
function leaves() { $x = "s" . rand(1, 1); $z = &$x; $y = [1]; $x = &$y; $x[] = "k"; return json_encode([$z, $y]); }
var_dump(afterCall(), widened(2), counted(), counted());
var_dump(branch(true), branch(false), owned(), leaves());
$t = 0; inc($t); echo $t; $u = 7; $t = &$u; $t = 1.5; var_dump($u);
"#,
        r#"22float(1.5)
float(1.5)
int(8)
int(8)
D.string(3) "8 8"
string(3) "3 7"
float(1.5)
string(14) "["s1",[1,"k"]]"
2float(1.5)
"#,
    );
}

/// A `foreach` by reference over an array whose element destructor throws leaves the loop
/// variable with its key, while the alias taken before the loop keeps the old cell.
#[test]
fn test_foreach_reference_leaves_an_aliased_local() {
    assert_reference_output(
        r#"<?php
class D { public function __destruct() { throw new Exception('delem'); } }
function needInt(int $v): void { echo $v; }
$e = 1;
$alias = &$e;
$xs = [7 => new D()];
try { foreach ($xs as $e => &$e) {} } catch (Exception $c) { needInt($e); }
var_dump($alias);
"#,
        "7int(1)\n",
    );
}
