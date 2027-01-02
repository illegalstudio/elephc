//! Purpose:
//! End-to-end tests for PHP 8.4's lazy objects: ghosts and proxies made by `ReflectionClass`.
//!
//! Called from:
//! - `cargo test --test codegen_tests_oop lazy_objects` through Rust's test harness.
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

/// A ghost runs its initializer once, at the first property access, and is the object itself
/// afterwards.
#[test]
fn test_ghost_initializes_on_first_access() {
    assert_clean_run(
        r#"<?php
class C {
    public int $a;
    public ?string $b = "def";
    protected array $c = [1];
    private $d = 4;
    public function __construct(int $a) { echo "ctor\n"; $this->a = $a; $this->c[] = $a; }
    public function sum() { return $this->a + count($this->c) + $this->d; }
}
$r = new ReflectionClass(C::class);
$o = $r->newLazyGhost(function (C $o) { echo "init\n"; $o->__construct(7); });
var_dump($r->isUninitializedLazyObject($o));
echo get_class($o), "\n";
var_dump($o->a, $r->isUninitializedLazyObject($o), $o->b, $o->sum());
$o = $r->newLazyGhost(function (C $o) { echo "init\n"; $o->__construct(7); });
$o->b = "set";
var_dump($o->sum(), $o->b);
"#,
        r#"bool(true)
C
init
ctor
int(7)
bool(false)
string(3) "def"
int(13)
init
ctor
int(13)
string(3) "set"
"#,
    );
}

/// A proxy creates its instance once and forwards every access to it.
#[test]
fn test_proxy_forwards_to_its_instance() {
    assert_clean_run(
        r#"<?php
class C {
    public int $a;
    public ?string $b = "def";
    public function __construct(int $a) { echo "ctor\n"; $this->a = $a; }
    public function setA($v) { $this->a = $v; }
}
$r = new ReflectionClass(C::class);
$o = $r->newLazyProxy(function (C $o) { echo "init\n"; return new C(5); });
var_dump($o->a);
$o->setA(9);
var_dump($o->a, $o->b);
$real = $r->initializeLazyObject($o);
var_dump($real === $o, $real->a, $r->isUninitializedLazyObject($o));
"#,
        r#"init
ctor
int(5)
int(9)
string(3) "def"
bool(false)
int(9)
bool(false)
"#,
    );
}

