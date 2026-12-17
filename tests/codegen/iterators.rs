//! Purpose:
//! Integration or regression tests for end-to-end codegen coverage of iterators, including foreach user iterator value only, foreach user iterator with key, and foreach user iterator break.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP fixtures are compiled to native binaries and assertions compare stdout or expected failures.

use crate::support::*;

/// Tests a user-defined class implementing Iterator with value-only foreach syntax.
/// The foreach dispatches rewind/valid/current/next against the concrete class,
/// emitting only the value ($v) on each iteration.
#[test]
fn test_foreach_user_iterator_value_only() {
    let out = compile_and_run(
        r#"<?php
class Range implements Iterator {
    private int $i;
    private int $end;
    public function __construct(int $start, int $end) {
        $this->i = $start;
        $this->end = $end;
    }
    public function rewind(): void {}
    public function valid(): bool { return $this->i < $this->end; }
    public function current(): mixed { return $this->i; }
    public function key(): mixed { return $this->i; }
    public function next(): void { $this->i = $this->i + 1; }
}
foreach (new Range(0, 3) as $v) { echo $v; }
"#,
    );
    assert_eq!(out, "012");
}

/// Tests a user-defined class implementing Iterator with key=>value foreach syntax.
/// Verifies both $k and $v are emitted correctly per iteration.
#[test]
fn test_foreach_user_iterator_with_key() {
    let out = compile_and_run(
        r#"<?php
class IntPair implements Iterator {
    private int $i;
    public function __construct() { $this->i = 10; }
    public function rewind(): void {}
    public function valid(): bool { return $this->i < 13; }
    public function current(): mixed { return $this->i; }
    public function key(): mixed { return $this->i - 10; }
    public function next(): void { $this->i = $this->i + 1; }
}
foreach (new IntPair() as $k => $v) { echo $k; echo ":"; echo $v; echo " "; }
"#,
    );
    assert_eq!(out, "0:10 1:11 2:12 ");
}

/// Tests that break inside a foreach over a user-defined Iterator terminates the loop
/// at the correct iteration (before the iteration where $v == 4).
#[test]
fn test_foreach_user_iterator_break() {
    let out = compile_and_run(
        r#"<?php
class Counter implements Iterator {
    private int $i;
    public function __construct() { $this->i = 0; }
    public function rewind(): void {}
    public function valid(): bool { return true; }
    public function current(): mixed { return $this->i; }
    public function key(): mixed { return $this->i; }
    public function next(): void { $this->i = $this->i + 1; }
}
foreach (new Counter() as $v) {
    if ($v == 4) { break; }
    echo $v;
}
"#,
    );
    assert_eq!(out, "0123");
}

/// Tests a class implementing IteratorAggregate (not Iterator directly). The foreach
/// must call getIterator() once and then dispatch rewind/valid/current/next against
/// the returned object for each iteration.
#[test]
fn test_foreach_iterator_aggregate_class() {
    // A class that implements only IteratorAggregate (not Iterator
    // directly) — foreach calls getIterator() once before the loop and
    // dispatches the per-iteration calls against the returned class.
    let out = compile_and_run(
        r#"<?php
class Range implements Iterator {
    private int $current;
    private int $end;
    public function __construct(int $start, int $end) {
        $this->current = $start;
        $this->end = $end;
    }
    public function rewind(): void {}
    public function valid(): bool { return $this->current < $this->end; }
    public function current(): mixed { return $this->current; }
    public function key(): mixed { return $this->current; }
    public function next(): void { $this->current = $this->current + 1; }
}
class Aggregate implements IteratorAggregate {
    public function getIterator(): Range { return new Range(0, 5); }
}
foreach (new Aggregate() as $v) { echo $v; echo " "; }
"#,
    );
    assert_eq!(out, "0 1 2 3 4 ");
}

/// Tests IteratorAggregate where getIterator() is declared to return the Iterator
/// interface type (而非 a concrete class). The foreach must still dispatch correctly
/// against the concrete Range object returned at runtime.
#[test]
fn test_foreach_iterator_aggregate_returning_iterator_interface() {
    let out = compile_and_run(
        r#"<?php
class Range implements Iterator {
    private int $current;
    private int $end;
    public function __construct(int $start, int $end) {
        $this->current = $start;
        $this->end = $end;
    }
    public function rewind(): void {}
    public function valid(): bool { return $this->current < $this->end; }
    public function current(): int { return $this->current; }
    public function key(): int { return $this->current; }
    public function next(): void { $this->current = $this->current + 1; }
}
class Aggregate implements IteratorAggregate {
    public function getIterator(): Iterator { return new Range(0, 3); }
}
foreach (new Aggregate() as $v) { echo $v; }
"#,
    );
    assert_eq!(out, "012");
}

