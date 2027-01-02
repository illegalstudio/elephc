//! Purpose:
//! Regression tests for references to object properties whose class is known only at run time, or
//! that an accessor returns by reference, and for returned values no declaration names a type for.
//!
//! Called from:
//! - `cargo test --test codegen_tests_oop object_property_references` through Rust's test harness.
//!
//! Key details:
//! - Every expected output is PHP 8.5's, and every program must end with a clean heap.

use crate::support::*;

/// Compiles and runs a program, and compares its output; the heap must end clean.
fn assert_clean_run(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "program failed\nstdout:\n{}\nstderr:\n{}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected);
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "heap not clean:\n{}",
        out.stderr
    );
}

/// A reference taken through `&__get()` on an `object` receiver reaches the property the getter
/// returned, whatever its value is replaced with.
#[test]
fn test_getter_reference_of_an_unknown_receiver() {
    assert_clean_run(
        r#"<?php
class I { private $s = 7; public function &__get($n) { return $this->s; } }
class S { private $s = 'abc'; public function &__get($n) { return $this->s; } }
class F { private $s = 1.5; public function &__get($n) { return $this->s; } }
class L { private $s = [1, 2]; public function &__get($n) { return $this->s; } }
class B { private $s = true; public function &__get($n) { return $this->s; } }
class N { private $s; public function &__get($n) { return $this->s; } }
function bump(object $o) { $r = &$o->a; $r = is_array($r) ? [...$r, 'new'] : [$r, 100]; }
function swap(mixed $o, $v) { $r = &$o->a; $r = $v; }
foreach ([new I, new S, new F, new L, new B, new N] as $o) {
    bump($o); echo json_encode($o->a);
    swap($o, 'text ' . get_class($o)); echo json_encode($o->a);
    swap($o, 2.5); echo json_encode($o->a);
    swap($o, null); echo json_encode($o->a), "\n";
}
"#,
        r#"[7,100]"text I"2.5null
["abc",100]"text S"2.5null
[1.5,100]"text F"2.5null
[1,2,"new"]"text L"2.5null
[true,100]"text B"2.5null
[null,100]"text N"2.5null
"#,
    );
}

