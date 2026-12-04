//! Purpose:
//! End-to-end tests for `ArrayObject`'s iterator class: the constructor's third argument,
//! `getIteratorClass()` / `setIteratorClass()`, and the iterator `getIterator()` and `foreach` use.
//!
//! Called from:
//! - `cargo test --test codegen_tests_oop` through the SPL test module.
//!
//! Key details:
//! - Expected output is copied from PHP 8.5. PHP allocates the iterator without running its
//!   constructor or `offsetSet()`, and dispatches the protocol methods to subclass overrides.
//! - The foreach test pins the general rule behind it: a statically typed object source still
//!   reaches the runtime class's overrides.

use crate::support::*;

/// Verifies the iterator class drives `getIterator()` and `foreach`, including subclass overrides.
#[test]
fn test_array_object_iterator_class_drives_get_iterator_and_foreach() {
    let out = compile_and_run(
        r#"<?php
class UpperIt extends ArrayIterator { public function current(): mixed { return strtoupper(parent::current()); } }
class KeyIt extends ArrayIterator {
    public function __construct(array $a = [], int $f = 0) { echo "ctor\n"; parent::__construct($a, $f); }
    public function key(): string|int|null { return "k" . parent::key(); }
    public function offsetSet(mixed $key, mixed $value): void { echo "offsetSet\n"; }
}
$o = new ArrayObject(["a", "b"], 0, UpperIt::class);
echo get_class($o->getIterator()), "\n";
foreach ($o as $v) { echo $v, "\n"; }
echo $o->getIteratorClass(), "\n";
$o->setIteratorClass(ArrayIterator::class);
echo get_class($o->getIterator()), "\n";
foreach ($o as $v) { echo $v, "\n"; }
$k = new ArrayObject(["x" => 1, "y" => 2], 0, KeyIt::class);
foreach ($k as $key => $v) { echo $key, "=", $v, "\n"; }
$it = $k->getIterator();
echo get_class($it), " ", count($it), "\n";
class Bag extends ArrayObject {}
$b = new Bag([7], iteratorClass: "KeyIt");
foreach ($b as $key => $v) { echo $key, "=", $v, "\n"; }
$c = clone $b;
echo $c->getIteratorClass(), "\n";
$d = new ArrayObject([1]);
echo $d->getIteratorClass(), "\n";
$d->setIteratorClass("\\arrayiterator");
echo $d->getIteratorClass(), "\n";
$d->setIteratorClass("recursivearrayiterator");
echo $d->getIteratorClass(), " ", get_class($d->getIterator()), "\n";
var_dump($d->setIteratorClass("UpperIt"));
"#,
    );
    assert_eq!(
        out,
        "UpperIt\nA\nB\nUpperIt\nArrayIterator\na\nb\nkx=1\nky=2\nKeyIt 2\nk0=7\nKeyIt\n\
         ArrayIterator\nArrayIterator\nRecursiveArrayIterator RecursiveArrayIterator\nNULL\n"
    );
}

