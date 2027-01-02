//! Purpose:
//! Regression tests for property accesses that reach `__get`, `__set`, `__isset`, `__unset` or a
//! property hook from an unusual place: inside the accessor itself, through an `object` or a
//! run-time name, in a silent subscript chain, or from a function that walks an object.
//!
//! Called from:
//! - `cargo test --test codegen_tests_oop magic_property_guards` through Rust's test harness.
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

/// A method found by walking `ReflectionObject::getMethods()` can be run with `invokeArgs()`.
///
/// The heap is not checked: the array given to a method whose result is `mixed` stays alive.
#[test]
fn test_walked_methods_run_with_invoke_args() {
    let out = compile_and_run(
        r#"<?php
class Home { public function index(): string { return 'welcome'; } }
$home = new Home;
foreach ((new ReflectionObject($home))->getMethods() as $method) { echo $method->invokeArgs($home, []); }
"#,
    );
    assert_eq!(out, "welcome");
}

/// `__get` that reads the same name again gets the plain property, not itself.
#[test]
fn test_get_guard_reads_the_plain_property() {
    assert_clean_run(
        r#"<?php
class C { public $_; public function __get($n) { echo "get $n\n"; return $this->$n; } }
class D { private $z = 1; public function __get($n) { echo "get $n\n"; return $this->$n; } }
class E { public $_; public function __get($n) { echo "get $n\n"; return $this->x; } }
$c = new C; var_dump($c->x); var_dump($c->x);
$d = new D; var_dump($d->z); var_dump($d->y);
$e = new E; var_dump($e->x); var_dump($e->y);
"#,
        r#"get x
NULL
get x
NULL
get z
int(1)
get y
NULL
get x
NULL
get y
get x
NULL
"#,
    );
}

/// `__isset` and `__unset` that repeat their own access act on the plain property.
#[test]
fn test_isset_and_unset_guards_act_on_the_plain_property() {
    assert_clean_run(
        r#"<?php
#[AllowDynamicProperties]
class C {
    public $_;
    public function __get($n) { echo "get $n\n"; return $this->$n ?? 'none'; }
    public function __isset($n) { echo "isset $n\n"; return isset($this->$n); }
    public function __unset($n) { echo "unset $n\n"; unset($this->$n); }
}
$c = new C;
var_dump($c->x, isset($c->y), $c->z ?? 3, empty($c->q));
unset($c->w);
"#,
        r#"get x
isset x
isset y
isset z
isset q
string(4) "none"
bool(false)
int(3)
bool(true)
unset w
"#,
    );
}

/// An accessor that throws leaves no guard behind: the next access reaches it again.
#[test]
fn test_set_guard_ends_with_an_exception() {
    assert_clean_run(
        r#"<?php
class C {
    public $_;
    public function __get($n) { echo "get $n\n"; throw new Exception($n); }
    public function __isset($n) { echo "isset $n\n"; throw new Exception($n); }
}
$c = new C;
for ($i = 0; $i < 2; $i++) {
    try { echo $c->a; } catch (Exception $e) { echo "caught ", $e->getMessage(), "\n"; }
    try { var_dump(isset($c->a)); } catch (Exception $e) { echo "caught ", $e->getMessage(), "\n"; }
}
"#,
        r#"get a
caught a
isset a
caught a
get a
caught a
isset a
caught a
"#,
    );
}

/// `unset()` of a property finds `__unset` and declared slots on `object` and `mixed` receivers,
/// for a literal and for a run-time name.
#[test]
fn test_unset_reaches_an_object_of_unknown_class() {
    assert_clean_run(
        r#"<?php
class C { public int $a = 1; public int $b = 2; public function __unset($n) { echo "unset $n\n"; } }
function one(object $o, string $n) { unset($o->a); unset($o->$n); unset($o->nope); var_dump($o); }
function two(mixed $o, string $n) { unset($o->a); unset($o->$n); unset($o->nope); var_dump($o); }
one(new C, 'b'); two(new C, 'b'); two(new C, 'other');
$c = new C; $n = 'zz'; unset($c->$n); unset($c->magic); var_dump($c);
"#,
        r#"unset nope
object(C)#1 (0) {
  ["a"]=>
  uninitialized(int)
  ["b"]=>
  uninitialized(int)
}
unset nope
object(C)#1 (0) {
  ["a"]=>
  uninitialized(int)
  ["b"]=>
  uninitialized(int)
}
unset other
unset nope
object(C)#1 (1) {
  ["a"]=>
  uninitialized(int)
  ["b"]=>
  int(2)
}
unset zz
unset magic
object(C)#1 (2) {
  ["a"]=>
  int(1)
  ["b"]=>
  int(2)
}
"#,
    );
}