/// Regression for #385: `IteratorAggregate::getIterator()` may declare the
/// marker `Traversable` return type, but foreach must dispatch through the
/// concrete Iterator methods implemented by the returned object.
#[test]
fn test_foreach_iterator_aggregate_returning_traversable_interface() {
    let out = compile_and_run(
        r#"<?php
class Range implements Iterator {
    private int $current;
    private int $end;
    public function __construct(int $start, int $end) {
        $this->current = $start;
        $this->end = $end;
    }
    public function rewind(): void {}
    public function valid(): bool { return $this->current < $this->end; }
    public function current(): int { return $this->current; }
    public function key(): int { return $this->current; }
    public function next(): void { $this->current = $this->current + 1; }
}
class Aggregate implements IteratorAggregate {
    public function getIterator(): Traversable { return new Range(0, 3); }
}
foreach (new Aggregate() as $v) { echo $v; }
"#,
    );
    assert_eq!(out, "012");
}

/// Verifies a `Traversable`-typed source dynamically supports both Iterator protocol families.
#[test]
fn test_foreach_traversable_typed_source_dispatches_runtime_protocol() {
    let out = compile_and_run(
        r#"<?php
class DirectValues implements Iterator {
    private int $position = 0;
    public function rewind(): void { $this->position = 0; }
    public function valid(): bool { return $this->position < 2; }
    public function current(): string { return "D".$this->position; }
    public function key(): int { return $this->position; }
    public function next(): void { ++$this->position; }
}
class AggregateValues implements IteratorAggregate {
    public function getIterator(): Traversable { return new DirectValues(); }
}
function dump_traversable(Traversable $values): void {
    foreach ($values as $value) { echo $value, ";"; }
}
dump_traversable(new DirectValues());
echo "|";
dump_traversable(new AggregateValues());
"#,
    );
    assert_eq!(out, "D0;D1;|D0;D1;");
}

/// Tests foreach with a function parameter typed as Iterator (interface). Verifies
/// dispatch correctly calls rewind/valid/current/key/next on the concrete Range
/// object passed at runtime and that key() result is used for $k.
#[test]
fn test_foreach_iterator_typed_parameter_dispatches_by_interface() {
    let out = compile_and_run(
        r#"<?php
class Range implements Iterator {
    private int $current;
    private int $end;
    public function __construct(int $start, int $end) {
        $this->current = $start;
        $this->end = $end;
    }
    public function rewind(): void {}
    public function valid(): bool { return $this->current < $this->end; }
    public function current(): int { return $this->current; }
    public function key(): int { return $this->current - 2; }
    public function next(): void { $this->current = $this->current + 1; }
}
function dump_values(Iterator $it): void {
    foreach ($it as $k => $v) {
        echo $k;
        echo "=";
        echo $v;
        echo " ";
    }
}
dump_values(new Range(2, 5));
"#,
    );
    assert_eq!(out, "0=2 1=3 2=4 ");
}

/// Tests that the iterator variable $it can be reused as the foreach value variable
/// ($it again). After the loop, the original iterator reference must remain valid.
#[test]
fn test_foreach_iterator_value_can_reuse_receiver_variable() {
    let out = compile_and_run(
        r#"<?php
class Range implements Iterator {
    private int $current;
    private int $end;
    public function __construct(int $start, int $end) {
        $this->current = $start;
        $this->end = $end;
    }
    public function rewind(): void {}
    public function valid(): bool { return $this->current < $this->end; }
    public function current(): int { return $this->current; }
    public function key(): int { return $this->current; }
    public function next(): void { $this->current = $this->current + 1; }
}
$it = new Range(0, 3);
foreach ($it as $it) {
    echo $it;
}
"#,
    );
    assert_eq!(out, "012");
}

/// Tests that when a function parameter typed as Iterator is consumed by foreach,
/// the parameter variable can be reused as the foreach value variable inside the loop.
#[test]
fn test_foreach_iterator_typed_parameter_can_reuse_receiver_variable() {
    let out = compile_and_run(
        r#"<?php
class Range implements Iterator {
    private int $current;
    private int $end;
    public function __construct(int $start, int $end) {
        $this->current = $start;
        $this->end = $end;
    }
    public function rewind(): void {}
    public function valid(): bool { return $this->current < $this->end; }
    public function current(): int { return $this->current; }
    public function key(): int { return $this->current; }
    public function next(): void { $this->current = $this->current + 1; }
}
function consume(Iterator $it): void {
    foreach ($it as $it) {
        echo $it;
    }
}
consume(new Range(0, 3));
"#,
    );
    assert_eq!(out, "012");
}

/// Tests that pre-existing $k and $v variables outside a foreach are preserved
/// unchanged after iterating over an empty iterator (valid() returns false immediately).
#[test]
fn test_empty_iterator_preserves_existing_key_and_value_variables() {
    let out = compile_and_run(
        r#"<?php
class EmptyIteratorImpl implements Iterator {
    public function rewind(): void {}
    public function valid(): bool { return false; }
    public function current(): int { return 1; }
    public function key(): int { return 2; }
    public function next(): void {}
}
$k = 'key';
$v = 'old';
foreach (new EmptyIteratorImpl() as $k => $v) {
}
echo $k;
echo ':';
echo $v;
"#,
    );
    assert_eq!(out, "key:old");
}

