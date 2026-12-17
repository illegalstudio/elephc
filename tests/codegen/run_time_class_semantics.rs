//! Purpose:
//! End-to-end regressions for lowering decisions that php takes from the RUN-TIME value rather
//! than from the static type: `Closure::bind()` scopes, callbacks resolved on the object's class,
//! `??` over a property a subclass declares, `foreach` over a subclass that is traversable,
//! internal pointers on non-local places, unpacked integer keys and no-interpreter `extract()`.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Each expected text is `php -n`'s output for the same program (php 8.5.10).

use crate::support::*;

/// Only a closure LITERAL is lowered in `Closure::bind()`'s scope: a property read or a static
/// call passed as the closure belongs to the class it is written in.
#[test]
fn test_closure_bind_lowers_a_non_literal_closure_in_the_enclosing_scope() {
    let out = compile_and_run(
        r#"<?php
class B { private $v = 'b-private'; }
class A {
    private $fn;
    function __construct() { $this->fn = function () { return $this->v; }; }
    private static function factory() { return function () { return 'factory'; }; }
    function rebind($o) { $c = \Closure::bind($this->fn, $o, B::class); return $c(); }
    function rebind2() { $c = \Closure::bind(self::factory(), null, B::class); return $c(); }
}
$a = new A();
echo $a->rebind(new B()), "\n";
echo $a->rebind2(), "\n";
"#,
    );
    assert_eq!(out, "b-private\nfactory\n");
}

