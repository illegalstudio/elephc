//! Purpose:
//! End-to-end tests for `debug_zval_dump()` and for the `var_dump()` renderer paths it shares:
//! nested resources and declared properties that hold `null`.
//!
//! Called from:
//! - `cargo test --test codegen_tests_ext test_debug_zval_dump_`.
//!
//! Key details:
//! - The layout is PHP 8.5's. The counts are elephc's own owner counts, so the expected text
//!   is elephc's: PHP prints one more for most values, because its by-value parameter holds
//!   the argument too.

use super::*;

/// Verifies the annotations of strings and arrays: a literal string is interned, a heap
/// string, array and hash print their counts, an empty array is interned, a list-shaped
/// array is packed (a hash holding a reference element too), a reference element renders
/// inside its wrapper, scalars carry no count, and the call returns `null`.
#[test]
fn test_debug_zval_dump_annotates_strings_and_arrays() {
    let out = compile_and_run(
        r##"<?php
$s = str_repeat("ab", 2);
debug_zval_dump(1, 1.5, true, null, "lit", $s);
debug_zval_dump([], [1, [2, $s]], ["a" => 1, 5 => 2.0]);
$h = ["k" => $s];
$h2 = $h;
debug_zval_dump($h);
$r = 1;
$list = [&$r, 2];
debug_zval_dump($list);
var_dump(debug_zval_dump(0));
"##,
    );
    assert_eq!(
        out,
        r##"int(1)
float(1.5)
bool(true)
NULL
string(3) "lit" interned
string(4) "abab" refcount(1)
array(0) interned {
}
array(2) packed refcount(1){
  [0]=>
  int(1)
  [1]=>
  array(2) packed refcount(1){
    [0]=>
    int(2)
    [1]=>
    string(4) "abab" refcount(1)
  }
}
array(2) refcount(1){
  ["a"]=>
  int(1)
  [5]=>
  float(2)
}
array(1) refcount(2){
  ["k"]=>
  string(4) "abab" refcount(1)
}
array(2) packed refcount(1){
  [0]=>
  reference refcount(2) {
    int(1)
  }
  [1]=>
  int(2)
}
int(0)
NULL
"##
    );
}

/// Verifies objects print their count, a shared object counts both owners, a reference
/// property renders inside its wrapper, an enum case is walked as an object, a cycle stops at
/// `*RECURSION*`, and a later `var_dump()` prints plain output again.
#[test]
fn test_debug_zval_dump_annotates_objects() {
    let out = compile_and_run(
        r##"<?php
enum Suit { case Hearts; }
enum Num: int { case One = 1; }
class P { public $a = 1; protected $b = "x"; private $c = [1]; public int $u; }
$o = new P;
$o2 = $o;
debug_zval_dump($o);
class R { public $p; }
$x = 1;
$ref = new R;
$ref->p = &$x;
debug_zval_dump($ref);
debug_zval_dump(Suit::Hearts, Num::One);
$cycle = new stdClass;
$cycle->self = $cycle;
debug_zval_dump($cycle);
var_dump($ref);
"##,
    );
    assert_eq!(
        out,
        r##"object(P)#1 (3) refcount(2){
  ["a"]=>
  int(1)
  ["b":protected]=>
  string(1) "x" interned
  ["c":"P":private]=>
  array(1) packed refcount(1){
    [0]=>
    int(1)
  }
  ["u"]=>
  uninitialized(int)
}
object(R)#2 (1) refcount(1){
  ["p"]=>
  reference refcount(2) {
    int(1)
  }
}
object(Suit)#3 (1) refcount(2){
  ["name"]=>
  string(6) "Hearts" interned
}
object(Num)#4 (2) refcount(2){
  ["name"]=>
  string(3) "One" interned
  ["value"]=>
  int(1)
}
object(stdClass)#5 (1) refcount(2){
  ["self"]=>
  *RECURSION*
}
object(R)#2 (1) {
  ["p"]=>
  &int(1)
}
"##
    );
}