/// Tests that when the iterator variable is reused as the foreach value variable,
/// is_iterable() still returns true on the original iterator object after an empty
/// iteration (the iterator is not consumed by the empty loop).
#[test]
fn test_empty_iterator_preserves_receiver_variable_when_reused_as_value() {
    let out = compile_and_run(
        r#"<?php
class EmptyIteratorImpl implements Iterator {
    public function rewind(): void {}
    public function valid(): bool { return false; }
    public function current(): int { return 1; }
    public function key(): int { return 2; }
    public function next(): void {}
}
$it = new EmptyIteratorImpl();
foreach ($it as $it) {
}
echo is_iterable($it) ? 'iterable' : 'lost';
"#,
    );
    assert_eq!(out, "iterable");
}

/// Tests that fresh $k and $v variables declared in a function scope are initialized
/// to null after a foreach over an empty iterator (not left uninitialized).
#[test]
fn test_empty_iterator_initializes_fresh_function_loop_variables_as_null() {
    let out = compile_and_run(
        r#"<?php
class EmptyIteratorImpl implements Iterator {
    public function rewind(): void {}
    public function valid(): bool { return false; }
    public function current(): int { return 1; }
    public function key(): int { return 2; }
    public function next(): void {}
}
function probe(): void {
    foreach (new EmptyIteratorImpl() as $k => $v) {
    }
    echo is_null($k) ? 'null' : 'key';
    echo ':';
    echo is_null($v) ? 'null' : 'value';
}
probe();
"#,
    );
    assert_eq!(out, "null:null");
}

/// `foreach` over a property typed as another aggregate, read inside a class that itself declares
/// `getIterator()`: the synthesized `getIterator()` call carried the loop source's span, which the
/// checker had keyed to the source's own receiver (`$this`), so the call was refined to the
/// enclosing class and iterated ITS aggregate instead of the property's ("foreach() argument must
/// be of type array|object, null given", every Symfony form `submit()` / `createView()`).
#[test]
fn test_foreach_over_a_property_aggregate_inside_an_aggregate_class() {
    let out = compile_and_run(
        r#"<?php
final class Bag implements IteratorAggregate {
    private array $items = [];
    public function add(string $k, $v): void { $this->items[$k] = $v; }
    public function getIterator(): Iterator { return new ArrayIterator($this->items); }
}
final class Node implements IteratorAggregate {
    private Bag $children;
    public function __construct(private string $name) { $this->children = new Bag(); }
    public function add(Node $c): static { $this->children->add($c->name, $c); return $this; }
    public function getIterator(): Traversable { return $this->children; }
    public function names(): string {
        $o = [];
        foreach ($this->children as $name => $child) { $o[] = $name . "(" . $child->names() . ")"; }
        return implode(",", $o);
    }
}
$n = (new Node('r'))->add((new Node('b'))->add(new Node('c')))->add(new Node('a'));
echo $n->names(), "\n";
foreach ($n as $k => $v) { echo $k, "\n"; }
"#,
    );
    assert_eq!(out, "b(c()),a()\nb\na\n");
}

/// An invokable object (a property, a local, a temporary) is a callback of the array builtins:
/// `array_map($this->doubler, ...)`, `usort($a, new Cmp)`, `array_walk($a, $this->walker)` build
/// and call `__invoke`, and the temporaries they were handed are released.
#[test]
fn test_invokable_object_callbacks_of_the_array_builtins() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Doubler { public function __invoke($x) { return $x * 2; } }
class Even { public function __invoke($x) { return $x % 2 === 0; } }
class Cmp { public function __invoke($a, $b) { return $b <=> $a; } }
class Walk { public int $sum = 0; public function __invoke(&$v, $k) { $v = $v + 1; $this->sum += $v + $k; } }
class Holder {
    public function __construct(private Doubler $d, private Even $e, private Cmp $c, private Walk $w) {}
    public function map(): string { return implode(",", array_map($this->d, [1, 2, 3])); }
    public function mapKeys(): string { return implode(",", array_map($this->d, ['a' => 1, 'b' => 2])); }
    public function filter(): string { return implode(",", array_filter([1, 2, 3, 4], $this->e)); }
    public function sort(): string { $a = [3, 1, 2]; usort($a, $this->c); return implode(",", $a); }
    public function uasort(): string { $a = ['x' => 1, 'y' => 3]; uasort($a, $this->c); return implode(",", array_keys($a)); }
    public function walk(): string { $a = [1, 2]; array_walk($a, $this->w); return implode(",", $a) . ":" . $this->w->sum; }
    public function reduce(): string { return (string) array_reduce([1, 2, 3], $this->c, 0); }
    public function local(): string { $d = $this->d; return implode(",", array_map($d, [4, 5])); }
}
$h = new Holder(new Doubler, new Even, new Cmp, new Walk);
echo $h->map(), "|", $h->mapKeys(), "|", $h->filter(), "|", $h->sort(), "|", $h->uasort(), "|", $h->walk(), "|", $h->reduce(), "|", $h->local(), "\n";
echo implode(",", array_map(new Doubler, [7, 8])), "|", implode(",", array_filter([1, 2, 3, 4], new Even)), "\n";
$c = [5, 9, 7];
usort($c, new Cmp);
echo implode(",", $c), "\n";
"#,
    );
    assert_eq!(
        out.stdout,
        "2,4,6|2,4|2,4|3,2,1|y,x|2,3:6|1|8,10\n14,16|2,4\n9,7,5\n",
        "stderr: {}",
        out.stderr
    );
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected clean heap, got: {}",
        out.stderr
    );
}