/// The same property takes a value of any type through the reference of a known class, from
/// `&__get()` and from an ordinary method that returns by reference.
#[test]
fn test_getter_reference_of_a_known_class() {
    assert_clean_run(
        r#"<?php
class A { private $s = 7; public function &__get($n) { return $this->s; } }
$o = new A; $r = &$o->a; $r = 8; var_dump($o->a); $r = 'str'; var_dump($o->a);
$r = [1]; $r[] = 2; var_dump($o->a);
class M { public $s = 7; public function &ref() { return $this->s; } }
$m = new M; $q = &$m->ref(); $q = 8; var_dump($m->s); $q = 'str'; var_dump($m->s);
"#,
        r#"int(8)
string(3) "str"
array(2) {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
int(8)
string(3) "str"
"#,
    );
}

/// Declared, dynamic, `__get()`, hooked and `stdClass` properties answer one `&$o->a` by the class
/// of the object, and a getter that returns a value leaves the object as it was.
#[test]
fn test_references_pick_the_accessor_of_the_run_time_class() {
    assert_clean_run(
        r#"<?php
class Decl { public $a = 1; public int $t = 5; }
#[AllowDynamicProperties] class Dyn { public $z = 0; }
class MagR { private $s = 7; public function &__get($n) { echo "get $n\n"; return $this->s; } }
class MagV { public function __get($n) { echo "getv $n\n"; return 3; } }
class HookR { private $b = 9; public $a { &get { echo "hook\n"; return $this->b; } } }
function bump(object $o) { $r = &$o->a; $r = is_int($r) ? $r + 1 : 100; unset($r); }
function append(mixed $o) { $r = &$o->a; $r .= 'x'; }
foreach ([new Decl, new Dyn, new MagR, new MagV, new HookR, new stdClass] as $o) {
    bump($o); echo get_class($o), ': '; var_dump($o->a);
    append($o); var_dump($o->a);
}
$s = new stdClass; $q = &$s->n; $q = 'hey'; $c = (array) $s; $q = 2; echo $c['n'], $s->n, "\n";
"#,
        r#"Decl: int(2)
string(2) "2x"
Dyn: int(100)
string(4) "100x"
get a
MagR: get a
int(8)
get a
get a
string(2) "8x"
getv a
MagV: getv a
int(3)
getv a
getv a
int(3)
hook
HookR: hook
int(10)
hook
hook
string(3) "10x"
stdClass: int(100)
string(4) "100x"
22
"#,
    );
}

/// `$o->a = &$local` on an `object` receiver replaces a declared property, and creates a dynamic one
/// beside a slot of another name.
#[test]
fn test_references_bind_to_properties_of_an_unknown_class() {
    assert_clean_run(
        r#"<?php
class Decl { public $a = 1; public int $t = 5; }
#[AllowDynamicProperties] class Dyn { public $z = 0; }
function bind(object $o) { $l = 'L'; $o->a = &$l; $l = 'M'; return $o; }
foreach ([new Decl, new Dyn, new stdClass] as $o) { bind($o); echo get_class($o), json_encode($o), "\n"; }
"#,
        r#"Decl{"a":"M","t":5}
Dyn{"z":0,"a":"M"}
stdClass{"a":"M"}
"#,
    );
}

/// A receiver another class answers with an accessor is released once when its own slot is taken.
#[test]
fn test_returned_reference_does_not_release_the_receiver_twice() {
    assert_clean_run(
        r#"<?php
class Decl { public $a = 1; }
class MagR { private $s = 7; public function &__get($n) { return $this->s; } }
function q(object $o) { $r = &$o->a; $r++; }
$b = new MagR; $a = new Decl; q($a); q($b); q($a); echo $a->a, $b->a, "\n";
"#,
        r#"38
"#,
    );
}

/// A property handed out by reference can still be sorted, popped and spliced in place.
#[test]
fn test_returned_array_property_keeps_its_functions() {
    assert_clean_run(
        r#"<?php
class A { public $a = [3,1,2]; public function &g() { return $this->a; }
 function go() { sort($this->a); array_push($this->a, 9); $this->a[] = 4; array_unshift($this->a, 0); usort($this->a, fn($a,$b)=>$b<=>$a); ksort($this->a); array_splice($this->a, 1, 1); echo array_pop($this->a), array_shift($this->a), count($this->a), "\n"; foreach ($this->a as $k => &$v) { $v++; } unset($v); echo implode(",", $this->a), "\n"; echo json_encode($this->a), "\n"; } }
$o = new A; $r = &$o->g(); $r[] = 77; $o->go(); var_dump($r);
"#,
        r#"0774
5,4,3,2
[5,4,3,2]
array(4) {
  [0]=>
  int(5)
  [1]=>
  int(4)
  [2]=>
  int(3)
  [3]=>
  int(2)
}
"#,
    );
}

/// `array_splice()` of an array with keys renumbers the integer ones, keeps the string ones in both
/// results, and inserts the replacement in place of the removed entries.
#[test]
fn test_splice_of_keyed_arrays() {
    assert_clean_run(
        r#"<?php
class A { public $a = [3, 1, 2]; public function &ref() { return $this->a; }
    public function go() { ksort($this->a); $gone = array_splice($this->a, 1, 1); echo json_encode($this->a), json_encode($gone), "\n"; } }
$o = new A; $r = &$o->ref(); $r[] = 77; $o->go(); var_dump(count($r));
function cut(mixed $a, $off, $len = null, $new = []) { $gone = array_splice($a, $off, $len, $new); echo json_encode($a), " ", json_encode($gone), "\n"; }
cut(['x' => 1, 5 => 'b', 'y' => [2], 9 => 4.5], 1, 2);
cut(['x' => 1, 5 => 'b', 'y' => [2], 9 => 4.5], 1, 2, ['n1', 'n2', 'n3']);
cut(['x' => 1, 5 => 'b', 'y' => [2], 9 => 4.5], -1, null, ['tail']);
cut(['x' => 1, 5 => 'b', 'y' => [2], 9 => 4.5], 0, -1, [1.5]);
cut(['x' => 1, 5 => 'b'], 7, 1, [1, 2]);
cut(['x' => 1, 5 => 'b'], 0);
cut([3 => new A, 'k' => str_repeat('q', 3)], 1, 1, [new A]);
cut([], 0, 1, ['z']);
function one(mixed $a) { array_splice($a, -1, null, 'tail'); array_splice($a, 0, 1, 1.5); array_splice($a, 1, 1, 7); echo json_encode($a), "\n"; }
one(['x' => 1, 5 => 'b', 'y' => [2], 9 => 4.5]);
function total(array $a): array { return array_splice($a, 1, 1); }
echo json_encode(total(['p' => 1, 'q' => 2, 4 => 3])), json_encode(total([1, 2, 3])), "\n";
"#,
        r#"[3,2,77][1]
int(3)
{"x":1,"0":4.5} {"0":"b","y":[2]}
{"x":1,"0":"n1","1":"n2","2":"n3","3":4.5} {"0":"b","y":[2]}
{"x":1,"0":"b","y":[2],"1":"tail"} [4.5]
[1.5,4.5] {"x":1,"0":"b","y":[2]}
{"x":1,"0":"b","1":1,"2":2} []
[] {"x":1,"0":"b"}
[{"a":[3,1,2]},{"a":[3,1,2]}] {"k":"qqq"}
["z"] []
{"0":1.5,"1":7,"y":[2],"2":"tail"}
{"q":2}[2]
"#,
    );
}

/// A function that returns the result of a method without a declared type returns its value, through
/// any number of calls.
#[test]
fn test_functions_return_what_untyped_methods_return() {
    assert_clean_run(
        r#"<?php
class Q { function k($o) { return get_class($o); } function m() { return ucwords(lcfirst(strval($this->k($this)))); } function d() { return ucfirst('zone'); } function e() { return $this->d(); } function g() { return [1,2][0] > 0 ? dirname('/a/b') : 'z'; } }
function g(Q $p) { return $p->k($p); }
function h(Q $p) { return $p->e(); }
function i(Q $p) { return $p->g(); }
echo g(new Q), h(new Q), i(new Q), "\n";
class V { static function st() { return ucfirst("st"); } function k() { return ucfirst("kk"); } function viaf() { return l(); } function hh() { return new HH; } }
class HH { function n() { return ucfirst("nn"); } }
function l() { return V::st(); }
function l2() { return l(); }
function l3() { $x = l2(); return $x; }
function a(V $v) { return $v->hh()->n(); }
function b(V $v) { return $v->viaf(); }
function c(?V $v) { return $v?->k(); }
function d() { return (new V)->k(); }
function e() { $m = fn() => (new V)->k(); return $m(); }
echo l(), l2(), l3(), a(new V), b(new V), c(new V), d(), e(), "\n";
var_dump(c(null));
"#,
        r#"QZone/a
StStStNnStKkKkKk
NULL
"#,
    );
}

/// The same holds for an untyped property another method changes, `__get()`, `__invoke()`, `__call()`,
/// `__callStatic()` and `offsetGet()`.
#[test]
fn test_functions_return_untyped_properties_and_magic_results() {
    assert_clean_run(
        r#"<?php
class C { public $v = 0; function set() { $this->v = "str"; } function __get($n) { return strtoupper($n); } }
function f(C $c) { return $c->v; }
function g(C $c) { return $c->zed; }
function h(C $c) { return f($c); }
class V { function __invoke($q) { return strrev($q); } function __call($n, $a) { return strrev($n); } static function __callStatic($n, $a) { return ucfirst($n); } static function st() { return ucfirst("st"); } }
function i(V $v) { return $v("abc"); }
function j(V $v) { return $v->hello(); }
function k() { return V::world(); }
function l() { return V::st(); }
class AA implements ArrayAccess { function offsetGet($o): mixed { return "og$o"; } function offsetExists($o): bool { return true; } function offsetSet($o, $v): void {} function offsetUnset($o): void {} }
function m(AA $a) { return $a["q"]; }
$c = new C; $c->set();
echo f($c), "|", g($c), "|", h($c), "|", i(new V), "|", j(new V), "|", k(), "|", l(), "|", m(new AA), "\n";
"#,
        r#"str|ZED|str|cba|olleh|World|St|ogq
"#,
    );
}

/// A string, array, object or closure that `__get()` returns is released after its last use.
#[test]
fn test_results_of_typed_getters_are_released() {
    assert_clean_run(
        r#"<?php
class S { private $h = "abc"; public function __get($n): string { return $this->h; } }
class SF { public function __get($n) { return strtoupper($n); } }
class AR { private $l = [1, 2]; public function __get($n): array { return $this->l; } }
class RF { private array $l = [1, 2]; public function &__get($n): array { return $this->l; } }
class OB { private $o; public function __construct() { $this->o = new SF; } public function __get($n): SF { return $this->o; } }
class CL { public function __get($n): Closure { return fn() => $n . "!"; } }
class IT { public function __get($n): iterable { return [$n, str_repeat($n, 2)]; } }
function s(S $c) { return $c->zed; } function sf(SF $c) { return $c->zed; } function ar(AR $c) { return $c->zed; }
$s = new S; echo s($s), $s->a; $x = $s->b; $x .= "k"; echo $x, $s->c, "{$s->d}", strlen($s->e), "\n";
$f = new SF; echo sf($f), $f->b, "\n"; foreach ([1, 2] as $i) { $y = $f->loop; } echo $y, "\n"; $f->unused;
$a = new AR; $l = $a->zed; $l[] = 3; echo count($l), count($a->zed), count(ar($a)), $a->q[1], "\n"; foreach ($a->r as $v) { echo $v; } echo "\n";
$r = new RF; $m = $r->zed; $m[] = 3; echo count($m), count($r->zed), $r->z[0], "\n";
$o = new OB; echo $o->x->y, get_class($o->z), "\n"; $keep = $o->w; unset($o); echo $keep->still, "\n";
$c = new CL; echo ($c->go)(), "\n"; $it = new IT; foreach ($it->ab as $v) { echo $v; } echo "\n";
$arr = [$f->in, $a->in]; echo $arr[0], count($arr[1]), $f->one . $f->two, $f->nope ?? 'none', "\n";
"#,
        r#"abcabcabckabcabc3
ZEDB
LOOP
3222
12
321
YSF
STILL
go!
ababab
IN2ONETWONOPE
"#,
    );
}

/// Converting an object whose dynamic property is a reference gives the array a cell of its own once
/// nothing else uses it, and shares the cell while something does.
#[test]
fn test_object_with_a_dynamic_reference_converts_to_an_array() {
    assert_clean_run(
        r#"<?php
#[AllowDynamicProperties] class Dyn { public $z = 0; }
function bind(object $o, $v) { $l = $v; $o->a = &$l; $l = [$v]; return $o; }
function both(object $o) { $r = &$o->a; $a = (array)$o; $r = 'changed'; echo json_encode($a), json_encode($o), "\n"; }
$o = new Dyn; bind($o, 'x');
$a = (array)$o; $a['a'] = 'own'; echo json_encode($a), json_encode($o), count(get_object_vars($o)), "\n";
both($o); both($o); echo json_encode(get_object_vars($o)), "\n";
"#,
        r#"{"z":0,"a":"own"}{"z":0,"a":["x"]}2
{"z":0,"a":"changed"}{"z":0,"a":"changed"}
{"z":0,"a":"changed"}{"z":0,"a":"changed"}
{"z":0,"a":"changed"}
"#,
    );
}

/// `var_dump()` marks a declared property with `&` only while another name shares its value.
#[test]
fn test_var_dump_marks_a_property_only_while_it_is_shared() {
    assert_clean_run(
        r#"<?php
class D { public $a = 1; public $b = [1]; }
function bind(object $o) { $l = 'L'; $o->a = &$l; var_dump($o); }
$d = new D; $r = &$d->a; var_dump($d); unset($r); var_dump($d); var_dump(clone $d);
bind($d); var_dump($d);
"#,
        r#"object(D)#1 (2) {
  ["a"]=>
  &int(1)
  ["b"]=>
  array(1) {
    [0]=>
    int(1)
  }
}
object(D)#1 (2) {
  ["a"]=>
  int(1)
  ["b"]=>
  array(1) {
    [0]=>
    int(1)
  }
}
object(D)#2 (2) {
  ["a"]=>
  int(1)
  ["b"]=>
  array(1) {
    [0]=>
    int(1)
  }
}
object(D)#1 (2) {
  ["a"]=>
  &string(1) "L"
  ["b"]=>
  array(1) {
    [0]=>
    int(1)
  }
}
object(D)#1 (2) {
  ["a"]=>
  string(1) "L"
  ["b"]=>
  array(1) {
    [0]=>
    int(1)
  }
}
"#,
    );
}