/// Verifies a resource prints its line with a count, alone and inside an array, and that
/// `var_dump()` renders a resource nested in an array or a hash instead of `NULL`.
#[test]
fn test_debug_zval_dump_annotates_resources() {
    let out = compile_and_run(
        r##"<?php
$f = fopen("php://memory", "r");
debug_zval_dump($f);
debug_zval_dump([1, $f]);
var_dump([1, $f]);
var_dump(["k" => $f]);
"##,
    );
    assert_eq!(
        out,
        r##"resource(5) of type (stream) refcount(1)
array(2) packed refcount(1){
  [0]=>
  int(1)
  [1]=>
  resource(5) of type (stream) refcount(1)
}
array(2) {
  [0]=>
  int(1)
  [1]=>
  resource(5) of type (stream)
}
array(1) {
  ["k"]=>
  resource(5) of type (stream)
}
"##
    );
}

/// Verifies `var_dump()` and `debug_zval_dump()` print `NULL` for a declared untyped property
/// that holds `null`, which kept the in-band null sentinel and crashed the walker (#2798).
#[test]
fn test_debug_zval_dump_declared_null_property() {
    let out = compile_and_run(
        r##"<?php
class A { public $d; public $e = null; }
var_dump(new A);
debug_zval_dump(new A);
echo "ok\n";
"##,
    );
    assert_eq!(
        out,
        r##"object(A)#1 (2) {
  ["d"]=>
  NULL
  ["e"]=>
  NULL
}
object(A)#1 (2) refcount(1){
  ["d"]=>
  NULL
  ["e"]=>
  NULL
}
ok
"##
    );
}

/// Verifies the name resolves case-insensitively, fully qualified, and from a namespace
/// through the global fallback.
#[test]
fn test_debug_zval_dump_resolves_case_insensitive_and_namespaced_names() {
    let out = compile_and_run(
        r##"<?php
namespace App;
\DEBUG_ZVAL_DUMP("x");
Debug_Zval_Dump(1, [2]);
"##,
    );
    assert_eq!(
        out,
        r##"string(1) "x" interned
int(1)
array(1) packed refcount(1){
  [0]=>
  int(2)
}
"##
    );
}

/// Verifies a dump inside `__debugInfo()` selects its own mode and hands the caller's back:
/// a nested `var_dump()` prints no counts, and the outer object and its entries keep theirs
/// after a nested `debug_zval_dump()` finished.
#[test]
fn test_debug_zval_dump_keeps_its_mode_across_nested_dumps() {
    let out = compile_and_run(
        r##"<?php
class E { public $q = 1; }
class D {
    public $p;
    public function __construct() { $this->p = str_repeat("x", 2); }
    public function __debugInfo() {
        var_dump(new E);
        debug_zval_dump("in");
        return ['p' => $this->p];
    }
}
$d = new D;
debug_zval_dump($d);
var_dump($d);
"##,
    );
    assert_eq!(
        out,
        r##"object(E)#2 (1) {
  ["q"]=>
  int(1)
}
string(2) "in" interned
object(D)#1 (1) refcount(1){
  ["p"]=>
  string(2) "xx" refcount(1)
}
object(E)#2 (1) {
  ["q"]=>
  int(1)
}
string(2) "in" interned
object(D)#1 (1) {
  ["p"]=>
  string(2) "xx"
}
"##
    );
}

/// Verifies a constructor-promoted by-reference property, whose slot borrows the variable's
/// storage instead of holding a counted cell, renders its reference wrapper with the two
/// owners it has (the property and the variable), as PHP 8.5 prints.
#[test]
fn test_debug_zval_dump_borrowed_reference_property() {
    let out = compile_and_run(
        r##"<?php
class P { public function __construct(public string &$t) {} }
$s = str_repeat("y", 2);
$p = new P($s);
debug_zval_dump($p);
var_dump($p);
"##,
    );
    assert_eq!(
        out,
        r##"object(P)#1 (1) refcount(1){
  ["t"]=>
  reference refcount(2) {
    string(2) "yy" refcount(1)
  }
}
object(P)#1 (1) {
  ["t"]=>
  &string(2) "yy"
}
"##
    );
}