/// A by-reference `foreach` over a Traversable compiles and throws when the loop starts, as php
/// does: `Error` for an Iterator, `Exception` for a plain generator, after the source expression
/// was evaluated. A function holding such a loop that never runs must still build and run.
#[test]
fn test_foreach_by_reference_over_a_traversable_throws_when_the_loop_starts() {
    let out = compile_and_run(
        r#"<?php
class Bag implements IteratorAggregate {
    public function getIterator(): Iterator { return new ArrayIterator([1, 2]); }
}
class It implements Iterator {
    private int $i = 0;
    public function current(): mixed { return $this->i; }
    public function key(): mixed { return $this->i; }
    public function next(): void { $this->i++; }
    public function rewind(): void { $this->i = 0; }
    public function valid(): bool { return $this->i < 2; }
}
function walk(Traversable $t, bool $run): string {
    $seen = "none";
    if ($run) {
        foreach ($t as $k => &$v) { $seen = "never"; $v = 1; }
    }
    return "skipped:" . $seen;
}
function gen(): Generator { yield 1; }
function aggregate(Bag $b, bool $run): string {
    if ($run) { foreach ($b as &$v) { return "ran"; } }
    return "not-run";
}
echo walk(new It, false), "|", aggregate(new Bag, false), "\n";
try { foreach (new It as &$v) { echo "never\n"; } } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { walk(new It, true); } catch (Error $e) { echo $e->getMessage(), "\n"; }
function source(): It { echo "source evaluated\n"; return new It; }
try { foreach (source() as $k => &$v) { echo "never\n"; } } catch (Error $e) { echo "after source: ", $e->getMessage(), "\n"; }
try { foreach (gen() as &$g) { echo "never\n"; } } catch (Exception $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
echo "end\n";
"#,
    );
    assert_eq!(
        out,
        "skipped:none|not-run\nError: An iterator cannot be used with foreach by reference\nAn iterator cannot be used with foreach by reference\nsource evaluated\nafter source: An iterator cannot be used with foreach by reference\nException: You can only iterate a generator by-reference if it declared that it yields by-reference\nend\n"
    );
}

/// php walks an `ArrayIterator`, a `RecursiveArrayIterator`, an `ArrayObject` and what an
/// aggregate hands out as one of them BY REFERENCE over their own storage (writing through to the
/// iterator's copy, to the `ArrayObject`, never to the array the iterator was built from), sees
/// appends made during the walk, and keeps the keys; every other Traversable throws when the loop
/// starts. Expected output is `php -n` 8.5's.
#[test]
fn test_foreach_by_reference_walks_array_iterators_and_array_objects_like_php() {
    let out = compile_and_run(
        r#"<?php
function t(string $name, callable $f) {
    try { echo $name, ": ", $f(), "\n"; } catch (Throwable $e) { echo $name, ": ", get_class($e), " ", $e->getMessage(), "\n"; }
}
t('ArrayIterator', function () { $a = [1, 2]; $it = new ArrayIterator($a); foreach ($it as $k => &$v) { $v = $v * 10; } unset($v); return json_encode($it->getArrayCopy()) . json_encode($a); });
t('RecursiveArrayIterator', function () { $it = new RecursiveArrayIterator([1, 2]); foreach ($it as &$v) { $v = $v + 1; } unset($v); return json_encode($it->getArrayCopy()); });
t('ArrayObject', function () { $o = new ArrayObject([1, 2]); foreach ($o as $k => &$v) { $v = $v * 10; } unset($v); return json_encode($o->getArrayCopy()); });
t('ArrayObjectObj', function () { $o = new ArrayObject(['a' => 1]); foreach ($o as &$v) { $v = 5; } unset($v); return json_encode($o->getArrayCopy()); });
class Bag implements IteratorAggregate { public array $items = [1, 2]; public function getIterator(): Iterator { return new ArrayIterator($this->items); } }
t('Aggregate->ArrayIterator', function () { $b = new Bag; foreach ($b as &$v) { $v = $v * 10; } unset($v); return json_encode($b->items); });
class Bag2 implements IteratorAggregate { public array $items = [1, 2]; public function getIterator(): Iterator { return new IteratorIterator(new ArrayIterator($this->items)); } }
t('Aggregate->IteratorIterator', function () { $b = new Bag2; foreach ($b as &$v) { $v = 1; } return "ran"; });
class Bag3 implements IteratorAggregate { public function getIterator(): Generator { yield 1; } }
t('Aggregate->Generator', function () { foreach (new Bag3 as &$v) { $v = 1; } return "ran"; });
class MyAI extends ArrayIterator {}
t('ArrayIterator subclass', function () { $it = new MyAI([1, 2]); foreach ($it as &$v) { $v = $v + 5; } unset($v); return json_encode($it->getArrayCopy()); });
t('SplFixedArray', function () { $f = SplFixedArray::fromArray([1, 2]); foreach ($f as &$v) { $v = 9; } return "ran"; });
t('SplDoublyLinkedList', function () { $l = new SplDoublyLinkedList; $l->push(1); foreach ($l as &$v) { } return "ran"; });
t('SplQueue', function () { $l = new SplQueue; $l->push(1); foreach ($l as &$v) { } return "ran"; });
t('SplStack', function () { $l = new SplStack; $l->push(1); foreach ($l as &$v) { } return "ran"; });
t('SplMinHeap', function () { $l = new SplMinHeap; $l->insert(1); foreach ($l as &$v) { } return "ran"; });
t('IteratorIterator', function () { $i = new IteratorIterator(new ArrayIterator([1])); foreach ($i as &$v) { } return "ran"; });
t('Generator', function () { $g = (function () { yield 1; })(); foreach ($g as &$v) { } return "ran"; });
t('ArrayObject iterator', function () { $o = new ArrayObject([1, 2]); $it = $o->getIterator(); foreach ($it as &$v) { $v = 7; } unset($v); return json_encode($o->getArrayCopy()); });
t('empty ArrayIterator', function () { $it = new ArrayIterator([]); foreach ($it as &$v) { echo "x"; } return "empty"; });
t('key by ref', function () { $it = new ArrayIterator(['a' => 1, 'b' => 2]); $o = []; foreach ($it as $k => &$v) { $o[] = $k; $v++; } unset($v); return implode(",", $o) . json_encode($it->getArrayCopy()); });
t('append during', function () { $it = new ArrayIterator([1]); $n = 0; foreach ($it as &$v) { if ($n++ < 2) { $it[] = 9; } } unset($v); return json_encode($it->getArrayCopy()); });
"#,
    );
    assert_eq!(
        out,
        r#"ArrayIterator: [10,20][1,2]
RecursiveArrayIterator: [2,3]
ArrayObject: [10,20]
ArrayObjectObj: {"a":5}
Aggregate->ArrayIterator: [1,2]
Aggregate->IteratorIterator: Aggregate->IteratorIterator: Error An iterator cannot be used with foreach by reference
Aggregate->Generator: Aggregate->Generator: Exception You can only iterate a generator by-reference if it declared that it yields by-reference
ArrayIterator subclass: [6,7]
SplFixedArray: SplFixedArray: Error An iterator cannot be used with foreach by reference
SplDoublyLinkedList: SplDoublyLinkedList: Error An iterator cannot be used with foreach by reference
SplQueue: SplQueue: Error An iterator cannot be used with foreach by reference
SplStack: SplStack: Error An iterator cannot be used with foreach by reference
SplMinHeap: SplMinHeap: Error An iterator cannot be used with foreach by reference
IteratorIterator: IteratorIterator: Error An iterator cannot be used with foreach by reference
Generator: Generator: Exception You can only iterate a generator by-reference if it declared that it yields by-reference
ArrayObject iterator: [7,7]
empty ArrayIterator: empty
key by ref: a,b{"a":2,"b":3}
append during: [1,9,9]
"#
    );
}

/// php 8.5 deprecates `SplObjectStorage::attach()`, `detach()` and `contains()` in favour of
/// `offsetSet()`, `offsetUnset()` and `offsetExists()` (the same implementations, silent), and the
/// internal callers (`addAll()`, `removeAll()`, `removeAllExcept()`, `[]`) raise nothing. The notice
/// carries the line of the call, also for a subclass instance. Expected output is `php -n` 8.5's.
#[test]
fn test_spl_object_storage_deprecates_attach_detach_and_contains_like_php_8_5() {
    let out = compile_and_run(
        r#"<?php
set_error_handler(function (int $no, string $str, string $file, int $line) { echo "[$no] $str @$line\n"; return true; });
$s = new SplObjectStorage;
$o = new stdClass;
$p = new stdClass;
$s->attach($o);
$s->attach($p, 'data');
var_dump($s->contains($o));
$s->detach($o);
var_dump(count($s));
$s[$o] = 1;
var_dump(isset($s[$o]), $s[$o]);
unset($s[$o]);
$other = new SplObjectStorage;
$other[$o] = 'x';
$s->addAll($other);
var_dump(count($s));
$s->removeAll($other);
var_dump(count($s));
$s->addAll($other);
$s->removeAllExcept($other);
var_dump(count($s));
class MyStore extends SplObjectStorage {}
$m = new MyStore;
$m->attach($o);
echo count($m), "\n";
echo "done\n";
"#,
    );
    assert_eq!(
        out,
        r#"[8192] Method SplObjectStorage::attach() is deprecated since 8.5, use method SplObjectStorage::offsetSet() instead @6
[8192] Method SplObjectStorage::attach() is deprecated since 8.5, use method SplObjectStorage::offsetSet() instead @7
[8192] Method SplObjectStorage::contains() is deprecated since 8.5, use method SplObjectStorage::offsetExists() instead @8
bool(true)
[8192] Method SplObjectStorage::detach() is deprecated since 8.5, use method SplObjectStorage::offsetUnset() instead @9
int(1)
bool(true)
int(1)
int(2)
int(1)
int(1)
[8192] Method SplObjectStorage::attach() is deprecated since 8.5, use method SplObjectStorage::offsetSet() instead @25
1
done
"#
    );
}

/// A by-reference walk of an `ArrayIterator` subclass that overloads `rewind()`, `valid()`,
/// `key()`, `current()` or `next()` throws `Error` (also for a subclass of such a subclass and for
/// an aggregate handing one out); overloading anything else, or nothing, still walks the storage.
/// Expected output is `php -n` 8.5's.
#[test]
fn test_foreach_by_reference_refuses_array_iterator_subclasses_that_overload_iteration() {
    let out = compile_and_run(
        r#"<?php
class K extends ArrayIterator { #[\ReturnTypeWillChange] public function key(): mixed { return parent::key(); } }
class N extends ArrayIterator { public function next(): void { parent::next(); } }
class V extends ArrayIterator { public function valid(): bool { return parent::valid(); } }
class R extends ArrayIterator { public function rewind(): void { parent::rewind(); } }
class C extends ArrayIterator { public function current(): mixed { return parent::current(); } }
class O extends ArrayIterator { public function offsetGet(mixed $k): mixed { return parent::offsetGet($k); } }
class RA extends RecursiveArrayIterator { public function current(): mixed { return parent::current(); } }
class RP extends RecursiveArrayIterator {}
class Plain extends ArrayIterator {}
class Child extends C {}
class Agg implements IteratorAggregate { public function getIterator(): Iterator { return new C([1, 2]); } }
function go(string $name, ArrayIterator $it) {
    try {
        foreach ($it as &$v) { $v = $v + 1; }
        unset($v);
        echo $name, ": ran ", json_encode($it->getArrayCopy()), "\n";
    } catch (Error $e) {
        echo $name, ": ", $e->getMessage(), "\n";
    }
}
go('K', new K([1, 2]));
go('N', new N([1, 2]));
go('V', new V([1, 2]));
go('R', new R([1, 2]));
go('C', new C([1, 2]));
go('O', new O([1, 2]));
go('RA', new RA([1, 2]));
go('RP', new RP([1, 2]));
go('Plain', new Plain([1, 2]));
go('Child', new Child([1, 2]));
try { foreach (new Agg as &$v) { echo "never\n"; } } catch (Error $e) { echo "Agg: ", $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(
        out,
        r#"K: An iterator cannot be used with foreach by reference
N: An iterator cannot be used with foreach by reference
V: An iterator cannot be used with foreach by reference
R: An iterator cannot be used with foreach by reference
C: An iterator cannot be used with foreach by reference
O: ran [2,3]
RA: An iterator cannot be used with foreach by reference
RP: ran [2,3]
Plain: ran [2,3]
Child: An iterator cannot be used with foreach by reference
Agg: An iterator cannot be used with foreach by reference
"#
    );
}

/// A loop whose guard names the class a variable holds on entry and whose body reassigns the
/// variable with another class (`$t = $b; while ($t instanceof Wrap) { $t = $t->inner(); }`): the
/// header and the code after the loop read the wider class, not the entry one. The loop used to
/// read the exit value as a boxed `mixed` from a raw object slot (a TypeError / null), and later a
/// folded `instanceof` kept it running. `while`, `for` and the unguarded shapes alike. Expected
/// output is `php -n` 8.5's.
#[test]
fn test_loop_carried_object_variable_widens_to_what_the_body_assigns() {
    let out = compile_and_run(
        r#"<?php
interface Wrap { public function inner(): object; }
class Leaf { }
class Box implements Wrap { public function __construct(private object $o) {} public function inner(): object { return $this->o; } }
function f1(Wrap $b) { $t = $b; $n = 0; while ($n < 2) { $t = $t instanceof Wrap ? $t->inner() : $t; $n++; } return get_class($t); }
function f2(Wrap $b) { $t = $b; $n = 0; while ($n < 1) { $t = $t->inner(); $n++; } return get_class($t); }
function f3(Wrap $b) { $t = $b; while ($t instanceof Wrap) { $t = $t->inner(); } return get_class($t); }
function f4(Wrap $b) { $t = $b; do { $t = $t->inner(); } while ($t instanceof Wrap); return get_class($t); }
function f5(Wrap $b) { $t = $b; for (;$t instanceof Wrap;) { $t = $t->inner(); } return get_class($t); }
$x = new Box(new Box(new Leaf));
foreach (['f1', 'f2', 'f3', 'f4', 'f5'] as $f) { try { echo $f, ":", $f($x), "\n"; } catch (Throwable $e) { echo $f, ": ", get_class($e), "\n"; } }
"#,
    );
    assert_eq!(
        out,
        r#"f1:Leaf
f2:Box
f3:Leaf
f4:Leaf
f5:Leaf
"#
    );
}

/// A local that two NAMED classes reach (one per branch) keeps dispatching its method calls on the
/// run-time class: only the generic `object` joins into raw object storage, so
/// `__ElephcReflectionParameter::make` (`ReflectionMethod` or `ReflectionFunction`) never calls
/// through a null method entry. Expected output is `php -n` 8.5's.
#[test]
fn test_local_reached_by_two_named_classes_dispatches_on_the_runtime_class() {
    let out = compile_and_run(
        r#"<?php
class A { public function who($x = 1) { return "A"; } }
class B { public function who($x = 1) { return "B"; } }
function pick($f) { if ($f) { $r = new A(); } else { $r = new B(); } return $r->who(); }
echo pick($argc > 0), pick($argc > 5), "\n";
$p = new ReflectionParameter(["A", "who"], 0);
echo $p->getName(), "\n";
"#,
    );
    assert_eq!(out, "AB\nx\n");
}

/// A by-reference walk of a variable whose static type does not say whether it holds an array or
/// an object (`mixed`, `iterable`, `array|ArrayObject`, a dynamic `new $class`) dispatches on the
/// value at run time: arrays and plain objects keep their ordinary by-reference walk, an
/// `ArrayObject` / `ArrayIterator` (and what an aggregate hands out as one) is walked over its
/// storage, anything else throws php's Error or generator Exception. Expected output is
/// `php -n` 8.5's.
#[test]
fn test_foreach_by_reference_over_a_mixed_variable_dispatches_on_the_value() {
    let out = compile_and_run(
        r#"<?php
class Plain extends ArrayIterator {}
class Over extends ArrayIterator { public function current(): mixed { return parent::current(); } }
class Bag implements IteratorAggregate {
    public function __construct(private array $items) {}
    public function getIterator(): Iterator { return new ArrayIterator($this->items); }
}
class Props { public $a = 1; public $b = 2; }
function bump(mixed $src): string {
    try {
        foreach ($src as $k => &$v) { $v = $v + 10; }
        unset($v);
    } catch (Throwable $e) {
        return get_class($e) . ": " . $e->getMessage();
    }
    if ($src instanceof ArrayObject || $src instanceof ArrayIterator) { return "walked " . json_encode($src->getArrayCopy()); }
    if (is_array($src)) { return "array " . json_encode($src); }
    if ($src instanceof Props) { return "props " . json_encode(get_object_vars($src)); }
    return "done " . get_class($src);
}
$list = [1, 2];
echo bump($list), "|", json_encode($list), "\n";
echo bump(['x' => 1]), "\n";
echo bump(new ArrayObject([1, 2])), "\n";
echo bump(new ArrayIterator(['a' => 1])), "\n";
echo bump(new Plain([5])), "\n";
echo bump(new Over([5])), "\n";
echo bump(new Bag([7])), "\n";
echo bump((function () { yield 1; })()), "\n";
function bumpVar(array|ArrayObject $src) { foreach ($src as &$v) { $v = $v * 2; } unset($v); return $src instanceof ArrayObject ? json_encode($src->getArrayCopy()) : json_encode($src); }
echo bumpVar([1, 2]), bumpVar(new ArrayObject([3, 4])), "\n";
$dyn = 'ArrayObject';
$o = new $dyn([1, 2, 3]);
foreach ($o as $k => &$ref) { $ref = $ref + $k; }
unset($ref);
echo json_encode($o->getArrayCopy()), "\n";
"#,
    );
    assert_eq!(
        out,
        r#"array [11,12]|[1,2]
array {"x":11}
walked [11,12]
walked {"a":11}
walked [15]
Error: An iterator cannot be used with foreach by reference
done Bag
Exception: You can only iterate a generator by-reference if it declared that it yields by-reference
[2,4][6,8]
[1,3,5]
"#
    );
}

/// Every synthesized member call (Iterator and IteratorAggregate loops, ArrayAccess, __toString,
/// __invoke, magic property access, Countable, JsonSerializable) reads the receiver class of the
/// PROPERTY it is applied to, inside a class that implements the same interface itself. The
/// span-keyed receiver refinement once re-typed such a receiver to the enclosing class.
#[test]
fn test_synthesized_member_calls_keep_the_property_receiver_class_inside_the_same_interface() {
    let out = compile_and_run(
        r#"<?php
class InIter implements Iterator {
    private int $i = 0;
    public function current(): mixed { return "in" . $this->i; }
    public function key(): mixed { return "k" . $this->i; }
    public function next(): void { $this->i++; }
    public function rewind(): void { $this->i = 0; }
    public function valid(): bool { return $this->i < 2; }
}
class OutIter implements Iterator {
    private int $i = 0;
    public function __construct(private InIter $inner) {}
    public function current(): mixed { return "OUT"; }
    public function key(): mixed { return "OK"; }
    public function next(): void { $this->i++; }
    public function rewind(): void { $this->i = 0; }
    public function valid(): bool { return $this->i < 1; }
    public function run(): string { $o = []; foreach ($this->inner as $k => $v) { $o[] = "$k=$v"; } return implode(",", $o); }
}
echo (new OutIter(new InIter))->run(), "\n";
class InArr implements ArrayAccess {
    private array $d = ['a' => 'inner-a'];
    public function offsetExists(mixed $o): bool { return isset($this->d[$o]); }
    public function offsetGet(mixed $o): mixed { return $this->d[$o] ?? 'inner-none'; }
    public function offsetSet(mixed $o, mixed $v): void { $this->d[$o] = $v; }
    public function offsetUnset(mixed $o): void { unset($this->d[$o]); }
}
class OutArr implements ArrayAccess {
    public function __construct(private InArr $inner) {}
    public function offsetExists(mixed $o): bool { return false; }
    public function offsetGet(mixed $o): mixed { return 'OUTER'; }
    public function offsetSet(mixed $o, mixed $v): void { }
    public function offsetUnset(mixed $o): void { }
    public function run(): string {
        $this->inner['b'] = 'set';
        unset($this->inner['zz']);
        return $this->inner['a'] . "|" . $this->inner['b'] . "|" . (isset($this->inner['a']) ? "isset" : "no") . "|" . ($this->inner['q'] ?? 'dflt');
    }
}
echo (new OutArr(new InArr))->run(), "\n";
class InStr { public function __toString(): string { return "inner-str"; } }
class OutStr {
    public function __construct(private InStr $inner) {}
    public function __toString(): string { return "OUTER"; }
    public function run(): string { return $this->inner . "|" . "x{$this->inner}y" . "|" . strval($this->inner) . "|" . (string) $this->inner; }
}
echo (new OutStr(new InStr))->run(), "\n";
class InInv { public function __invoke($a = 1) { return "inner-inv$a"; } }
class OutInv {
    public function __construct(private InInv $inner) {}
    public function __invoke($a = 1) { return "OUTER"; }
    public function run(): string { return ($this->inner)(7) . "|" . call_user_func($this->inner, 8); }
}
echo (new OutInv(new InInv))->run(), "\n";
class InMagic { private array $d = []; public function __get($n) { return "inner-get-$n"; } public function __set($n, $v) { $this->d[$n] = $v; echo "inner-set-$n;"; } public function __isset($n) { return true; } public function __unset($n) { echo "inner-unset-$n;"; } }
class OutMagic {
    public function __construct(private InMagic $inner) {}
    public function __get($n) { return "OUTER-get"; }
    public function __set($n, $v) { echo "OUTER-set;"; }
    public function __isset($n) { return false; }
    public function __unset($n) { echo "OUTER-unset;"; }
    public function run(): string { $this->inner->p = 1; unset($this->inner->q); return $this->inner->p . "|" . (isset($this->inner->z) ? "isset" : "no"); }
}
echo (new OutMagic(new InMagic))->run(), "\n";
class InCnt implements Countable { public function count(): int { return 3; } }
class OutCnt implements Countable {
    public function __construct(private InCnt $inner) {}
    public function count(): int { return 99; }
    public function run(): string { return count($this->inner) . "|" . $this->inner->count(); }
}
echo (new OutCnt(new InCnt))->run(), "\n";
class InAgg implements IteratorAggregate { public function getIterator(): Iterator { return new ArrayIterator(['x' => 1, 'y' => 2]); } }
class OutAgg implements IteratorAggregate {
    public function __construct(private InAgg $inner) {}
    public function getIterator(): Iterator { return new ArrayIterator(['OUT' => 0]); }
    public function run(): string { $o = []; foreach ($this->inner as $k => $v) { $o[] = "$k$v"; } return implode(",", $o) . "|" . implode(",", iterator_to_array($this->inner)) . "|" . iterator_count($this->inner); }
}
echo (new OutAgg(new InAgg))->run(), "\n";
class InJson implements JsonSerializable, Stringable { public function jsonSerialize(): mixed { return ['in' => 1]; } public function __toString(): string { return "in-s"; } }
class OutJson implements JsonSerializable, Stringable {
    public function __construct(private InJson $inner) {}
    public function jsonSerialize(): mixed { return ['OUT' => 1]; }
    public function __toString(): string { return "OUT-s"; }
    public function run(): string { return json_encode($this->inner) . "|" . json_encode([$this->inner]) . "|" . $this->inner; }
}
echo (new OutJson(new InJson))->run(), "\n";
"#,
    );
    assert_eq!(
        out,
        "k0=in0,k1=in1\ninner-a|set|isset|dflt\ninner-str|xinner-stry|inner-str|inner-str\ninner-inv7|inner-inv8\ninner-set-p;inner-unset-q;inner-get-p|isset\n3|3\nx1,y2|1,2|2\n{\"in\":1}|[{\"in\":1}]|in-s\n"
    );
}
