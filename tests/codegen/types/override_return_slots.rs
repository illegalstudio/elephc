//! Purpose:
//! Regressions for vtable slots whose overriding methods infer different return types.
//! A call through an ancestor reaches any override, so every member of a disagreeing slot
//! must return the same physical representation.
//!
//! Called from:
//! - `cargo test --test codegen_tests_data types::override_return_slots`.
//!
//! Key details:
//! - Expected output is PHP 8.5's verbatim; each fixture also runs under `--heap-debug`.
//! - Fixtures cover abstract/concrete/grandchild/trait/static/private/declared members, read
//!   from functions (checked before method inference), methods and top-level code.

use crate::support::{compile_and_run_with_heap_debug, ProgramOutput};

/// Checks a successful run, PHP's exact stdout and a clean heap.
fn assert_clean(output: ProgramOutput, expected: &str) {
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, expected, "{}", output.stderr);
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// Checks a successful run and PHP's exact stdout, without the heap assertion.
///
/// A declared `int` return boundary that throws its `TypeError` leaks the exception and its
/// message independently of vtable slots (`class N { function v(): int { return $this->s; } }`
/// with a non-numeric string leaks the same two blocks), so that fixture checks output only.
fn assert_output(output: ProgramOutput, expected: &str) {
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, expected, "{}", output.stderr);
}