/// A `[$object, 'method']` callback is resolved on the object's run-time class, which may widen a
/// protected method; an inaccessible one still throws php's `TypeError`, after the arguments ran.
#[test]
fn test_invoke_only_callback_is_resolved_on_the_run_time_class() {
    let out = compile_and_run(
        r#"<?php
class Box { protected function cmp($a, $b) { return $a <=> $b; } }
class OpenBox extends Box { public function cmp($a, $b) { return $a <=> $b; } }
function s(Box $b, array $x) { usort($x, [$b, 'cmp']); return $x; }
echo implode(',', s(new OpenBox(), [3, 1, 2])), "\n";
function effect() { echo "effect\n"; return [2, 1]; }
class Hidden { protected function h($a, $b) { return 0; } }
$h = new Hidden();
try { $r = effect(); usort($r, [$h, 'h']); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { array_map([$h, 'h'], effect()); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(
        out,
        "1,2,3\neffect\nusort(): Argument #2 ($callback) must be a valid callback, cannot access protected method Hidden::h()\neffect\narray_map(): Argument #1 ($callback) must be a valid callback or null, cannot access protected method Hidden::h()\n"
    );
}

/// `$o->prop ?? $default` is not folded to the default when a class inheriting the receiver's
/// static class declares the property or answers it through `__get()`.
#[test]
fn test_null_coalesce_reads_a_property_only_a_subclass_supplies() {
    let out = compile_and_run(
        r#"<?php
class Base { function label() { return $this->label ?? 'none'; } }
class Child extends Base { public $label = 'kid'; }
echo (new Child())->label(), "\n";
echo (new Base())->label(), "\n";
function f(Base $o) { return $o->extra ?? 'd'; }
class Magic extends Base { function __isset($n) { return true; } function __get($n) { return "magic-$n"; } }
echo f(new Magic()), "\n";
echo f(new Base()), "\n";
"#,
    );
    assert_eq!(out, "kid\nnone\nmagic-extra\nd\n");
}

/// The internal pointer of a stable non-local place (`$cfg['items']`, `$box->items`,
/// `Box::$queue`) is shared by the seeks and reads of one frame.
#[test]
fn test_internal_pointer_of_a_non_local_place_persists_in_the_frame() {
    let out = compile_and_run(
        r#"<?php
function lastKey(array $cfg) { end($cfg['items']); return key($cfg['items']); }
echo lastKey(['items' => ['a' => 1, 'b' => 2, 'c' => 3]]), "\n";
class Box { public $items = [10, 20, 30]; public static $queue = [1, 2, 3]; }
$box = new Box();
next($box->items); echo current($box->items), "\n";
reset(Box::$queue);
while (($v = next(Box::$queue)) !== false) { echo $v, ";"; }
echo "\n";
"#,
    );
    assert_eq!(out, "c\n20\n2;3;\n");
}

/// A by-value `foreach` over an object declared as a non-traversable class or an interface walks
/// the iterator when the run-time object is traversable, and the visible properties otherwise.
#[test]
fn test_foreach_over_a_declared_type_follows_the_run_time_object() {
    let out = compile_and_run(
        r#"<?php
class Bag { public $pub = 'p'; private $priv = 'q'; }
class Coll extends Bag implements IteratorAggregate { private array $items = [1, 2]; function getIterator(): Iterator { return new ArrayIterator($this->items); } }
function walk(Bag $b) { foreach ($b as $k => $v) echo "$k=$v\n"; }
walk(new Coll());
walk(new Bag());
function cnt(Countable $c) { foreach ($c as $v) echo "v=$v\n"; }
cnt(new ArrayObject([7, 8]));
"#,
    );
    assert_eq!(out, "0=1\n1=2\npub=p\nv=7\nv=8\n");
}

/// Unpacking binds the integer-keyed elements to the positions in iteration order, whatever
/// their key values.
#[test]
fn test_spread_binds_integer_keys_in_iteration_order() {
    let out = compile_and_run(
        r#"<?php
function f($a, $b = PHP_EOL) { return "$a|$b"; }
$args = array_filter(['', 'x', 'y']);
echo f(...$args), "\n";
function g($a, $b) { return "$a|$b"; }
$m = [5 => 'p', 9 => 'q'];
echo g(...$m), "\n";
"#,
    );
    assert_eq!(out, "x|y\np|q\n");
}

/// The same binding for every call form and for a list an `unset` turned into a gappy hash, heap
/// clean. `php -n`: `x|y`, `p|q`, `b|c`, `a|c|d`, `cx|y` (constructor), `p|q` (method, static
/// method, closure, `call_user_func_array`), `q` (`max`).
#[test]
fn test_spread_of_runtime_hash_binds_positionally_for_every_call_form() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function f($a, $b = PHP_EOL) { return "$a|$b"; }
function g($a, $b) { return "$a|$b"; }
function h($a, $b, $c) { return "$a|$b|$c"; }
class K {
    function __construct($a = 0, $b = 0) { echo "c$a|$b\n"; }
    function m($a, $b) { return "$a|$b"; }
    static function s($a, $b) { return "$a|$b"; }
}
$args = array_filter(['', 'x', 'y']);
echo f(...$args), "\n";
$m = [5 => 'p', 9 => 'q'];
echo g(...$m), "\n";
$u = ['a', 'b', 'c'];
unset($u[0]);
echo g(...$u), "\n";
$w = ['a', 'b', 'c', 'd'];
unset($w[1]);
echo h(...$w), "\n";
new K(...$args);
echo (new K)->m(...$m), "\n";
echo K::s(...$m), "\n";
$cl = fn($a, $b) => "$a|$b";
echo $cl(...$m), "\n";
echo call_user_func_array('g', $m), "\n";
echo max(...$m), "\n";
"#,
    );
    assert!(out.success, "stderr={}", out.stderr);
    assert_eq!(
        out.stdout,
        "x|y\np|q\nb|c\na|c|d\ncx|y\nc0|0\np|q\np|q\np|q\np|q\nq\n"
    );
}

/// A no-interpreter `extract()` imports into a local read only after the call, and answers php's
/// count of imported variables, a key naming no local of the frame included.
#[test]
fn test_no_interpreter_extract_counts_every_imported_variable() {
    let out = compile_and_run(
        r#"<?php
function f(array $a) { $n = extract($a); return $n . ($x ?? ''); }
echo f(['x' => 1, 'y' => 2]), "\n";
function g(array $a) { return extract($a); }
echo g(['ok' => 1, '1bad' => 2, 'bad-name' => 3, 7 => 4, '_u' => 5, "\u{e9}t\u{e9}" => 6]), "\n";
"#,
    );
    assert_eq!(out, "21\n3\n");
}

/// A property only the descendants of a nullable (or `|false`) class declare is read from the
/// run-time object, with php's warnings for a null receiver and for a class lacking it.
#[test]
fn test_nullable_base_receiver_reads_a_property_only_a_subclass_declares() {
    let out = compile_and_run_capture(
        r#"<?php
class N { public ?N $first = null; }
class E extends N { public string $tag = 'T'; }
class TX extends N { public int $len = 3; }
function f(?N $n) { return $n->tag; }
function g(N|false $n) { return $n->len; }
echo f(new E()), "\n";
echo g(new TX()), "\n";
var_dump(f(null));
var_dump(f(new TX()));
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "T\n3\nNULL\nNULL\n");
    assert!(out.stderr.contains("Warning: Attempt to read property \"tag\" on null"), "{}", out.stderr);
    assert!(out.stderr.contains("Warning: Undefined property: TX::$tag"), "{}", out.stderr);
}

/// A by-value `foreach` over an untyped value walks the visible properties of an ordinary object
/// it holds, from outside and from inside the class, as it does for a declared object type.
#[test]
fn test_foreach_over_an_untyped_value_walks_a_plain_objects_properties() {
    let out = compile_and_run(
        r#"<?php
function walk($v) { foreach ($v as $k => $x) echo "$k=$x\n"; }
class P {
    public $a = 1; protected $b = 2; private $c = 3;
    function inside() { walk($this); foreach ($this->self() as $k => $x) echo "in:$k=$x\n"; }
    function self() { return $this; }
}
$o = new stdClass; $o->a = 1; $o->b = "x";
walk($o);
walk(new P);
(new P)->inside();
$m = $argc > 5 ? 1 : new P;
foreach ($m as $k => $x) echo "top:$k=$x\n";
walk([5, 6]);
walk(new ArrayIterator(['i' => 9]));
function nullable(?P $p) { foreach ($p as $k => $x) echo "n:$k=$x\n"; }
nullable(new P);
"#,
    );
    assert_eq!(
        out,
        "a=1\nb=x\na=1\na=1\nin:a=1\nin:b=2\nin:c=3\ntop:a=1\n0=5\n1=6\ni=9\nn:a=1\n"
    );
}

/// Binding a non-local place (or a place it is nested in) to a different array rewinds its
/// frame cursor, as php's pointer belongs to the new array; `self::` and the class name share it.
#[test]
fn test_internal_pointer_of_a_non_local_place_rewinds_when_the_place_is_rebound() {
    let out = compile_and_run(
        r#"<?php
class Box {
    public static $p = [1, 2, 3];
    public $items = [10, 20, 30];
    static function walk() {
        next(self::$p);
        echo current(Box::$p), "\n";
        self::$p = [4, 5];
        echo current(self::$p), "\n";
    }
}
Box::walk();
$box = new Box();
next($box->items);
echo current($box->items), "\n";
$box->items = [40, 50];
echo current($box->items), "\n";
$cfg = ['items' => ['a' => 1, 'b' => 2]];
end($cfg['items']);
echo key($cfg['items']), "\n";
$cfg = ['items' => ['c' => 3, 'd' => 4]];
echo key($cfg['items']), "\n";
end($cfg['items']);
$cfg['items'] = ['e' => 5, 'f' => 6];
echo key($cfg['items']), "\n";
for ($i = 0; $i < 2; $i++) {
    Box::$p = [7, 8, 9];
    next(Box::$p);
    echo current(Box::$p), "\n";
}
"#,
    );
    assert_eq!(out, "2\n4\n20\n40\nb\nc\ne\n8\n8\n");
}