/// Verifies PHP's TypeError for unrelated, unknown, and non-iterator class names, plus named args.
#[test]
fn test_array_object_iterator_class_rejects_non_array_iterator_names() {
    let out = compile_and_run(
        r#"<?php
class NotIt {}
class OkIt extends ArrayIterator {}
foreach (["NotIt", "Nope", "ArrayObject", "Iterator"] as $c) {
    try { new ArrayObject([], 0, $c); } catch (TypeError $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
    $o = new ArrayObject([1]);
    try { $o->setIteratorClass($c); } catch (TypeError $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
    echo $o->getIteratorClass(), "\n";
}
$o = new ArrayObject([1, 2], iteratorClass: OkIt::class);
echo $o->getIteratorClass(), " ", get_class($o->getIterator()), "\n";
$o->setIteratorClass(iteratorClass: "\\ArrayIterator");
echo $o->getIteratorClass(), "\n";
$o2 = new ArrayObject(["a" => 1], flags: 0, iteratorClass: "OkIt");
foreach ($o2 as $k => $v) { echo $k, "=", $v, "\n"; }
"#,
    );
    let mut expected = String::new();
    for class in ["NotIt", "Nope", "ArrayObject", "Iterator"] {
        expected.push_str(&format!(
            "TypeError: ArrayObject::__construct(): Argument #3 ($iteratorClass) must be a class name derived from ArrayIterator, {class} given\n\
             TypeError: ArrayObject::setIteratorClass(): Argument #1 ($iteratorClass) must be a class name derived from ArrayIterator, {class} given\n\
             ArrayIterator\n"
        ));
    }
    expected.push_str("OkIt OkIt\nArrayIterator\na=1\n");
    assert_eq!(out, expected);
}

/// Verifies an uncaught constructor rejection reports PHP's fatal TypeError.
#[test]
fn test_array_object_iterator_class_uncaught_type_error() {
    let err = compile_and_run_expect_failure(
        "<?php\nnew ArrayObject([], 0, \"stdClass\");\n",
    );
    assert!(
        err.contains(
            "Fatal error: Uncaught TypeError: ArrayObject::__construct(): Argument #3 ($iteratorClass) \
             must be a class name derived from ArrayIterator, stdClass given"
        ),
        "{err}"
    );
}

/// Verifies custom iterator allocation, rejection, and foreach stay heap-clean over a loop.
#[test]
fn test_array_object_iterator_class_is_heap_clean() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class UpperIt extends ArrayIterator {
    public function current(): mixed { return strtoupper(parent::current()); }
    public function key(): string|int|null { return "k" . parent::key(); }
}
$n = 0;
for ($i = 0; $i < 30 + ($argc > 5 ? 1 : 0); $i++) {
    $o = new ArrayObject(["a" . $i, "b"], 0, UpperIt::class);
    foreach ($o as $k => $v) { $n += strlen($k . $v); }
    $it = $o->getIterator();
    $n += count($it);
    $o->setIteratorClass("ArrayIterator");
    foreach ($o as $v) { $n += strlen($v); }
    try { $o->setIteratorClass("stdClass"); } catch (TypeError $e) { $n += 1; }
    try { new ArrayObject([], 0, "Missing" . $i); } catch (TypeError $e) { $n += 1; }
    $n += strlen($o->getIteratorClass());
}
echo $n, "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "850\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies foreach over a statically typed object dispatches protocol calls to overrides.
///
/// The iterator protocol used to call the static class's implementation directly, so a
/// `LoudWalk` passed as `Walk`, or a `ShoutIt` passed as `ArrayIterator`, iterated with the
/// parent's `current()`.
#[test]
fn test_foreach_over_typed_object_dispatches_protocol_overrides() {
    let out = compile_and_run(
        r#"<?php
class Walk implements Iterator {
    protected int $i = 0;
    public function current(): mixed { return "a" . $this->i; }
    public function key(): mixed { return $this->i; }
    public function next(): void { $this->i++; }
    public function rewind(): void { $this->i = 0; }
    public function valid(): bool { return $this->i < 2; }
}
class LoudWalk extends Walk { public function current(): mixed { return "B" . $this->i; } }
function walk(Walk $w) { foreach ($w as $k => $v) { echo $k, "=", $v, "\n"; } }
walk(new LoudWalk());
class Pack implements IteratorAggregate { public function getIterator(): Walk { return new LoudWalk(); } }
foreach (new Pack() as $v) { echo $v, "\n"; }
class ShoutIt extends ArrayIterator { public function current(): mixed { return strtoupper(parent::current()); } }
function shout(ArrayIterator $it) { foreach ($it as $v) { echo $v, "\n"; } }
shout(new ShoutIt(["q"]));
"#,
    );
    assert_eq!(out, "0=B0\n1=B1\nB0\nB1\nQ\n");
}

/// Verifies the iterator class is hidden internal state, not a PHP-visible property or method.
///
/// `==`, dumps and `get_object_vars()` ignore it and the storage loader is invisible (a user
/// subclass may declare a method of the same name), while `serialize()` still round-trips it.
/// An abstract subclass is allocated without its constructor, as PHP does, and lowercase class
/// names report the declared spelling.
#[test]
fn test_array_object_iterator_class_is_hidden_state() {
    let out = compile_and_run(
        r#"<?php
class PlainIt extends ArrayIterator {}
$a = new ArrayObject([1, 2]);
$b = new ArrayObject([1, 2], 0, PlainIt::class);
var_dump($a == $b, count(get_object_vars($b)));
ob_start(); var_dump($b); print_r($b); var_export($b); $dump = ob_get_clean();
var_dump(str_contains($dump, "PlainIt"), str_contains($dump, "terator"));
$it = $b->getIterator();
var_dump(method_exists($it, "__elephc_load_storage"), is_callable([$it, "__elephc_load_storage"]));
var_dump(in_array("__elephc_load_storage", get_class_methods($it), true));
$u = unserialize(serialize($b));
echo get_class($u), " ", $u->getIteratorClass(), " ", get_class($u->getIterator()), "\n";
class OwnLoader extends ArrayIterator {
    public function __elephc_load_storage(string $tag): string { return "own " . $tag; }
}
$o = new ArrayObject(["x" => 1], 0, OwnLoader::class);
foreach ($o as $k => $v) { echo $k, "=", $v, "\n"; }
$own = $o->getIterator();
if ($own instanceof OwnLoader) { echo $own->__elephc_load_storage("call"), "\n"; }
abstract class AbstractIt extends ArrayIterator {
    public function current(): mixed { return "abs" . parent::current(); }
}
$abs = new ArrayObject([1, 2], 0, AbstractIt::class);
foreach ($abs as $v) { echo $v, "\n"; }
echo get_class($abs->getIterator()), "\n";
$c = new ArrayObject([1], 0, "plainit");
echo $c->getIteratorClass(), "\n";
$c->setIteratorClass("\\abstractit");
echo $c->getIteratorClass(), "\n";
$c->setIteratorClass("arrayiterator");
echo $c->getIteratorClass(), "\n";
"#,
    );
    assert_eq!(
        out,
        "bool(true)\n\
         int(0)\n\
         bool(false)\n\
         bool(false)\n\
         bool(false)\n\
         bool(false)\n\
         bool(false)\n\
         ArrayObject PlainIt PlainIt\n\
         x=1\n\
         own call\n\
         abs1\n\
         abs2\n\
         AbstractIt\n\
         PlainIt\n\
         AbstractIt\n\
         ArrayIterator\n"
    );
}

/// Verifies `unserialize()` re-validates the restored iterator class with PHP's messages.
///
/// The payload is the program's own `serialize()` output with the class name edited, so the
/// same fixture drives PHP's and elephc's wire formats. An abstract `ArrayIterator` subclass
/// is accepted, as in PHP; classes, interfaces and enums outside the family are refused before
/// any iterator is allocated.
#[test]
fn test_array_object_unserialize_validates_iterator_class() {
    let out = compile_and_run(
        r#"<?php
class MyIt extends ArrayIterator {}
abstract class AbsIt extends ArrayIterator { public function current(): mixed { return "abs" . parent::current(); } }
interface Ifc {}
enum En { case A; }
class Bag extends ArrayObject {}
$payload = serialize(new ArrayObject([1], 0, "MyIt"));
$names = ["MyIt", "stdClass", "NoSuch", "AbsIt", "Ifc", "En", "Traversable", "myit", "\\MyIt", "",
    "ArrayIterator", "RecursiveArrayIterator"];
foreach ($names as $class) {
    $edited = str_replace('s:4:"MyIt"', 's:' . strlen($class) . ':"' . $class . '"', $payload);
    try {
        $o = unserialize($edited);
        echo $class, ": ", $o->getIteratorClass(), " ";
        foreach ($o as $k => $v) { echo $k, "=", $v, " "; }
        echo get_class($o->getIterator()), "\n";
    } catch (UnexpectedValueException $e) {
        echo $class, ": ", $e->getMessage(), "\n";
    }
}
$bag = unserialize(serialize(new Bag([2, 3], 0, "AbsIt")));
echo get_class($bag), " ", $bag->getIteratorClass(), "\n";
foreach ($bag as $v) { echo $v, "\n"; }
"#,
    );
    assert_eq!(
        out,
        "MyIt: MyIt 0=1 MyIt\n\
         stdClass: Cannot deserialize ArrayObject with iterator class 'stdClass'; this class does not implement the Iterator interface\n\
         NoSuch: Cannot deserialize ArrayObject with iterator class 'NoSuch'; no such class exists\n\
         AbsIt: AbsIt 0=abs1 AbsIt\n\
         Ifc: Cannot deserialize ArrayObject with iterator class 'Ifc'; this class does not implement the Iterator interface\n\
         En: Cannot deserialize ArrayObject with iterator class 'En'; this class does not implement the Iterator interface\n\
         Traversable: Cannot deserialize ArrayObject with iterator class 'Traversable'; this class does not implement the Iterator interface\n\
         myit: MyIt 0=1 MyIt\n\
         \\MyIt: MyIt 0=1 MyIt\n\
         : Cannot deserialize ArrayObject with iterator class ''; no such class exists\n\
         ArrayIterator: ArrayIterator 0=1 ArrayIterator\n\
         RecursiveArrayIterator: RecursiveArrayIterator 0=1 RecursiveArrayIterator\n\
         Bag AbsIt\n\
         abs2\n\
         abs3\n"
    );
}

/// Verifies eval() code gets the same restore-time refusal.
#[test]
fn test_eval_array_object_unserialize_validates_iterator_class() {
    let out = compile_and_run(
        r#"<?php
class MyIt extends ArrayIterator {}
$payload = str_replace('s:4:"MyIt"', 's:8:"stdClass"', serialize(new ArrayObject([1], 0, "MyIt")));
echo eval('try { unserialize($payload); return "accepted"; } catch (UnexpectedValueException $e) { return $e->getMessage(); }'), "\n";
"#,
    );
    assert_eq!(out, "Cannot deserialize ArrayObject with iterator class 'stdClass'; this class does not implement the Iterator interface\n");
}

/// Verifies forged restore state never reaches the iterator allocator.
///
/// A subclass `__wakeup()` that skips the restore check still meets the allocation-time check,
/// and a forged spelling flag is reset. PHP 8.5 accepts an `Iterator` that is not an
/// `ArrayIterator` here and then crashes when it is used, so elephc refuses it on restore.
#[test]
fn test_array_object_unserialize_guards_forged_iterator_state() {
    let out = compile_and_run(
        r#"<?php
class MyIt extends ArrayIterator {}
class Walk implements Iterator {
    public function current(): mixed { return 1; } public function key(): mixed { return 0; }
    public function next(): void {} public function rewind(): void {} public function valid(): bool { return false; }
}
class Bag extends ArrayObject {
    public $note = "";
    public function __wakeup() { $this->note = "woke"; }
}
var_dump(method_exists("ArrayObject", "__wakeup"), method_exists(new ArrayObject([]), "__wakeup"));
$payload = serialize(new Bag([1], 0, "MyIt"));
$bag = unserialize(str_replace('s:4:"MyIt"', 's:8:"stdClass"', $payload));
echo $bag->note, " ", $bag->getIteratorClass(), "\n";
try { foreach ($bag as $v) { echo $v, "\n"; } } catch (UnexpectedValueException $e) { echo $e->getMessage(), "\n"; }
$plain = serialize(new ArrayObject([1], 0, "MyIt"));
try { unserialize(str_replace('s:4:"MyIt"', 's:4:"Walk"', $plain)); } catch (UnexpectedValueException $e) { echo $e->getMessage(), "\n"; }
$flag = "s:46:\"\0ArrayObject\0__elephc_iterator_class_canonical\";b:1;";
$forged = str_replace('"ArrayObject":4:{', '"ArrayObject":5:{', $plain);
$forged = str_replace('s:4:"MyIt";', 's:4:"myit";' . $flag, $forged);
$f = unserialize($forged);
echo $f->getIteratorClass(), "\n";
"#,
    );
    assert_eq!(
        out,
        "bool(false)\n\
         bool(false)\n\
         woke stdClass\n\
         Cannot deserialize ArrayObject with iterator class 'stdClass'; this class does not implement the Iterator interface\n\
         Cannot deserialize ArrayObject with iterator class 'Walk'; this class is not derived from ArrayIterator\n\
         MyIt\n"
    );
}

/// Verifies eval() code sees the same constructor, accessor, iteration, and TypeError surface.
#[test]
fn test_eval_array_object_iterator_class() {
    let out = compile_and_run(
        r#"<?php
class AotUpperIt extends ArrayIterator { public function current(): mixed { return strtoupper(parent::current()); } }
echo eval('$o = new ArrayObject(["a", "b"], 0, AotUpperIt::class);
$out = get_class($o->getIterator()) . "|";
foreach ($o as $k => $v) { $out .= $k . "=" . $v . ","; }
$out .= $o->getIteratorClass() . "|";
$o->setIteratorClass("ArrayIterator");
$out .= get_class($o->getIterator()) . "|";
try { new ArrayObject([], 0, "stdClass"); } catch (TypeError $e) { $out .= $e->getMessage() . "|"; }
try { $o->setIteratorClass("NoSuchIt"); } catch (TypeError $e) { $out .= $e->getMessage() . "|"; }
$n = new ArrayObject([1], iteratorClass: "AotUpperIt");
return $out . $n->getIteratorClass();'), "\n";
"#,
    );
    assert_eq!(
        out,
        "AotUpperIt|0=A,1=B,AotUpperIt|ArrayIterator|ArrayObject::__construct(): Argument #3 \
         ($iteratorClass) must be a class name derived from ArrayIterator, stdClass given|\
         ArrayObject::setIteratorClass(): Argument #1 ($iteratorClass) must be a class name \
         derived from ArrayIterator, NoSuchIt given|AotUpperIt\n"
    );
}