/// `isset()`, `empty()` and `??` on a subscript of a magic property ask `__isset` and then
/// `__get`.
#[test]
fn test_silent_chain_asks_isset_first() {
    assert_clean_run(
        r#"<?php
#[AllowDynamicProperties]
class C {
    public $_;
    public function __isset($n) { echo "isset $n\n"; return $n !== 'no'; }
    public function __get($n) { echo "get $n\n"; return ['a' => 1]; }
}
$o = new C; $n = 'q';
var_dump(isset($o->p['a']), isset($o->$n['a']), isset($o->p['b']), $o->p['a'] ?? 5, $o->$n['b'] ?? 6, empty($o->p['a']));
var_dump(isset($o->no['a']), $o->no['a'] ?? 7, empty($o->no['a']));
function t(object $o) {
    $n = 'q';
    var_dump(isset($o->p['a']), isset($o->$n['a']), isset($o->p['b']), $o->p['a'] ?? 5, $o->$n['b'] ?? 6, empty($o->p['a']));
    var_dump(isset($o->no['a']), $o->no['a'] ?? 7);
}
t($o);
"#,
        r#"isset p
get p
isset q
get q
isset p
get p
isset p
get p
isset q
get q
isset p
get p
bool(true)
bool(true)
bool(false)
int(1)
int(6)
bool(false)
isset no
isset no
isset no
bool(false)
int(7)
bool(true)
isset p
get p
isset q
get q
isset p
get p
isset p
get p
isset q
get q
isset p
get p
bool(true)
bool(true)
bool(false)
int(1)
int(6)
bool(false)
isset no
isset no
bool(false)
int(7)
"#,
    );
}

/// A run-time name that names no property reads as null, whatever the types of the others.
#[test]
fn test_run_time_name_that_names_nothing() {
    assert_clean_run(
        r#"<?php
class I { public int $a = 3; }
class S { public string $s = 'x'; }
class A { public array $s = [1]; }
class N {}
$n = 'zz';
foreach ([1, 2] as $_) {
    $i = new I; $s = new S; $a = new A; $e = new N;
    var_dump($i->$n, $s->$n, $a->$n, $e->$n);
}
"#,
        r#"NULL
NULL
NULL
NULL
NULL
NULL
NULL
NULL
"#,
    );
}

/// A clone keeps a typed string property uninitialized.
#[test]
fn test_clone_keeps_an_unset_string_slot() {
    assert_clean_run(
        r#"<?php
class C { public string $foo = 'A'; public string $dummy; }
$a = new C; $b = clone $a;
var_dump($b->foo, $b);
function f(object $o) { $c = clone $o; $c->dummy = 'set'; var_dump($c->foo, $c->dummy, $o); }
f($a);
"#,
        r#"string(1) "A"
object(C)#2 (1) {
  ["foo"]=>
  string(1) "A"
  ["dummy"]=>
  uninitialized(string)
}
string(1) "A"
string(3) "set"
object(C)#1 (1) {
  ["foo"]=>
  string(1) "A"
  ["dummy"]=>
  uninitialized(string)
}
"#,
    );
}

