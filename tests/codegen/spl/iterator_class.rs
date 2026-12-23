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

/// Verifies the restore check runs for every `ArrayObject` subclass.
///
/// PHP validates the iterator class in `ArrayObject::__unserialize()`, which a subclass cannot
/// skip: a public, private, typed or untyped subclass `__wakeup()` neither replaces the check
/// nor appears on `ArrayObject` itself. A forged spelling flag is reset. PHP 8.5 accepts an
/// `Iterator` that is not an `ArrayIterator` here and then crashes when it is used, so elephc
/// refuses it on restore.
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
class Quiet extends ArrayObject { private function __wakeup(): void {} }
var_dump(method_exists("ArrayObject", "__wakeup"), method_exists(new ArrayObject([]), "__wakeup"));
var_dump(is_callable([new ArrayObject([]), "__wakeup"]));
$payload = serialize(new Bag([1], 0, "MyIt"));
$bag = unserialize($payload);
echo get_class($bag), " ", $bag->getIteratorClass(), "\n";
foreach ($bag as $k => $v) { echo $k, "=", $v, "\n"; }
foreach (["stdClass", "Walk"] as $class) {
    try {
        unserialize(str_replace('s:4:"MyIt"', 's:' . strlen($class) . ':"' . $class . '"', $payload));
        echo "accepted\n";
    } catch (UnexpectedValueException $e) { echo $e->getMessage(), "\n"; }
}
$quiet = unserialize(serialize(new Quiet([2], 0, "MyIt")));
echo get_class($quiet), " ", $quiet->getIteratorClass(), " ", count($quiet), "\n";
try { unserialize(str_replace('s:4:"MyIt"', 's:6:"NoSuch"', serialize(new Quiet([2], 0, "MyIt")))); }
catch (UnexpectedValueException $e) { echo $e->getMessage(), "\n"; }
$plain = serialize(new ArrayObject([1], 0, "MyIt"));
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
         bool(false)\n\
         Bag MyIt\n\
         0=1\n\
         Cannot deserialize ArrayObject with iterator class 'stdClass'; this class does not implement the Iterator interface\n\
         Cannot deserialize ArrayObject with iterator class 'Walk'; this class is not derived from ArrayIterator\n\
         Quiet MyIt 1\n\
         Cannot deserialize ArrayObject with iterator class 'NoSuch'; no such class exists\n\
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

/// Verifies `getIterator()` dispatches methods only the configured iterator class declares.
///
/// `getIterator()` is declared `Iterator`, as in PHP. When no class overrides it, the checker
/// knows it returns an `ArrayIterator`, so `->label()` resolves through `ArrayIterator`'s
/// descendants and dispatches on the runtime class, and a class without the method raises
/// PHP's `Error`. The allocator behind it stays invisible to PHP code.
#[test]
fn test_array_object_get_iterator_dispatches_iterator_class_methods() {
    let out = compile_and_run(
        r#"<?php
class MyIt extends ArrayIterator { public function label(): string { return "L" . $this->count(); } }
class Plain extends ArrayIterator {}
$o = new ArrayObject([1, 2], 0, MyIt::class);
echo $o->getIterator()->label(), "\n";
foreach ($o->getIterator() as $k => $v) { echo $k, "=", $v, "\n"; }
$p = new ArrayObject([1, 2, 3]);
try { echo $p->getIterator()->label(), "\n"; } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
$q = new ArrayObject([1], 0, Plain::class);
try { echo $q->getIterator()->label(), "\n"; } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
$r = new RecursiveIteratorIterator(new RecursiveArrayIterator([1, [2, 3]]));
foreach ($r as $v) { echo $v, " "; }
echo "\n";
var_dump(function_exists("__elephc_array_iterator_allocate"), is_callable("__elephc_array_iterator_allocate"));
$f = "__elephc_array_iterator_allocate";
var_dump(is_callable($f));
$a = new ArrayObject([7, 8, 9]);
echo $a->getIterator()->offsetGet(1), " ", $a->getIterator()->count(), "\n";
"#,
    );
    assert_eq!(
        out,
        r#"L2
0=1
1=2
Error: Call to undefined method ArrayIterator::label()
Error: Call to undefined method Plain::label()
1 2 3 
bool(false)
bool(false)
bool(false)
8 3
"#
    );
}