/// An initializer that throws or returns a value leaves the object as it was.
#[test]
fn test_initializer_that_fails_leaves_the_object_lazy() {
    assert_clean_run(
        r#"<?php
class C { public int $a = 1; public $b; }
$r = new ReflectionClass(C::class);
$o = $r->newLazyGhost(function (C $o) { $o->a = 3; $o->b = ['x']; throw new Exception("no"); });
foreach ([1, 2] as $_) {
    try { echo $o->a; } catch (Exception $e) { echo $e->getMessage(), "\n"; }
    var_dump($r->isUninitializedLazyObject($o));
}
$o = $r->newLazyGhost(function (C $o) { return 3; });
try { echo $o->a; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
$o = $r->newLazyProxy(function (C $o) { return new stdClass; });
try { echo $o->a; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        r#"no
bool(true)
no
bool(true)
Lazy object initializer must return NULL or no value
The real instance class stdClass is not compatible with the proxy class C. The proxy must be a instance of the same class as the real instance, or a sub-class with no additional properties, and no overrides of the __destructor or __clone methods.
"#,
    );
}

/// `resetAsLazyGhost()` and `resetAsLazyProxy()` make an existing object lazy, after its
/// destructor.
#[test]
fn test_existing_objects_can_be_reset() {
    assert_clean_run(
        r#"<?php
class C {
    public $a;
    public function __construct($a) { $this->a = $a; }
    public function __destruct() { echo "destruct {$this->a}\n"; }
}
$r = new ReflectionClass(C::class);
$o = new C(1);
$r->resetAsLazyGhost($o, function ($o) { $o->__construct(2); });
var_dump($r->getLazyInitializer($o) instanceof Closure, $o->a, $r->getLazyInitializer($o));
$r->resetAsLazyProxy($o, function ($o) { return new C(3); }, ReflectionClass::SKIP_DESTRUCTOR);
var_dump($o->a);
unset($o);
echo "end\n";
"#,
        r#"destruct 1
bool(true)
int(2)
NULL
int(3)
destruct 3
end
"#,
    );
}

/// `setRawValueWithoutLazyInitialization()` and `skipLazyInitialization()` exempt one property,
/// and the last one ends the laziness.
#[test]
fn test_single_properties_can_stop_being_lazy() {
    assert_clean_run(
        r#"<?php
class C { public int $a = 1; public ?string $b = "def"; }
$r = new ReflectionClass(C::class);
$a = new ReflectionProperty(C::class, 'a');
$o = $r->newLazyGhost(function ($o) { echo "never\n"; });
var_dump($a->isLazy($o));
$a->setRawValueWithoutLazyInitialization($o, 12);
var_dump($a->isLazy($o), $o->a, $r->isUninitializedLazyObject($o));
(new ReflectionProperty(C::class, 'b'))->skipLazyInitialization($o);
var_dump($o->b, $r->isUninitializedLazyObject($o));
$o = $r->newLazyGhost(function ($o) { echo "never\n"; });
$r->markLazyObjectAsInitialized($o);
var_dump($o->a, $o->b, $r->isUninitializedLazyObject($o));
"#,
        r#"bool(true)
bool(false)
int(12)
bool(true)
string(3) "def"
bool(false)
int(1)
string(3) "def"
bool(false)
"#,
    );
}

/// Each way to touch a property, and each function that walks one, initializes the object first.
#[test]
fn test_every_kind_of_access_initializes() {
    assert_clean_run(
        r#"<?php
#[AllowDynamicProperties]
class C { public $a = 1; public $n = ['k' => 1]; public ?C $o = null; }
$r = new ReflectionClass(C::class);
$make = fn () => $r->newLazyGhost(function ($o) { echo "init\n"; $o->a = 5; });
$name = 'a';
$tries = [
    'read' => fn ($o) => $o->a,
    'named' => fn ($o) => $o->$name,
    'write' => function ($o) { $o->a = 2; return $o->a; },
    'add' => function ($o) { $o->a += 2; return $o->a; },
    'inc' => function ($o) { return ++$o->a; },
    'nested' => function ($o) { $o->n['j'] = 2; return count($o->n); },
    'isset' => fn ($o) => isset($o->a),
    'coalesce' => fn ($o) => $o->a ?? 'none',
    'undefined' => fn ($o) => isset($o->zz),
    'reference' => function ($o) { $x = &$o->a; $x = 8; return $o->a; },
    'vars' => fn ($o) => count(get_object_vars($o)),
    'json' => fn ($o) => json_encode($o),
    'serialize' => fn ($o) => serialize($o),
    'export' => fn ($o) => var_export($o, true),
    'clone' => fn ($o) => (clone $o)->a,
];
foreach ($tries as $what => $try) { echo "$what: "; var_dump($try($make())); }
"#,
        r#"read: init
int(5)
named: init
int(5)
write: init
int(2)
add: init
int(7)
inc: init
int(6)
nested: init
int(2)
isset: init
bool(true)
coalesce: init
int(5)
undefined: init
bool(false)
reference: init
int(8)
vars: init
int(3)
json: init
string(28) "{"a":5,"n":{"k":1},"o":null}"
serialize: init
string(60) "O:1:"C":3:{s:1:"a";i:5;s:1:"n";a:1:{s:1:"k";i:1;}s:1:"o";N;}"
export: init
string(94) "\C::__set_state(array(
   'a' => 5,
   'n' => 
  array (
    'k' => 1,
  ),
   'o' => NULL,
))"
clone: init
int(5)
"#,
    );
}