/// `get_object_vars()` and `json_encode()` read a hooked property through its getter; a cast and
/// `serialize()` keep the stored values and leave virtual properties out.
#[test]
fn test_walkers_read_hooked_properties() {
    assert_clean_run(
        r#"<?php
class A {
    public int $v { get => 42; }
    public int $b = 3 { get => $this->b * 2; }
    public string $p = "x" { get => $this->p . "y"; }
    public ?array $r = [1] { get => $this->r; }
    public int $w { set { echo "never\n"; } }
    private int $hidden { get { echo "never\n"; return 1; } }
}
$a = new A;
var_dump(get_object_vars($a));
echo json_encode($a), "\n", json_encode(['k' => $a, 'l' => [$a]], JSON_PRETTY_PRINT), "\n";
var_dump((array) $a);
echo serialize($a), "\n";
var_dump(unserialize(serialize($a)));
"#,
        r#"array(4) {
  ["v"]=>
  int(42)
  ["b"]=>
  int(6)
  ["p"]=>
  string(2) "xy"
  ["r"]=>
  array(1) {
    [0]=>
    int(1)
  }
}
{"v":42,"b":6,"p":"xy","r":[1]}
{
    "k": {
        "v": 42,
        "b": 6,
        "p": "xy",
        "r": [
            1
        ]
    },
    "l": [
        {
            "v": 42,
            "b": 6,
            "p": "xy",
            "r": [
                1
            ]
        }
    ]
}
array(3) {
  ["b"]=>
  int(3)
  ["p"]=>
  string(1) "x"
  ["r"]=>
  array(1) {
    [0]=>
    int(1)
  }
}
O:1:"A":3:{s:1:"b";i:3;s:1:"p";s:1:"x";s:1:"r";a:1:{i:0;i:1;}}
object(A)#2 (3) {
  ["b"]=>
  int(3)
  ["p"]=>
  string(1) "x"
  ["r"]=>
  array(1) {
    [0]=>
    int(1)
  }
}
"#,
    );
}

/// A getter that throws while an object is walked leaves no value behind.
#[test]
fn test_getter_that_throws_in_a_walk() {
    assert_clean_run(
        r#"<?php
class T {
    public $a = ['x'];
    public int $bad { get { throw new Exception('boom'); } }
    public $z = 2;
}
for ($i = 0; $i < 2; $i++) {
    try { echo json_encode(['t' => new T]); } catch (Exception $e) { echo $e->getMessage(), "\n"; }
    try { var_dump(get_object_vars(new T)); } catch (Exception $e) { echo $e->getMessage(), "\n"; }
}
echo json_encode([1, 'two']), "\n";
"#,
        r#"boom
boom
boom
boom
[1,"two"]
"#,
    );
}

/// A getter that runs `json_encode()` does not disturb the encoding that called it.
#[test]
fn test_getter_may_encode_json_itself() {
    assert_clean_run(
        r#"<?php
class In { public $q = [1, 'a']; }
class A {
    public string $j { get => json_encode(new In, JSON_PRETTY_PRINT) . str_repeat('-', 3); }
    public $next;
}
$a = new A; $a->next = new A;
echo json_encode(['before' => 'é', 'a' => $a, 'after' => 1]), "\n";
"#,
        r#"{"before":"\u00e9","a":{"j":"{\n    \"q\": [\n        1,\n        \"a\"\n    ]\n}---","next":{"j":"{\n    \"q\": [\n        1,\n        \"a\"\n    ]\n}---","next":null}},"after":1}
"#,
    );
}

/// `json_encode()` includes the dynamic properties of a class that allows them.
#[test]
fn test_json_encodes_dynamic_properties() {
    assert_clean_run(
        r#"<?php
#[AllowDynamicProperties] class D { public $one = 1; protected $no = 2; }
$d = new D;
echo json_encode($d), "\n";
$d->two = "t\"w"; $d->three = new D; $d->three->deep = [new D];
echo json_encode(['x' => $d, 'y' => 1]), "\n";
echo json_encode($d, JSON_PRETTY_PRINT), "\n";
var_dump(json_encode($d, 0, 3), json_last_error_msg());
unset($d->two, $d->three);
echo json_encode($d), "\n";
"#,
        r#"{"one":1}
{"x":{"one":1,"two":"t\"w","three":{"one":1,"deep":[{"one":1}]}},"y":1}
{
    "one": 1,
    "two": "t\"w",
    "three": {
        "one": 1,
        "deep": [
            {
                "one": 1
            }
        ]
    }
}
bool(false)
string(28) "Maximum stack depth exceeded"
{"one":1}
"#,
    );
}

