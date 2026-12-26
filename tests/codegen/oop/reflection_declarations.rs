//! Purpose:
//! Regression tests for what reflectors report about declarations: written types, prototypes,
//! internal classes and functions, object numbers and names only the running program can resolve.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every expected output was produced by PHP 8.5.

use super::*;

/// A prototype is the method first overridden or implemented; an interface method has none.
#[test]
fn test_reflection_prototypes_through_interfaces() {
    let out = compile_and_run(
        r##"<?php
interface Base { function z(); }
interface Child extends Base {}
interface Again extends Base { function z(); }
interface Late { function z(); }
abstract class Q implements Base {}
abstract class Q2 extends Q { function z() {} }
class Q3 extends Q2 {}
class Q4 extends Q3 { function z() {} function n() {} }
class Q6 implements Again { function z() {} }
class Q8 extends Q3 implements Late {}
foreach (['Q', 'Q2', 'Q3', 'Q4', 'Child', 'Again', 'Q6', 'Q8'] as $c) {
    foreach ((new ReflectionClass($c))->getMethods() as $m) {
        echo $c, ' ', $m->class, '::', $m->name, ' ';
        try { echo $m->getPrototype()->class, "\n"; } catch (Exception $e) { echo $e->getMessage(), "\n"; }
    }
}
try { (new ReflectionMethod('Q4', 'z'))->invoke(); } catch (ArgumentCountError $e) { echo $e->getMessage(), "\n"; }
"##,
    );
    assert_eq!(
        out,
        r##"Q Base::z Method Q::z does not have a prototype
Q2 Q2::z Base
Q3 Q2::z Base
Q4 Q4::z Base
Q4 Q4::n Method Q4::n does not have a prototype
Child Base::z Method Child::z does not have a prototype
Again Again::z Method Again::z does not have a prototype
Q6 Q6::z Again
Q8 Q2::z Late
ReflectionMethod::invoke() expects at least 1 argument, 0 given
"##
    );
}

/// Type names keep the case the source wrote, and `true` stays apart from `bool`.
#[test]
fn test_reflection_types_keep_their_written_spelling() {
    let out = compile_and_run(
        r##"<?php
class x {} class y {} interface i {}
class Foo { public ?X $p; }
function a(): X|Y {} function b(): stdclass {} function d(): true { return true; }
function e(true|null $x): X|iterable|true { return true; } function g(): (I&X)|null { return null; }
foreach (['a', 'b', 'd', 'e', 'g'] as $f) echo (new ReflectionFunction($f))->getReturnType(), "\n";
echo (new ReflectionProperty('Foo', 'p'))->getType(), "\n", (new ReflectionParameter('e', 0))->getType(), "\n";
var_dump(d(), e(null));
"##,
    );
    assert_eq!(
        out,
        r##"X|Y
stdclass
true
X|Traversable|array|true
(I&X)|null
?X
?true
bool(true)
bool(true)
"##
    );
}

/// Undefined variables, properties, classes and `$this` are run-time errors, as in PHP.
#[test]
fn test_reflecting_program_reports_undefined_names_at_run_time() {
    let out = compile_and_run(
        r##"<?php
class T {
    static function read() { return ++$zz; }
    static function missing() { $q++; var_dump($q); echo $nope, "|\n"; return $gone; }
    static function self() { return $this; }
    static function call() { $this->x(); }
}
class H { public mixed $b { get => $this->prop3; } }
function make() { return new Nope(1); }
function outside() { return $this; }
echo (new ReflectionMethod('T', 'read'))->getName(), "\n";
var_dump(T::read(), T::missing(), (new H)->b);
foreach (['T::self', 'T::call', 'make', 'outside'] as $f) {
    try { call_user_func($f); } catch (Error $e) { echo $e->getMessage(), "\n"; }
}
"##,
    );
    assert_eq!(
        out,
        r##"read
int(1)
|
int(1)
NULL
NULL
Using $this when not in object context
Using $this when not in object context
Class "Nope" not found
Using $this when not in object context
"##
    );
}