/// An untyped abstract parent and an untyped concrete parent both dispatch to overrides returning `int` and `string`; every member boxes, so each caller reads the override's real value.
#[test]
fn test_override_return_slots_abstract_untyped_parent_boxes_diverging_overrides() {
    assert_clean(compile_and_run_with_heap_debug(r#"<?php
abstract class B { abstract function v(); }
class D extends B { function v() { return "s"; } }
class C extends B { function v() { return 42; } }
function show(B $b) { var_dump($b->v()); }
show(new C); show(new D);
class P0 { function z() { return 1; } }
class P1 extends P0 { function z() { return "z"; } }
function m(P0 $p) { var_dump($p->z()); } m(new P1);
"#), r#"int(42)
string(1) "s"
string(1) "z"
"#);
}

/// Overrides that all return strings give the untyped abstract declaration the `string` type, so a caller can pass the result to a string builtin without boxing.
#[test]
fn test_override_return_slots_agreeing_overrides_type_the_abstract_parent() {
    assert_clean(compile_and_run_with_heap_debug(r#"<?php
abstract class B { abstract function v(); }
class D extends B { function v() { return "d"; } }
class C extends B { function v() { return "c" . "x"; } }
function show(B $b) { $s = $b->v(); echo strlen($s), " ", $s, "\n"; var_dump($s); }
show(new C); show(new D);
"#), r#"2 cx
string(2) "cx"
1 d
string(1) "d"
"#);
}

/// Float/int/string, list/hash/string, two unrelated object classes and null/int disagreements each widen their slot, inherited members included.
#[test]
fn test_override_return_slots_array_object_and_null_returns_widen() {
    assert_clean(compile_and_run_with_heap_debug(r#"<?php
class K0 { function f() { return 1.5; } function a() { return [1, 2]; } function o() { return new K0; } function n() { return null; } }
class K1 extends K0 { function f() { return 2; } function a() { return ["k" => "v"]; } function o() { return new ArrayObject([]); } function n() { return 3; } }
class K2 extends K0 { function f() { return "3"; } function a() { return "notarray"; } }
foreach ([new K0, new K1, new K2] as $k) { /* mixed receiver */ }
function t(K0 $k) { var_dump($k->f()); var_dump($k->a()); echo get_class($k->o()), "\n"; var_dump($k->n()); }
t(new K0); t(new K1); t(new K2);
"#), r#"float(1.5)
array(2) {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
K0
NULL
int(2)
array(1) {
  ["k"]=>
  string(1) "v"
}
ArrayObject
int(3)
string(1) "3"
string(8) "notarray"
K0
NULL
"#);
}

/// Only a grandchild diverges: callers typed against the root, the middle class and the grandchild itself all read the boxed slot.
#[test]
fn test_override_return_slots_grandchild_divergence_widens_whole_slot() {
    assert_clean(compile_and_run_with_heap_debug(r#"<?php
class G0 { function g() { return 1; } }
class G1 extends G0 { function g() { return 2; } }
class G2 extends G1 { function g() { return "two"; } }
function f0(G0 $x) { var_dump($x->g()); }
function f1(G1 $x) { var_dump($x->g()); }
f0(new G0); f0(new G1); f0(new G2); f1(new G1); f1(new G2);
$g = new G2; var_dump($g->g());
"#), r#"int(1)
int(2)
string(3) "two"
int(2)
string(3) "two"
string(3) "two"
"#);
}

/// A trait method imported by one subclass is a member of its abstract parent's slot.
#[test]
fn test_override_return_slots_trait_supplied_override_joins_slot() {
    assert_clean(compile_and_run_with_heap_debug(r#"<?php
trait T { function v() { return "from trait"; } }
abstract class B { abstract function v(); }
class C extends B { function v() { return 7; } }
class D extends B { use T; }
function show(B $b) { var_dump($b->v()); }
show(new C); show(new D);
"#), r#"int(7)
string(10) "from trait"
"#);
}

/// A static method overridden with a different return type is reached through `static::` from the parent and through direct calls.
#[test]
fn test_override_return_slots_static_late_binding_widens_static_slot() {
    assert_clean(compile_and_run_with_heap_debug(r#"<?php
class S0 { static function make() { return 1; } static function call() { return static::make(); } }
class S1 extends S0 { static function make() { return "one"; } }
var_dump(S0::call()); var_dump(S1::call());
var_dump(S0::make()); var_dump(S1::make());
"#), r#"int(1)
string(3) "one"
int(1)
string(3) "one"
"#);
}

/// `parent::z()` calls the widened parent body directly and concatenates or returns its boxed value.
#[test]
fn test_override_return_slots_parent_call_reads_widened_parent() {
    assert_clean(compile_and_run_with_heap_debug(r#"<?php
class P0 { function z() { return 1; } }
class P1 extends P0 { function z() { return "z" . parent::z(); } function y() { return parent::z(); } }
$p = new P1; var_dump($p->z()); var_dump($p->y());
function m(P0 $p) { var_dump($p->z()); } m(new P0); m(new P1);
"#), r#"string(2) "z1"
int(1)
int(1)
string(2) "z1"
"#);
}

/// Same-named private methods are separate methods, so neither one is widened by the other.
#[test]
fn test_override_return_slots_private_methods_are_not_a_slot() {
    assert_clean(compile_and_run_with_heap_debug(r#"<?php
class V0 { private function p() { return 1; } function callp() { return $this->p(); } }
class V1 extends V0 { private function p() { return "s"; } function callp1() { return $this->p(); } }
$v = new V1; var_dump($v->callp()); var_dump($v->callp1());
"#), r#"int(1)
string(1) "s"
"#);
}

/// A `: string` override of an untyped `int` parent (and of an untyped abstract parent) returns through the shared boxed slot.
#[test]
fn test_override_return_slots_declared_override_of_untyped_parent() {
    assert_clean(compile_and_run_with_heap_debug(r#"<?php
class N0 { function v() { return 1; } }
class N1 extends N0 { function v(): string { return "n1"; } }
function n(N0 $n) { var_dump($n->v()); } n(new N0); n(new N1);
abstract class A0 { abstract function v(); }
class A1 extends A0 { function v(): string { return "a1"; } }
class A2 extends A0 { function v() { return 5; } }
function a(A0 $n) { var_dump($n->v()); } a(new A1); a(new A2);
"#), r#"int(1)
string(2) "n1"
string(2) "a1"
int(5)
"#);
}

/// A declared `: int` override of an untyped `string` parent still coerces numeric strings and
/// throws its own `TypeError` before boxing into the shared slot.
#[test]
fn test_override_return_slots_declared_override_keeps_return_guard() {
    assert_output(compile_and_run_with_heap_debug(r#"<?php
class N0 { function v() { return "zero"; } }
class N1 extends N0 { public $vals = [5, "7", "abc"]; public $i = 0; function v(): int { return $this->vals[$this->i]; } }
function n(N0 $n) { var_dump($n->v()); }
$o = new N1;
for ($i = 0; $i < 3; $i++) { $o->i = $i; try { n($o); } catch (TypeError $e) { echo $e->getMessage(), "\n"; } }
n(new N0);
"#), r#"int(5)
int(7)
N1::v(): Return value must be of type int, string returned
string(4) "zero"
"#);
}

/// A parent body without `return` yields null through the slot an `int` override shares.
#[test]
fn test_override_return_slots_void_body_and_value_override() {
    assert_clean(compile_and_run_with_heap_debug(r#"<?php
class R0 { function v() { echo "r0\n"; } }
class R1 extends R0 { function v() { return 3; } }
function r(R0 $r) { var_dump($r->v()); } r(new R0); r(new R1);
"#), r#"r0
NULL
int(3)
"#);
}

/// Function bodies checked before method inference store, concatenate, return and collect a boxed slot result.
#[test]
fn test_override_return_slots_abstract_slot_result_in_function_locals() {
    assert_clean(compile_and_run_with_heap_debug(r#"<?php
abstract class B { abstract function v(); }
class D extends B { function v() { return "s"; } }
class C extends B { function v() { return 42; } }
function show(B $b) { $x = $b->v(); var_dump($x); echo $x . "!\n"; $y = [$b->v(), $b->v()]; var_dump($y); return $x; }
var_dump(show(new C)); var_dump(show(new D));
foreach ([new C, new D] as $o) { $r = $o->v(); echo gettype($r), "\n"; }
$c = new C; $v = $c->v(); echo $v + 1, "\n";
$d = new D; $w = $d->v(); echo strtoupper($w), "\n";
class E { function get(B $b) { $t = $b->v(); return $t; } }
var_dump((new E)->get(new D));
"#), r#"int(42)
42!
array(2) {
  [0]=>
  int(42)
  [1]=>
  int(42)
}
int(42)
string(1) "s"
s!
array(2) {
  [0]=>
  string(1) "s"
  [1]=>
  string(1) "s"
}
string(1) "s"
integer
string
43
S
string(1) "s"
"#);
}

/// A function returning a concrete parent's widened result reports `mixed`, not the parent's provisional `int`.
#[test]
fn test_override_return_slots_function_returning_slot_result() {
    assert_clean(compile_and_run_with_heap_debug(r#"<?php
class P0 { function z() { return 1; } }
class P1 extends P0 { function z() { return "z"; } }
function m(P0 $p) { return $p->z(); }
var_dump(m(new P0)); var_dump(m(new P1));
function m2(P0 $p) { $r = $p->z(); return [$r]; }
var_dump(m2(new P1));
"#), r#"int(1)
string(1) "z"
array(1) {
  [0]=>
  string(1) "z"
}
"#);
}

/// A class slot that widens below an untyped interface method, plus a declared interface method whose overrides agree.
#[test]
fn test_override_return_slots_untyped_interface_and_class_slot() {
    assert_clean(compile_and_run_with_heap_debug(r#"<?php
interface I { function v(); }
class B implements I { function v() { return 10; } }
class C extends B { function v() { return "ten"; } }
function viaI(I $i) { var_dump($i->v()); }
function viaB(B $b) { var_dump($b->v()); }
viaI(new B); viaI(new C); viaB(new B); viaB(new C);
interface J { function w(): string; }
class D implements J { function w(): string { return "d"; } }
class E extends D { function w(): string { return "e"; } }
function viaJ(J $j) { var_dump($j->w()); } viaJ(new D); viaJ(new E);
"#), r#"int(10)
string(3) "ten"
int(10)
string(3) "ten"
string(1) "d"
string(1) "e"
"#);
}

/// An abstract factory whose overrides return unrelated classes boxes the objects; method calls on the result still dispatch.
#[test]
fn test_override_return_slots_unrelated_object_factories() {
    assert_clean(compile_and_run_with_heap_debug(r#"<?php
class X { function name() { return "X"; } } class Y { function name() { return "Y"; } }
abstract class F { abstract function make(); }
class FX extends F { function make() { return new X; } }
class FY extends F { function make() { return new Y; } }
function build(F $f) { $o = $f->make(); echo get_class($o), ":", $o->name(), "\n"; return $o; }
build(new FX); build(new FY);
$all = []; foreach ([new FX, new FY, new FX] as $f) { $all[] = build($f); } echo count($all), "\n";
"#), r#"X:X
Y:Y
X:X
Y:Y
X:X
3
"#);
}

/// A parent returning `?string` and an override returning `int` share a boxed slot.
#[test]
fn test_override_return_slots_nullable_parent_and_int_override() {
    assert_clean(compile_and_run_with_heap_debug(r#"<?php
class A0 { function find($k) { if ($k > 0) { return "hit$k"; } return null; } }
class A1 extends A0 { function find($k) { return $k * 2; } }
function look(A0 $a, $k) { var_dump($a->find($k)); }
look(new A0, 1); look(new A0, 0); look(new A1, 3);
"#), r#"string(4) "hit1"
NULL
int(6)
"#);
}

/// Overrides returning `$this` or a subclass instance agree with their parent, so the chained child-only call still type-checks.
#[test]
fn test_override_return_slots_fluent_this_returns_stay_typed() {
    assert_clean(compile_and_run_with_heap_debug(r#"<?php
class P { public $log = []; function set($k) { $this->log[] = $k; return $this; } function make() { return new P; } }
class C extends P { function set($k) { $this->log[] = strtoupper($k); return $this; } function only() { return count($this->log); } function make() { return new C; } }
$c = new C; echo $c->set("a")->set("b")->only(), "\n";
function f(P $p) { return get_class($p->set("x")->make()); }
echo f(new P), f(new C), "\n";
"#), r#"2
PC
"#);
}

/// An override that implements a declared `int` interface method is read through the interface as an `int`, so its slot is not boxed.
#[test]
fn test_override_return_slots_interface_typed_slot_keeps_interface_abi() {
    assert_clean(compile_and_run_with_heap_debug(r#"<?php
interface J { function w(): int; }
class E { function w() { return "e"; } }
class F extends E implements J { function w(): int { return 7; } }
function j(J $j) { $x = $j->w(); var_dump($x + 1); }
j(new F);
function e(E $e) { var_dump($e->w()); }
e(new E);
"#), r#"int(8)
string(1) "e"
"#);
}

/// A `: static` override of an untyped `int` parent keeps the object its call sites rebind to the receiver.
#[test]
fn test_override_return_slots_late_static_override_keeps_its_object() {
    assert_clean(compile_and_run_with_heap_debug(r#"<?php
class P0 { function make() { return 1; } }
class P1 extends P0 { function make(): static { return $this; } }
$p = new P1; echo get_class($p->make()), "\n";
function m(P0 $p) { var_dump($p->make()); } m(new P0);
"#), r#"P1
int(1)
"#);
}

/// Function bodies checked before method inference read an untyped abstract slot whose overrides return properties as `mixed`, not as the syntactic `int` guess.
#[test]
fn test_override_return_slots_untyped_abstract_slot_is_mixed_before_method_inference() {
    assert_clean(compile_and_run_with_heap_debug(r#"<?php
abstract class B { abstract function v(); }
class C extends B { public $s = "x"; function v() { return $this->s; } }
class D extends B { public $t = "y"; function v() { return $this->t; } }
function f(B $b) { return $b->v(); }
var_dump(f(new C)); var_dump(f(new D));
function g(B $b) { $v = $b->v(); return $v . "!"; }
echo g(new C), g(new D), "\n";
"#), r#"string(1) "x"
string(1) "y"
x!y!
"#);
}

/// Sibling `return $this` overrides of an untyped abstract method chain through the abstract class without boxing.
#[test]
fn test_override_return_slots_sibling_fluent_overrides_share_the_common_class() {
    assert_clean(compile_and_run_with_heap_debug(r#"<?php
abstract class B { public $n = 0; abstract function bump(); function get() { return $this->n; } }
class C extends B { function bump() { $this->n++; return $this; } function onlyC() { return "c" . $this->n; } }
class D extends B { function bump() { $this->n += 10; return $this; } }
function twice(B $b) { return $b->bump()->bump()->get(); }
echo twice(new C), " ", twice(new D), "\n";
$c = new C; echo $c->bump()->onlyC(), "\n";
"#), r#"2 20
c1
"#);
}

/// A function body checked before method inference returns a concrete untyped parent's `return $this->s` slot as `mixed`, not as the syntactic `int` guess.
#[test]
fn test_override_return_slots_concrete_parent_with_guessed_return_reads_mixed_in_functions() {
    assert_clean(compile_and_run_with_heap_debug(r#"<?php
class P0 { public $s = "a"; function z() { return $this->s; } }
class P1 extends P0 { function z() { return 5; } }
function m(P0 $p) { return $p->z(); }
var_dump(m(new P0), m(new P1));
"#), r#"string(1) "a"
int(5)
"#);
}

/// The same guessed-return slot reached through an untyped abstract parent.
#[test]
fn test_override_return_slots_abstract_parent_with_guessed_return_reads_mixed_in_functions() {
    assert_clean(compile_and_run_with_heap_debug(r#"<?php
abstract class A { abstract function z(); }
class A1 extends A { public $s = "a"; function z() { return $this->s; } }
class A2 extends A { function z() { return 5; } }
function m(A $p) { return $p->z(); }
var_dump(m(new A1), m(new A2));
"#), r#"string(1) "a"
int(5)
"#);
}

/// A three-level chain where only the grandchild overrides a guessed-return parent, read through the root and the middle class.
#[test]
fn test_override_return_slots_three_level_chain_with_guessed_return() {
    assert_clean(compile_and_run_with_heap_debug(r#"<?php
class T0 { public $s = "a"; function z() { return $this->s; } }
class T1 extends T0 { }
class T2 extends T1 { function z() { return 2.5; } }
function m(T0 $p) { return $p->z(); }
function n(T1 $p) { $v = $p->z(); return [$v]; }
var_dump(m(new T0), m(new T1), m(new T2), n(new T2));
"#), r#"string(1) "a"
string(1) "a"
float(2.5)
array(1) {
  [0]=>
  float(2.5)
}
"#);
}

/// An untyped abstract static method takes the type its overrides share, or `mixed` when they
/// differ, for `static::` calls, calls through a class name and calls from functions.
#[test]
fn test_override_return_slots_abstract_static_slot_follows_its_overrides() {
    assert_clean(compile_and_run_with_heap_debug(r#"<?php
abstract class S { abstract static function mk(); static function go() { return static::mk(); } static function name() { return "S"; } }
class S1 extends S { static function mk() { return "one"; } }
class S2 extends S { static function mk() { return 2.5; } static function name() { return ["n" => 2]; } }
class S3 extends S2 { }
class S4 extends S3 { static function mk() { return [static::class]; } }
foreach (["S1", "S2", "S3", "S4"] as $c) { echo json_encode($c::go()), json_encode($c::name()), "\n"; }
function g() { return S4::go(); }
echo json_encode(g()), S2::name()["n"], S1::mk() . "!", "\n";
"#), r#""one""S"
2.5{"n":2}
2.5{"n":2}
["S4"]{"n":2}
["S4"]2one!
"#);
}

/// Declared overrides of one untyped abstract method that differ from each other make it
/// `mixed` for functions and for method bodies.
#[test]
fn test_override_return_slots_differing_declared_overrides_of_an_abstract() {
    assert_clean(compile_and_run_with_heap_debug(r#"<?php
abstract class A0 { abstract function v(); }
class A1 extends A0 { function v(): string { return "a1"; } }
class A2 extends A0 { function v(): int { return 5; } }
class U { function get(A0 $a) { return $a->v(); } function two(A0 $a) { $x = $a->v(); return [$x, $a->v()]; } }
function f(A0 $a) { return $a->v(); }
$u = new U;
foreach ([new A1, new A2] as $a) { echo json_encode([$u->get($a), f($a), $u->two($a)]), "\n"; }
"#), r#"["a1","a1",["a1","a1"]]
[5,5,[5,5]]
"#);
}

/// A result read by a function before method inference still works as an array or a number.
#[test]
fn test_override_return_slots_guessed_results_are_iterated_indexed_and_counted() {
    assert_clean(compile_and_run_with_heap_debug(r#"<?php
abstract class R { public $items = [3, 1, 2]; public $n = 4; abstract function items(); function size() { return $this->n; } }
class RA extends R { function items() { return $this->items; } }
class RB extends R { function items() { return array_reverse($this->items); } function size() { return $this->n * 2; } }
function total(R $r) { $t = 0; foreach ($r->items() as $i) { $t += $i; } return $t + $r->size(); }
function pick(R $r) { $a = $r->items(); $a[] = 9; return $r->items()[0] . "/" . count($a); }
function dashes(R $r): string { return str_repeat("-", $r->size()); }
foreach ([new RA, new RB] as $r) { echo total($r), " ", pick($r), " ", dashes($r), "\n"; }
"#), r#"10 3/4 ----
14 2/4 --------
"#);
}

/// An override that returns by reference counts in its family: calls through the by-value parent,
/// abstract or not, convert its result to a type that has room for it and for its siblings.
#[test]
fn test_override_return_slots_reference_override_of_by_value_parent() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
abstract class B { abstract function v(); }
class C extends B { public $a = [1, "x"]; function &v() { return $this->a; } }
class D extends B { function v() { return 2.5; } }
class P { public $s = "p"; function v() { return 1; } function go() { return $this->v(); } }
class A extends P { function &v() { return $this->s; } }
function f(B $b) { return $b->v(); }
function g(P $p) { return $p->v(); }
echo json_encode([f(new C), f(new D), g(new P), g(new A), (new P)->go(), (new A)->go()]), "\n";
$c = new C; $r = &$c->v(); $r[] = 9;
for ($i = 0; $i < 2; $i++) { echo json_encode(f($c)), "\n"; }
"#,
    );
    assert_clean(out, "[[1,\"x\"],2.5,1,\"p\",1,\"p\"]\n[1,\"x\",9]\n[1,\"x\",9]\n");
}

/// A `never` override hands nothing over, so it does not type the calls that reach its siblings.
#[test]
fn test_override_return_slots_never_override_does_not_type_its_siblings() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
abstract class B { abstract function v(); function go() { return $this->v(); } }
class C extends B { function v(): never { throw new Exception("never"); } }
class D extends B { function v() { return "d"; } }
function f(B $b) { return $b->v(); }
var_dump(f(new D), (new D)->go());
try { f(new C); } catch (Exception $e) { echo $e->getMessage(), "\n"; }
"#,
    );
    assert_output(out, "string(1) \"d\"\nstring(1) \"d\"\nnever\n");
}
