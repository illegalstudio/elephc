//! Purpose:
//! Regressions for dispatch on the runtime class, relative property types and anonymous names.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every expected output was produced by PHP 8.5.
//! - Declared types are deliberately wider than the runtime classes: the implementation that
//!   runs must come from the object.

use super::*;

/// A value typed with a base class, abstract or not, converts through the override of its own class.
#[test]
fn test_inherited_to_string_runs_the_override_of_the_runtime_class() {
    let out = compile_and_run(r##"<?php
abstract class A implements Stringable {}
class B extends A { public function __toString(): string { return "B"; } }
class C extends B { public function __toString(): string { return "C"; } }
function f(A $a): void { echo $a, "|"; $s = (string)$a; echo "$a$s\n"; }
function g(B $b): void { echo $b, (string)$b, "$b", "\n"; }
f(new B); f(new C); g(new B); g(new C);
"##);
    assert_eq!(out, r##"B|BB
C|CC
BBB
CCC
"##);
}

/// `[]`, `isset`, `unset`, `count()` and `foreach` on a base-typed value reach the overrides.
#[test]
fn test_inherited_array_access_and_iterators_run_the_override_of_the_runtime_class() {
    let out = compile_and_run(r##"<?php
class A implements ArrayAccess, IteratorAggregate, Countable {
 public function offsetGet(mixed $k): mixed { return "A$k"; } public function offsetSet(mixed $k, mixed $v): void { echo "Aset"; } public function offsetExists(mixed $k): bool { return false; } public function offsetUnset(mixed $k): void { echo "Aunset"; }
 public function getIterator(): Iterator { return new ArrayIterator(["A"]); } public function count(): int { return 1; } }
class B extends A { public function offsetGet(mixed $k): mixed { return "B$k"; } public function offsetSet(mixed $k, mixed $v): void { echo "Bset"; } public function offsetExists(mixed $k): bool { return true; } public function offsetUnset(mixed $k): void { echo "Bunset"; }
 public function getIterator(): Iterator { return new ArrayIterator(["B"]); } public function count(): int { return 2; } }
class I implements Iterator { public int $n = 0; public function current(): mixed { return "I"; } public function key(): mixed { return "kI"; } public function next(): void { $this->n++; } public function rewind(): void { echo "rI"; } public function valid(): bool { return $this->n < 1; } }
class J extends I { public function current(): mixed { return "J"; } public function key(): mixed { return "kJ"; } public function rewind(): void { echo "rJ"; } public function valid(): bool { return $this->n < 2; } }
function f(A $a): void { echo $a[1]; $a[2] = 3; var_dump(isset($a[1])); unset($a[1]); foreach ($a as $v) echo $v; echo count($a), "\n"; }
function g(I $a): void { foreach ($a as $k => $v) echo $k, $v; echo "\n"; }
f(new B); g(new J);
"##);
    assert_eq!(out, r##"B1Bsetbool(true)
BunsetB2
rJkJJkJJ
"##);
}

/// `self`, `parent` and an ordinary class name type a property.
#[test]
fn test_properties_accept_the_self_and_parent_types() {
    let out = compile_and_run(r##"<?php
class P { public self $q; public ?parent2 $r = null; public int $prop = 7; }
class parent2 {}
class D extends P { public parent $up; }
$p = new P; $p->q = $p; echo get_class($p->q), "\n";
$d = new D; $d->up = $p; echo get_class($d->up), "\n";
"##);
    assert_eq!(out, r##"P
P
"##);
}

/// Closures survive a `mixed` return, an `instanceof` narrowing and a property read in an arrow function.
#[test]
fn test_closures_returned_through_mixed_stay_callable() {
    let out = compile_and_run(r##"<?php
class P { public int $prop = 7; public static mixed $s = [1, 2]; }
function make(int $n): mixed { return function (int $a) use ($n) { return $a + $n; }; }
function keep(mixed $f): ?Closure { return $f instanceof Closure ? $f : null; }
$read = fn() => (new P)->prop;
echo make(3)(4), " ", $read(), " ", keep(make(1))(1), " ";
var_dump(keep(5)); echo count(P::$s), "\n";
"##);
    assert_eq!(out, r##"7 7 2 NULL
2
"##);
}

/// An anonymous class is named after its parent, its first interface, or `class`.
#[test]
fn test_anonymous_classes_have_php_names() {
    let out = compile_and_run(r##"<?php
class Base {} interface I {}
$o = new class extends Base { public int $a = 1; }; $p = new class implements I {};
foreach ([$o, $p, new class {}] as $x) {
  $r = new ReflectionClass($x); $n = $r->getName();
  echo strtok($n, "\0"), " ", $n === get_class($x) ? "same" : "differs", " ", var_export($r->isAnonymous(), true), "\n";
}
"##);
    assert_eq!(out, r##"Base@anonymous same true
I@anonymous same true
class@anonymous same true
"##);
}

/// A property read on a value typed `?object` keeps the property's own type.
#[test]
fn test_property_read_on_a_nullable_object_type_keeps_the_value() {
    let out = compile_and_run(r##"<?php
class X { public function __construct(public int $n, public string $name) {} }
function q(): ?object { return new X(6, "Bob"); }
echo q()->name, ":", q()->n;
"##);
    assert_eq!(out, "Bob:6");
}

/// A computed string key is released after it indexes a `mixed` value, an absent one included,
/// and an `ArrayAccess` object behind that value may keep it.
#[test]
fn test_computed_string_keys_on_mixed_values_are_released() {
    let out = crate::support::compile_and_run_with_heap_debug(r##"<?php
class Keep implements ArrayAccess {
    public array $k = [];
    public function offsetExists(mixed $o): bool { return true; }
    public function offsetGet(mixed $o): mixed { if ($o === "throw") { throw new Exception($o); } $this->k[] = $o; return $o . "!"; }
    public function offsetSet(mixed $o, mixed $v): void {}
    public function offsetUnset(mixed $o): void {}
}
function box(mixed $v): mixed { return $v; }
function run(string $x): void {
    $keep = new Keep;
    $object = box($keep);
    $array = box(["ab1" => ["z" => 5]]);
    for ($i = 0; $i < 3; $i++) {
        echo $object[strtolower($x)], $array[strtolower($x)][strtolower("Z")], $array[strtolower("NO")] ?? "d";
        try { echo $object[strtolower("THROW")]; } catch (Exception $e) { echo $e->getMessage(), "|"; }
    }
    echo implode(",", $keep->k);
}
run("AB" . $argc);
"##);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "ab1!5dthrow|ab1!5dthrow|ab1!5dthrow|ab1,ab1,ab1");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Constructions abandoned by a throwing argument give their object number back, as in PHP.
/// The exception table has one entry per number, so leaked numbers would leave it.
#[test]
fn test_abandoned_constructions_give_their_object_numbers_back() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
class Box {
    public $a; public $b;
    function __construct($a = null, $b = null) { $this->a = $a; $this->b = $b; }
    static function late() { return new static(new stdClass, fail()); }
}
class Late extends Box {}
function fail() { throw new Exception('x'); }
function next_number() { $o = new stdClass; return spl_object_id($o); }
function suspended() { $b = new Box(new stdClass, yield 1); echo get_class($b->a), $b->b; }
function abandon($f) {
    for ($i = 0; $i < 20; $i++) {
        try { $f(); } catch (Exception $e) { $n = count($e->getTrace()); }
        unset($e);
    }
    unset($f);
    echo next_number() < 12 ? 'ok ' : 'leaked ';
}
$class = $argc > 0 ? 'Box' : 'Late';
$b = new $class(new Box(new stdClass), new stdClass);
echo spl_object_id($b), spl_object_id($b->a), spl_object_id($b->a->a), spl_object_id($b->b), ' ';
unset($b);
abandon(fn() => new Box(new stdClass, fail()));
abandon(fn() => new Box(new Box(new stdClass, fail())));
abandon(fn() => new Box(b: fail(), a: new stdClass));
abandon(fn() => new $class(new stdClass, fail()));
abandon(fn() => new $class(...[new stdClass, fail()]));
abandon(fn() => Late::late());
abandon(function () { $g = suspended(); $g->current(); });
$g = suspended(); $g->current(); $g->send(2); unset($g);
"##,
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert_eq!(out.stdout, "1234 ok ok ok ok ok ok ok stdClass2");
}

/// Verifies `new $class` keeps its object through closures, `?:`, `??` and `match`.
#[test]
fn test_new_of_a_runtime_class_keeps_its_object_in_every_expression() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
class T { public $k; function __construct($k) { $this->k = $k; } }
class U extends T {}
$c = $argc > 0 ? 'U' : 'T';
$none = $argc > 5 ? 1 : null;
$values = [
    (fn() => new $c(1))(),
    (function () use ($c) { return new $c(2); })(),
    $argc > 0 ? new $c(3) : null,
    $argc > 5 ? 1 : new $c(4),
    $none ?? new $c(5),
    match (true) { $argc > 5 => null, default => new $c(6) },
    (fn() => [new $c(7)])()[0],
];
foreach ($values as $value) { echo get_class($value), $value->k, ' '; }
"##,
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert_eq!(out.stdout, "U1 U2 U3 U4 U5 U6 U7 ");
}