/// `new` numbers its object before it evaluates the arguments, and a discarded one leaves none behind.
#[test]
fn test_object_number_precedes_constructor_arguments() {
    let out = compile_and_run(
        r##"<?php
class T2 {
    function __construct(public $a, public $b = null) { echo spl_object_id($this), is_object($a) ? spl_object_id($a) : $a, "\n"; }
    static function mk() { return new static(new stdClass); }
}
$n = 'T2';
new T2(new stdClass); new $n(new stdClass); T2::mk();
$m = new T2(new T2(3), new T2(4)); $o = new $n(b: new stdClass, a: new stdClass);
unset($m, $o);
T2::mk();
echo spl_object_id(new stdClass), "\n";
"##,
    );
    assert_eq!(
        out,
        r##"12
12
12
23
34
12
46
45
4
"##
    );
}

/// Internal classes list the engine's members, in its order and with its signatures.
#[test]
fn test_reflection_internal_class_declarations() {
    let out = compile_and_run(
        r##"<?php
foreach (['Iterator', 'RecursiveIterator', 'Countable'] as $c) {
    foreach ((new ReflectionClass($c))->getMethods() as $m) echo $c, '::', $m->name, ' ', $m->getTentativeReturnType(), "\n";
}
foreach (['ArrayIterator', 'SplQueue', 'ErrorException'] as $c) {
    foreach ((new ReflectionClass($c))->getInterfaceNames() as $i) if ($i !== 'Serializable') echo '[', $i, ']';
    echo "\n";
}
echo new ReflectionMethod('ArrayIterator', 'offsetSet'), new ReflectionParameter(['SplFileObject', 'fputcsv'], 'eol'), "\n";
echo implode(' ', array_map(fn($p) => $p->name, (new ReflectionClass('ReflectionMethod'))->getProperties())), "\n";
var_dump((new ReflectionMethod('Exception', 'getCode'))->hasReturnType(), (new ReflectionMethod('ReflectionType', 'allowsNull'))->hasTentativeReturnType());
"##,
    );
    assert_eq!(
        out,
        r##"Iterator::current mixed
Iterator::next void
Iterator::key mixed
Iterator::valid bool
Iterator::rewind void
RecursiveIterator::hasChildren bool
RecursiveIterator::getChildren ?RecursiveIterator
RecursiveIterator::current mixed
RecursiveIterator::next void
RecursiveIterator::key mixed
RecursiveIterator::valid bool
RecursiveIterator::rewind void
Countable::count int
[SeekableIterator][Traversable][Iterator][ArrayAccess][Countable]
[ArrayAccess][Countable][Traversable][Iterator]
[Throwable][Stringable]
Method [ <internal:SPL, prototype ArrayAccess> public method offsetSet ] {

  - Parameters [2] {
    Parameter #0 [ <required> mixed $key ]
    Parameter #1 [ <required> mixed $value ]
  }
  - Tentative return [ void ]
}
Parameter #4 [ <optional> string $eol = "\n" ]
name class
bool(false)
bool(true)
"##
    );
}