/// Verifies a subclass may override `getIterator()` with PHP's `Iterator` return type.
///
/// Through an `ArrayObject` parameter, the override's iterator (not an `ArrayIterator`) and
/// the built-in one are both iterated on their runtime class.
#[test]
fn test_array_object_get_iterator_override_returns_any_iterator() {
    let out = compile_and_run(
        r#"<?php
class Walk implements Iterator {
    private int $i = 0;
    public function current(): mixed { return "w" . $this->i; } public function key(): mixed { return $this->i; }
    public function next(): void { $this->i++; } public function rewind(): void { $this->i = 0; } public function valid(): bool { return $this->i < 2; }
}
class Bag extends ArrayObject { public function getIterator(): Iterator { return new Walk(); } }
function it(ArrayObject $o) { $it = $o->getIterator(); foreach ($it as $k => $v) { echo $k, "=", $v, " "; } echo get_class($it), "\n"; }
it(new ArrayObject([5, 6])); it(new Bag([1]));
$a = new ArrayObject([7, 8, 9]);
"#,
    );
    assert_eq!(
        out,
        r#"0=5 1=6 ArrayIterator
0=w0 1=w1 Walk
"#
    );
}

/// Verifies dispatching on a configured iterator, and the undefined-method `Error`, stay heap-clean.
#[test]
fn test_array_object_get_iterator_dispatch_is_heap_clean() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class MyIt extends ArrayIterator { public function label(): string { return str_repeat("L", $this->count()); } }
$n = 0;
for ($i = 0; $i < 50 + ($argc > 5 ? 1 : 0); $i++) {
    $o = new ArrayObject([$i, "b"], 0, MyIt::class);
    $n += strlen($o->getIterator()->label());
    try { (new ArrayObject([1]))->getIterator()->label(); } catch (Error $e) { $n += 1; }
}
echo $n, "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "150\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies `count()` decides countability from the runtime class.
///
/// `getIterator()` is declared `Iterator`, which is not `Countable`, yet its `ArrayIterator`
/// result is. An interface, `object` or extensible-class receiver takes the runtime check, and
/// the TypeError names the runtime class; a final class keeps the static verdict.
#[test]
fn test_count_checks_the_runtime_class_of_an_interface_typed_object() {
    let out = compile_and_run(
        r#"<?php
class KeyIt extends ArrayIterator {}
class Walk implements Iterator {
    public function current(): mixed { return 1; } public function key(): mixed { return 0; }
    public function next(): void {} public function rewind(): void {} public function valid(): bool { return false; }
}
class P {} class C extends P {}
final class F {}
function c(Iterator $it) { try { return count($it); } catch (TypeError $e) { return $e->getMessage(); } }
function p(P $p) { try { return count($p); } catch (TypeError $e) { return $e->getMessage(); } }
$k = new ArrayObject(["x" => 1, "y" => 2], 0, KeyIt::class);
echo count($k->getIterator()), "\n";
echo c(new ArrayIterator([1, 2, 3])), "\n";
echo c(new Walk), "\n";
echo p(new C), "\n";
try { count(new F); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
function o(object $o) { try { return count($o); } catch (TypeError $e) { return $e->getMessage(); } }
echo o(new ArrayObject([1])), " ", o(new F), "\n";
"#,
    );
    assert_eq!(
        out,
        r#"2
3
count(): Argument #1 ($value) must be of type Countable|array, Walk given
count(): Argument #1 ($value) must be of type Countable|array, C given
count(): Argument #1 ($value) must be of type Countable|array, F given
1 count(): Argument #1 ($value) must be of type Countable|array, F given
"#
    );
}

/// Verifies the boxed runtime `count()` path releases borrowed and temporary receivers.
#[test]
fn test_count_of_an_interface_typed_object_is_heap_clean() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class KeyIt extends ArrayIterator {}
function c(Iterator $it) { try { return count($it); } catch (TypeError $e) { return 100; } }
class Walk implements Iterator {
    public function current(): mixed { return 1; } public function key(): mixed { return 0; }
    public function next(): void {} public function rewind(): void {} public function valid(): bool { return false; }
}
$n = 0;
for ($i = 0; $i < 60 + ($argc > 5 ? 1 : 0); $i++) {
    $k = new ArrayObject([$i, "b"], 0, KeyIt::class);
    $n += count($k->getIterator()) + c(new ArrayIterator([1, 2, 3])) + c(new Walk);
    $it = $k->getIterator();
    $n += count($it);
}
echo $n, "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "6420\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Returns how many interface-table scans the compiled body of user function `name` emits.
fn interface_scans_in_function(source: &str, name: &str) -> usize {
    let dir = make_cli_test_dir("elephc_array_object_foreach_dispatch");
    let (user_asm, _, _) = compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    let _ = fs::remove_dir_all(&dir);
    let header = format!("fn_{name}:");
    let mut lines = user_asm.lines().map(str::trim);
    assert!(
        lines.by_ref().any(|line| line.trim_start_matches('_') == header),
        "missing {header} in the user assembly"
    );
    lines
        .take_while(|line| !(line.ends_with(':') && !line.starts_with('L') && !line.starts_with(".L")))
        .filter(|line| line.ends_with(':') && line.contains("interface_dispatch_scan"))
        .count()
}

/// Verifies foreach over an `ArrayObject` keeps the direct `ArrayIterator` protocol calls while
/// no class at or below the static type overrides `getIterator()`, and falls back to `Iterator`
/// interface dispatch once one does.
///
/// PHP declares `ArrayObject::getIterator(): Iterator`, but the built-in body only returns the
/// configured `ArrayIterator`-family iterator, so the loop calls `rewind`/`valid`/`current`/
/// `next` through `ArrayIterator`'s vtable. An override may return any iterator, so it needs the
/// interface scan; the override program also checks that both paths run like PHP 8.5.
#[test]
fn test_array_object_foreach_uses_array_iterator_calls_without_override() {
    let base = "<?php\n\
        function sum(ArrayObject $a): int { $s = 0; foreach ($a as $v) { $s += $v; } return $s; }\n\
        echo sum(new ArrayObject([1, 2, 3])), \"\\n\";\n";
    assert_eq!(interface_scans_in_function(base, "sum"), 0, "no override: direct ArrayIterator calls");
    let subclass = format!(
        "{base}class MyIt extends ArrayIterator {{ public function current(): mixed {{ return parent::current() * 10; }} }}\n\
         class Bag extends ArrayObject {{}}\n\
         echo sum(new Bag([4, 5], 0, MyIt::class)), \"\\n\";\n"
    );
    assert_eq!(interface_scans_in_function(&subclass, "sum"), 0, "a non-overriding subclass keeps the fast path");
    assert_eq!(compile_and_run(&subclass), "6\n90\n");
    let overridden = format!(
        "{base}class Over extends ArrayObject {{ public function getIterator(): Iterator {{ return new EmptyIterator(); }} }}\n\
         echo sum(new Over([4, 5])), \"\\n\";\n"
    );
    assert!(interface_scans_in_function(&overridden, "sum") > 0, "an override needs Iterator dispatch");
    let covariant = format!(
        "{base}class Cov extends ArrayObject {{ public function getIterator(): ArrayIterator {{ return new ArrayIterator([9]); }} }}\n\
         echo sum(new Cov([4, 5])), \"\\n\";\n"
    );
    assert_eq!(
        interface_scans_in_function(&covariant, "sum"),
        0,
        "an override declared ArrayIterator keeps the direct calls"
    );
    assert_eq!(compile_and_run(&covariant), "6\n9\n");
    assert_eq!(compile_and_run(&overridden), "6\n0\n");
}

/// Program shared by the covariant-override tests: an override declared `ArrayIterator` (or
/// a subclass), reached through `ArrayObject`, `?ArrayObject` and the overriding class.
const COVARIANT_GET_ITERATOR: &str = r#"<?php
class MyIt extends ArrayIterator { function label(): string { return "my"; } }
class A extends ArrayObject { function getIterator(): MyIt { echo "A::gi\n"; return new MyIt([4, 5]); } }
class B extends A {}
class C extends ArrayObject { function getIterator(): ArrayIterator { return new ArrayIterator([7, 8, 9]); } }
function g(ArrayObject $o): ArrayIterator { return $o->getIterator(); }
function h(ArrayObject $o) { foreach ($o as $k => $v) echo "$k=$v "; echo "\n"; return $o->getIterator()->count(); }
function n(?ArrayObject $a) { return $a?->getIterator()->label(); }
function e(?A $a) { return $a?->getIterator()->label(); }
for ($i = 0; $i < 3 + ($argc > 5 ? 1 : 0); $i++) {
    echo g(new C([1]))->count(), "\n";
    echo h(new B([1])), " ", h(new C([1])), " ", h(new ArrayObject([1, 2], 0, MyIt::class)), "\n";
    echo n(new ArrayObject([1], 0, MyIt::class)), " ", e(new B([9])), "\n";
    var_dump(n(null));
    try { n(new ArrayObject([1])); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
}
"#;

/// Verifies an override declared to return an `ArrayIterator`-family class keeps
/// `getIterator()` typed `ArrayIterator`, as before `ArrayObject::getIterator()` was declared
/// `Iterator`, and that foreach still calls the override. Nullable and nullsafe receivers
/// follow the same rule. Expected output is copied from PHP 8.5.
#[test]
fn test_array_object_covariant_get_iterator_override_keeps_array_iterator() {
    // `echo a, b` evaluates and prints each operand in turn, so a later call's output lands
    // after the earlier operands.
    let expected_round = "3\n\
A::gi\n0=4 1=5 \nA::gi\n2 0=7 1=8 2=9 \n3 0=1 1=2 \n2\n\
my A::gi\nmy\n\
NULL\n\
Error: Call to undefined method ArrayIterator::label()\n";
    assert_eq!(compile_and_run(COVARIANT_GET_ITERATOR), expected_round.repeat(3));
}

/// Verifies the covariant-override program releases every iterator it builds.
#[test]
fn test_array_object_covariant_get_iterator_override_is_heap_clean() {
    let out = compile_and_run_with_heap_debug(COVARIANT_GET_ITERATOR);
    assert!(out.success, "program failed: {}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Program shared by the `count($object, $mode)` tests. php-src validates `$mode`, then ignores
/// it for a Countable object, whatever the receiver's static type.
const COUNT_OBJECT_WITH_MODE: &str = r#"<?php
class Bx { }
class Cx extends Bx implements Countable { function count(): int { return 4; } }
function k(Iterator $i) { return count($i, COUNT_RECURSIVE); }
function m(Bx $b, int $mode) { return count($b, $mode); }
function q(?ArrayObject $a) { return count($a, 1); }
$t = 0;
for ($i = 0; $i < 20 + ($argc > 5 ? 1 : 0); $i++) {
    $t += k(new ArrayIterator([1, [2, 3]])) + m(new Cx(), 1) + count(new ArrayIterator([1, 2]), COUNT_RECURSIVE)
        + count(new Cx(), 1) + q(new ArrayObject([1, 2, 3]));
    try { m(new Bx(), 1); } catch (TypeError $e) { $t += 1000; }
    try { m(new Cx(), 5); } catch (ValueError $e) { $t += 10000; }
    try { count(new ArrayIterator([1]), 7); } catch (ValueError $e) { $t += 100000; }
    try { q(null); } catch (TypeError $e) { $t += 1000000; }
}
echo $t, "\n";
try { m(new Bx(), 1); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { m(new Cx(), 5); } catch (ValueError $e) { echo $e->getMessage(), "\n"; }
try { q(null); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#;

/// Verifies `count()` accepts an explicit `$mode` on object receivers, whether the static type
/// is final (`ArrayIterator`), an interface, a non-final class or nullable. Expected output is
/// copied from PHP 8.5.
#[test]
fn test_count_with_mode_on_object_receivers() {
    assert_eq!(
        compile_and_run(COUNT_OBJECT_WITH_MODE),
        "22220300\n\
count(): Argument #1 ($value) must be of type Countable|array, Bx given\n\
count(): Argument #2 ($mode) must be either COUNT_NORMAL or COUNT_RECURSIVE\n\
count(): Argument #1 ($value) must be of type Countable|array, null given\n"
    );
}

/// Verifies `count($object, $mode)` releases the boxed receivers on every path.
#[test]
fn test_count_with_mode_on_object_receivers_is_heap_clean() {
    let out = compile_and_run_with_heap_debug(COUNT_OBJECT_WITH_MODE);
    assert!(out.success, "program failed: {}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies a fully nullsafe chain (`$o?->getIterator()?->label()`) reaches a method only the
/// configured iterator subclass declares, like the other receiver shapes. Expected output is
/// copied from PHP 8.5.
#[test]
fn test_nullsafe_get_iterator_chain_reaches_iterator_subclass_methods() {
    let out = compile_and_run(
        r#"<?php
class MyIt extends ArrayIterator { function label(): string { return "my"; } }
function f(?ArrayObject $o) { return $o?->getIterator()?->label(); }
var_dump(f(new ArrayObject([1], 0, MyIt::class)));
var_dump(f(null));
try { f(new ArrayObject([1])); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(out, "string(2) \"my\"\nNULL\nError: Call to undefined method ArrayIterator::label()\n");
}

/// Program for the user-declared allocator-name tests: PHP has no builtin of that name, so the
/// program's own function answers every PHP-visible lookup, while `ArrayObject::getIterator()`
/// still allocates the configured (here abstract) iterator class.
const USER_ALLOCATOR_NAME: &str = r#"<?php
abstract class AbsIt extends ArrayIterator { abstract function zz(); }
function __elephc_array_iterator_allocate($a) { echo "user($a)\n"; return 1; }
for ($i = 0; $i < 2 + ($argc > 5 ? 1 : 0); $i++) {
    echo __elephc_array_iterator_allocate('x'), "\n";
    var_dump(function_exists('__elephc_array_iterator_allocate'));
    $f = '__elephc_array_iterator_allocate'; echo $f('dyn'), "\n";
    echo call_user_func('__elephc_array_iterator_allocate', 'cuf'), "\n";
    $g = __elephc_array_iterator_allocate(...); echo $g('fcc'), "\n";
    $r = new ReflectionFunction('__elephc_array_iterator_allocate');
    echo $r->getName(), " ", $r->getNumberOfParameters(), "\n", $r->invoke('refl'), "\n";
    $o = new ArrayObject([1, 2], 0, AbsIt::class);
    foreach ($o as $k => $v) echo "$k=$v\n";
    echo get_class($o->getIterator()), "\n";
}
"#;

/// Verifies a program may declare a function named like the compiler-only allocator: direct,
/// string, `call_user_func()`, first-class and reflected calls and `function_exists()` all
/// reach the user's function, and `ArrayObject` still allocates through the real builtin.
/// Expected output is copied from PHP 8.5.
#[test]
fn test_user_function_may_take_the_compiler_only_allocator_name() {
    let round = "user(x)\n1\nbool(true)\nuser(dyn)\n1\nuser(cuf)\n1\nuser(fcc)\n1\n\
__elephc_array_iterator_allocate 1\nuser(refl)\n1\n0=1\n1=2\nAbsIt\n";
    assert_eq!(compile_and_run(USER_ALLOCATOR_NAME), round.repeat(2));
}

/// Verifies the user-declared allocator-name program is leak-free.
#[test]
fn test_user_function_with_the_allocator_name_is_heap_clean() {
    let out = compile_and_run_with_heap_debug(USER_ALLOCATOR_NAME);
    assert!(out.success, "program failed: {}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies `count()` on a `Countable`-typed value, or one typed by an interface extending
/// `Countable`, dispatches on the runtime class. Expected output is copied from PHP 8.5.
#[test]
fn test_count_of_a_countable_interface_receiver_uses_the_runtime_class() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
interface Sized extends Countable {}
class Bag implements Sized { function count(): int { return 3; } }
class Plain implements Countable { function count(): int { return 2; } }
function f(Countable $c) { return count($c); }
function g(Sized $s) { return count($s, COUNT_RECURSIVE); }
$t = 0;
for ($i = 0; $i < 10 + ($argc > 5 ? 1 : 0); $i++) {
    $t += f(new Plain()) + f(new Bag()) + g(new Bag()) + f(new ArrayObject([1, 2, 3, 4]));
}
echo f(new Plain()), f(new Bag()), g(new Bag()), f(new ArrayObject([1, 2, 3, 4])), " ", $t, "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "2334 120\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies a `Countable::count()` that returns `-1` is not mistaken for a non-countable
/// receiver on the runtime-class path, while a class without `count()` still raises.
/// Expected output is copied from PHP 8.5.
#[test]
fn test_count_keeps_a_minus_one_returned_by_a_countable_receiver() {
    let out = compile_and_run(
        r#"<?php
class Neg implements Countable { public function count(): int { return -1; } }
class Five implements Countable { public function count(): int { return 5; } }
class Plain {}
function f(Countable $c) { return count($c); }
function g(object $o) { return count($o); }
echo f(new Neg()), " ", f(new Five()), " ", g(new Neg()), "\n";
try { echo g(new Plain()), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(
        out,
        "-1 5 -1\ncount(): Argument #1 ($value) must be of type Countable|array, Plain given\n"
    );
}

/// A null or missing fourth member of the `__unserialize()` payload resets the iterator class to
/// `ArrayIterator`, and a leading backslash on that name still serializes as null.
#[test]
fn test_array_object_unserialize_resets_iterator_class() {
    let out = compile_and_run(
        r#"<?php
class MyIt extends ArrayIterator {}
$null = new ArrayObject([1], 0, "MyIt");
$null->__unserialize([0, [2], [], null]);
echo $null->getIteratorClass(), ":", get_class($null->getIterator()), "\n";
$absent = new ArrayObject([1], 0, "MyIt");
$absent->__unserialize([0, [2], []]);
echo $absent->getIteratorClass(), ":", get_class($absent->getIterator()), "\n";
$slash = new ArrayObject([1], 0, "\\ArrayIterator");
var_dump($slash->__serialize()[3]);
"#,
    );
    assert_eq!(out, "ArrayIterator:ArrayIterator\nArrayIterator:ArrayIterator\nNULL\n");
}