/// `unset()` of a property initializes the object before it removes the value.
#[test]
fn test_unset_initializes() {
    assert_clean_run(
        r#"<?php
class C { public $a = 1; public ?int $b = 2; }
$r = new ReflectionClass(C::class);
$make = fn () => $r->newLazyGhost(function ($o) { echo "init\n"; $o->a = 5; $o->b = 6; });
function plain(mixed $o, string $n) { unset($o->a); unset($o->$n); return isset($o->a) || isset($o->b); }
var_dump(plain($make(), 'b'));
$o = $make(); unset($o->b); print_r($o);
"#,
        r#"init
bool(false)
init
C Object
(
    [a] => 5
)
"#,
    );
}

/// What only asks about the object does not initialize it.
#[test]
fn test_untouched_objects_stay_lazy() {
    assert_clean_run(
        r#"<?php
class C { public $a = 1; public function name() { return static::class; } }
$r = new ReflectionClass(C::class);
$o = $r->newLazyGhost(function ($o) { echo "never\n"; });
var_dump($o instanceof C, $o->name(), $o === $o, spl_object_id($o) > 0, (array) $o);
var_dump($o);
print_r($o);
var_dump($r->isUninitializedLazyObject($o));
"#,
        r#"bool(true)
string(1) "C"
bool(true)
bool(true)
array(0) {
}
lazy ghost object(C)#3 (0) {
}
C Object
(
)
bool(true)
"#,
    );
}

/// A clone of a ghost is an initialized copy; a clone of an initialized proxy has its own
/// instance.
#[test]
fn test_clones_of_lazy_objects() {
    assert_clean_run(
        r#"<?php
class C { public $a = 1; public function __clone() { echo "clone\n"; $this->a++; } }
$r = new ReflectionClass(C::class);
$g = $r->newLazyGhost(function ($o) { echo "init ghost\n"; $o->a = 10; });
$h = clone $g;
var_dump($h->a, $g->a);
$p = $r->newLazyProxy(function ($o) { echo "init proxy\n"; $c = new C; $c->a = 20; return $c; });
$q = clone $p;
var_dump($q->a, $p->a);
$q->a = 1;
var_dump($p->a, $q->a);
"#,
        r#"init ghost
clone
int(11)
int(10)
init proxy
clone
int(21)
int(20)
int(20)
int(1)
"#,
    );
}

/// An object that was never initialized runs no destructor, and a proxy runs its instance's once.
#[test]
fn test_lazy_objects_without_initialization_are_not_destructed() {
    assert_clean_run(
        r#"<?php
class C { public $a = 1; public function __destruct() { echo "destruct {$this->a}\n"; } }
$r = new ReflectionClass(C::class);
$o = $r->newLazyGhost(function ($o) { echo "never\n"; }); $o = null; echo "-\n";
$o = $r->newLazyGhost(function ($o) { $o->a = 2; }); $o->a; $o = null; echo "-\n";
$o = $r->newLazyProxy(function ($o) { $c = new C; $c->a = 3; return $c; }); $o->a; $o = null; echo "-\n";
"#,
        r#"-
destruct 2
-
destruct 3
-
"#,
    );
}

/// A lazy object may hold another, and a subclass initializes the slots of its parents.
#[test]
fn test_nested_and_inherited_lazy_objects() {
    assert_clean_run(
        r#"<?php
class P { private $secret = 1; public readonly int $r; public function secret() { return $this->secret; } public function setR($r) { $this->r = $r; } }
class K extends P { public ?K $next = null; public $own = 'k'; }
$r = new ReflectionClass(K::class);
$make = function ($depth) use ($r, &$make) {
    return $r->newLazyGhost(function (K $o) use ($depth, &$make) {
        echo "init $depth\n";
        $o->setR($depth);
        if ($depth > 0) { $o->next = $make($depth - 1); }
    });
};
$o = $make(2);
var_dump($o->secret(), $o->next->r, $o->next->next->own);
try { $o->setR(9); } catch (Error $e) { echo $e->getMessage(), "\n"; }
$make = null;
"#,
        r#"init 2
init 1
init 0
int(1)
int(1)
string(1) "k"
Cannot modify readonly property P::$r
"#,
    );
}