/// Internal functions report the types, defaults, extension and deprecation php-src declares.
#[test]
fn test_reflection_internal_function_signatures() {
    let out = compile_and_run(
        r##"<?php
foreach (['array_keys', 'array_walk', 'explode', 'trim', 'round', 'array_udiff', 'strftime', 'nl2br'] as $name) {
    $f = new ReflectionFunction($name);
    echo $name, ' ', $f->getExtensionName(), ' ', $f->getNumberOfRequiredParameters(), ' ', $f->getReturnType(), $f->isDeprecated() ? ' deprecated' : '', "\n";
    foreach ($f->getParameters() as $p) echo '  ', $p, "\n";
}
$limit = (new ReflectionFunction('explode'))->getParameters()[2];
var_dump($limit->getDefaultValue(), $limit->getDefaultValueConstantName());
"##,
    );
    assert_eq!(
        out,
        r##"array_keys standard 1 array
  Parameter #0 [ <required> array $array ]
  Parameter #1 [ <optional> mixed $filter_value = <default> ]
  Parameter #2 [ <optional> bool $strict = false ]
array_walk standard 2 true
  Parameter #0 [ <required> object|array &$array ]
  Parameter #1 [ <required> callable $callback ]
  Parameter #2 [ <optional> mixed $arg = <default> ]
explode standard 2 array
  Parameter #0 [ <required> string $separator ]
  Parameter #1 [ <required> string $string ]
  Parameter #2 [ <optional> int $limit = PHP_INT_MAX ]
trim standard 1 string
  Parameter #0 [ <required> string $string ]
  Parameter #1 [ <optional> string $characters = " \n\r\t\v\x00" ]
round standard 1 float
  Parameter #0 [ <required> int|float $num ]
  Parameter #1 [ <optional> int $precision = 0 ]
  Parameter #2 [ <optional> RoundingMode|int $mode = RoundingMode::HalfAwayFromZero ]
array_udiff standard 1 array
  Parameter #0 [ <required> array $array ]
  Parameter #1 [ <optional> ...$rest ]
strftime date 1 string|false deprecated
  Parameter #0 [ <required> string $format ]
  Parameter #1 [ <optional> ?int $timestamp = null ]
nl2br standard 1 string
  Parameter #0 [ <required> string $string ]
  Parameter #1 [ <optional> bool $use_xhtml = true ]
int(9223372036854775807)
string(11) "PHP_INT_MAX"
"##
    );
}

/// A default written as a predefined constant keeps its name, a literal of the same value has none.
#[test]
fn test_reflection_default_keeps_predefined_constant_names() {
    let out = compile_and_run(
        r##"<?php
function f($a = PHP_INT_MAX, $b = M_PI, $c = PHP_EOL, $d = \PHP_INT_MIN, $e = INF, $g = 9223372036854775807, $h = [PHP_INT_MAX, 'k' => PHP_EOL]) {}
foreach ((new ReflectionFunction('f'))->getParameters() as $p) {
    echo $p, ' ', $p->isDefaultValueConstant() ? $p->getDefaultValueConstantName() : '-', ' ', json_encode($p->isDefaultValueConstant() && $p->name === 'e' ? 'inf' : $p->getDefaultValue()), "\n";
}
"##,
    );
    assert_eq!(
        out,
        r##"Parameter #0 [ <optional> $a = PHP_INT_MAX ] PHP_INT_MAX 9223372036854775807
Parameter #1 [ <optional> $b = M_PI ] M_PI 3.141592653589793
Parameter #2 [ <optional> $c = PHP_EOL ] PHP_EOL "\n"
Parameter #3 [ <optional> $d = PHP_INT_MIN ] PHP_INT_MIN -9223372036854775808
Parameter #4 [ <optional> $e = INF ] INF "inf"
Parameter #5 [ <optional> $g = 9223372036854775807 ] - 9223372036854775807
Parameter #6 [ <optional> $h = [PHP_INT_MAX, 'k' => PHP_EOL] ] - {"0":9223372036854775807,"k":"\n"}
"##
    );
}

/// A closure written in an attribute argument reports its own name, parameters and doc comment.
#[test]
fn test_reflection_closures_in_constant_expressions() {
    let out = compile_and_run(
        r##"<?php
#[Attribute] class Attr { function __construct(public $f, public $g = null) {} }
#[Attr(
    /** First */
    static function(int $a, $b = [1, 2]) { return $a + count($b); }, strlen(...))]