/// A local that becomes a reference to a property releases its own value first, whichever accessor
/// the run-time class has, also when it was a reference before.
#[test]
fn test_rebound_local_releases_its_value_on_every_accessor_path() {
    assert_clean_run(
        r#"<?php
class Hook { private $b = 9; public $a { &get { return $this->b; } } }
class Magic { private $s = 7; public function &__get($n) { return $this->s; } }
class Value { public function __get($n) { return [3]; } }
class Plain { public $a = 1; }
function bind(object $o) { $l = str_repeat('L', 3); $l = &$o->a; $l = [strtoupper('v')]; $l = &$o->z; return $o; }
function twice(object $o, object $p) { $r = &$o->a; $r = 'first'; $r = &$p->a; $r = 'second'; }
foreach ([new Hook, new Magic, new Plain] as $o) { @bind($o); echo json_encode($o->a), "\n"; }
foreach ([new Hook, new Magic, new Value, new Plain] as $o) { @twice($o, new Plain); @twice(new Magic, $o); echo json_encode($o->a), "\n"; }
"#,
        r#"["V"]
["V"]
["V"]
"second"
"second"
[3]
"second"
"#,
    );
}

/// A typed property's cell stores its value unboxed, so an unknown receiver cannot share it: the
/// program gets an `Error` and the property keeps its value. PHP binds the reference.
#[test]
fn test_typed_property_of_an_unknown_receiver_raises_an_error() {
    assert_clean_run(
        r#"<?php
class T { private int $s = 4; public function &__get($n) { return $this->s; } public function read() { return $this->s; } }
function bump(object $o) {
    try { $r = &$o->a; $r = 5; } catch (Error $e) { echo substr($e->getMessage(), 0, 39), "\n"; }
}
$t = new T; bump($t); echo $t->read(), "\n";
"#,
        r#"Cannot return a reference to a property
4
"#,
    );
}