/// `??` after an `__isset` that says no is the default, even when `__get` is declared to return a
/// string.
#[test]
fn test_probe_of_a_string_getter_can_be_null() {
    assert_clean_run(
        r#"<?php
class C {
    public function __isset($n) { return $n === 'yes'; }
    public function __get($n): string { return "got $n"; }
}
$c = new C;
var_dump($c->yes ?? 'default', $c->no ?? 'default');
"#,
        r#"string(7) "got yes"
string(7) "default"
"#,
    );
}

/// A method that counts its arguments gets the right count when another class has a method of the
/// same name with other parameters.
#[test]
fn test_mixed_receiver_counts_the_arguments_of_its_method() {
    assert_clean_run(
        r#"<?php
class One { public function run(array $args = [], $z = 1): string { return count($args) . 'one'; } }
class Two { public function run(mixed $o = null, int $n = 1): string { return func_num_args() . $n . get_class($o); } }
function call(mixed $m, $o) { return $m->run($o, 7); }
echo call(new Two, new One), "\n";
"#,
        r#"27One
"#,
    );
}

/// A surplus argument given to a method of a `mixed` receiver is dropped by the method that does not
/// take it and appears in its trace, while another class of the same program takes it.
#[test]
fn test_surplus_argument_of_a_mixed_receiver() {
    assert_clean_run(
        r#"<?php
class P { function s(object $o, $v) { return 1; } function k($o) { return 1; } function w($o) { return 1; } }
class Q {
    function s(object $object) { return 'Q'; } function k($o) { return get_class($o); }
    function w($o): string { return strtoupper('w'); }
}
class T { function s(object $object) { throw new Exception('t'); } }
function f(mixed $p, mixed $o) { return $p->s($o, 'value'); }
function g(mixed $p, mixed $o) { return $p->k($o); }
function h(mixed $p, mixed $o) { return $p->w($o); }
echo f(new Q, new P), f(new P, new P), g(new Q, new P), g(new P, new P), h(new Q, new P), "\n";
try { f(new T, new P); } catch (Exception $e) { echo $e->getMessage(), substr(strstr($e->getTraceAsString(), 'T->s('), 0, 25), "\n"; }
"#,
        r#"Q1P1W
tT->s(Object(P), 'value')

"#,
    );
}

/// An anonymous class is found by its run-time class in a program that uses Reflection, where its
/// name is the one PHP gives it: a surplus argument, hooks, arrays and `&__get()` all reach it.
#[test]
fn test_anonymous_class_is_found_by_its_run_time_class() {
    assert_clean_run(
        r#"<?php
class B { public $a = 1; }
function f(callable $mk, mixed $p) {
    try { $p->setRawValueWithoutLazyInitialization($mk(), 'value'); echo "set\n"; } catch (Exception $e) { echo get_class($e), " ", $e->getMessage(), "\n"; }
    try { $p->skipLazyInitialization($mk()); echo "skipped\n"; } catch (Exception $e) { echo get_class($e), " ", $e->getMessage(), "\n"; }
}
$r = new ReflectionClass('B');
$mk = fn() => $r->newLazyGhost(function ($o) { throw new Exception('initializer'); });
f($mk, new class { function skipLazyInitialization(object $object) { throw new ReflectionException('a'); } function setRawValueWithoutLazyInitialization(object $object) { throw new ReflectionException('b'); } });
foreach ($r->getProperties() as $p) { f($mk, $p); }
function w(object $o) { $o->v = 'w'; $o->list[] = 5; $x = &$o->magic; $x = 3; echo $o->v, json_encode($o->list), $o->magic, "\n"; }
w(new class { public $list = []; public $v { set { $this->v = $value . '!'; } } private $s; function &__get($n) { return $this->s; } });
"#,
        r#"ReflectionException b
ReflectionException a
set
skipped
w![5]3
"#,
    );
}