class Foo {}
foreach ((new ReflectionClass('Foo'))->getAttributes() as $attribute) {
    foreach ($attribute->getArguments() as $argument) {
        $f = new ReflectionFunction($argument);
        echo str_contains($f->getName(), '{closure:') ? 'closure' : $f->getName(), ' ';
        var_dump($f->getDocComment());
        foreach ($f->getParameters() as $p) { echo $p, "\n"; }
    }
    $made = $attribute->newInstance();
    echo ($made->f)(4), ($made->g)("abc"), "\n";
}
"##,
    );
    assert_eq!(
        out,
        r##"closure string(12) "/** First */"
Parameter #0 [ <required> int $a ]
Parameter #1 [ <optional> $b = [1, 2] ]
strlen bool(false)
Parameter #0 [ <required> string $string ]
63
"##
    );
}

/// `parent::$property::get()` reaches the parent hook, or the backing value when it has none.
#[test]
fn test_parent_property_hook_calls() {
    let out = compile_and_run(
        r##"<?php
class A { public $prop; public int $n = 3; }
class B extends A {
  public $prop { get { echo __FUNCTION__, "\n"; return parent::$prop::get(); } set { echo __FUNCTION__, "\n"; parent::$prop::set($value); } }
  public int $n { get => parent::$n::get() * 2; set => $value + 1; }
}
class C extends B { public $prop { get => "c" . parent::$prop::get(); } }
$b = new B; $b->prop = 43; var_dump($b->prop); $b->n = 5; var_dump($b->n);
$c = new C; $c->prop = "z"; var_dump($c->prop);
var_dump((new ReflectionProperty('B', 'prop'))->getHook(PropertyHookType::Get)->invoke($b));
"##,
    );
    assert_eq!(
        out,
        r##"$prop::set
$prop::get
int(43)
int(12)
$prop::set
$prop::get
string(2) "cz"
$prop::get
int(43)
"##
    );
}

/// Private constructors and undefined captures are run-time matters, and `__toString()` returns string.
#[test]
fn test_reflecting_program_defers_scope_errors() {
    let out = compile_and_run(
        r##"<?php
class P { private function __construct() {} static function mk() { return new P; } function __toString() { return $this->x ?? "p"; } public $x; }
try { new P; } catch (Error $e) { echo $e->getMessage(), "\n"; }
try { new ReflectionAttribute(); } catch (Error $e) { echo $e->getMessage(), "\n"; }
echo P::mk(), "\n"; echo (new ReflectionMethod('P', '__toString'))->getReturnType(), "\n";
$f = function() use ($nope, &$ref) { $ref = 5; var_dump($nope); }; $f(); var_dump($ref);
($gen = (function() use (&$gen) { var_dump($gen instanceof Generator); yield 1; })())->next();
$c = function(self $a, $b = 0) { return $b + 1; };
class Q extends P { function __construct() {} } $q = new Q; $f = $c->bindTo($q, Q::class); echo $f($q, 4), "\n";
$r = new ReflectionFunction($f); var_dump($r->getClosureScopeClass()->name, $r->getClosureThis() === $q, $r->getNumberOfParameters());
var_dump(get_class($r->getParameters()[0]->getDeclaringFunction()), $r->getParameters()[0]->getDeclaringClass()->name);
echo $r->getParameters()[1]->getDeclaringFunction()->getNumberOfRequiredParameters(), "\n";
class R { public $a = 1; private $b = 2; static function make() { return static::class; } } class T2 extends R { protected $c = 3; }
$o = new T2;
foreach ([$o, 'T2', 'R', 'Nope'] as $target) foreach (['a', 'b', 'c', 'zz'] as $p) echo property_exists($target, $p) ? 1 : 0;
$name = ['T2', 'make']; echo "\n", (new ReflectionFunction(Closure::fromCallable($name)))->getClosureCalledClass()->name, "\n";
"##,
    );
    assert_eq!(
        out,
        r##"Call to private P::__construct() from global scope
Call to private ReflectionAttribute::__construct() from global scope
p
string
NULL
int(5)
bool(true)
5
string(1) "Q"
bool(true)
int(2)
string(16) "ReflectionMethod"
string(1) "Q"
1
1010101011000000
T2
"##
    );
}