/// Misuse of the methods reports what PHP reports.
#[test]
fn test_refusals_have_the_php_messages() {
    assert_clean_run(
        r#"<?php
class C { public $a = 1; public static $s; }
abstract class Ab { public $x; }
$r = new ReflectionClass(C::class);
$o = new C;
$tries = [
    fn () => $r->newLazyGhost(fn () => null, 1),
    fn () => $r->newLazyGhost(fn () => null, ReflectionClass::SKIP_DESTRUCTOR),
    fn () => (new ReflectionClass('Ab'))->newLazyGhost(fn () => null),
    fn () => (new ReflectionClass('ArrayObject'))->newLazyGhost(fn () => null),
    fn () => (new ReflectionProperty('C', 's'))->skipLazyInitialization($o),
    function () use ($r) { $l = $r->newLazyGhost(fn () => null); $r->resetAsLazyGhost($l, fn () => null); },
];
foreach ($tries as $try) {
    try { $try(); echo "accepted\n"; } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
}
"#,
        r#"ReflectionException: ReflectionClass::newLazyGhost(): Argument #2 ($options) contains invalid flags
ReflectionException: ReflectionClass::newLazyGhost(): Argument #2 ($options) does not accept ReflectionClass::SKIP_DESTRUCTOR
Error: Cannot instantiate abstract class Ab
Error: Cannot make instance of internal class lazy: ArrayObject is internal
ReflectionException: Can not use skipLazyInitialization on static property C::$s
ReflectionException: Object is already lazy
"#,
    );
}

/// An object that only its own initializer refers to is freed by the cycle collector.
#[test]
fn test_cycle_through_an_initializer_is_collected() {
    assert_clean_run(
        r#"<?php
class C { public $a; }
$r = new ReflectionClass(C::class);
for ($i = 0; $i < 3; $i++) {
    $o = $r->newLazyGhost(function ($x) use (&$o) { $x->a = $o; });
    if ($i === 1) { $o->a; }
    $o = null;
}
gc_collect_cycles();
echo "done\n";
"#,
        r#"done
"#,
    );
}

/// The error for an uninitialized typed property names the class that declares it, also when the
/// property stopped being lazy on an object of a subclass.
///
/// The heap is not checked: a temporary receiver stays alive when reading its property throws.
#[test]
fn test_uninitialized_property_error_names_the_declaring_class() {
    let out = compile_and_run(
        r#"<?php
class A { public string $t; private int $pr; protected static $n = 0; function readPrivate() { return $this->pr; } }
class B extends A { }
class C extends A { public string $t; }
function f(callable $g) { try { $g(); } catch (Error $e) { echo $e->getMessage(), "\n"; } }
function direct(object $o) { return $o->t; }
function named(object $o, $n) { return $o->$n; }
$n = $argc > 5 ? 'x' : 't';
f(fn() => (new B)->t); f(fn() => (new B)->$n); f(fn() => (new B)->readPrivate());
f(fn() => (new C)->t); f(fn() => (new C)->$n);
f(fn() => direct(new B)); f(fn() => named(new B, $n)); f(fn() => direct(new C));
foreach ((new ReflectionClass('B'))->getProperties() as $p) {
    if ($p->isStatic()) { continue; }
    $o = (new ReflectionClass('B'))->newLazyGhost(function ($o) { throw new Exception('initializer'); });
    $p->skipLazyInitialization($o);
    f(fn() => $p->getValue($o)); f(fn() => $o->{$p->getName()});
}
"#,
    );
    assert_eq!(
        out,
        r#"Typed property A::$t must not be accessed before initialization
Typed property A::$t must not be accessed before initialization
Typed property A::$pr must not be accessed before initialization
Typed property C::$t must not be accessed before initialization
Typed property C::$t must not be accessed before initialization
Typed property A::$t must not be accessed before initialization
Typed property A::$t must not be accessed before initialization
Typed property C::$t must not be accessed before initialization
Typed property A::$t must not be accessed before initialization
Typed property A::$t must not be accessed before initialization
"#,
    );
}
