//! Purpose:
//! Regression tests for builtins run through their reflector and for what reflection made visible:
//! reference elements, abstract hooks, `object` arguments and arguments dropped by a throw.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every expected output was produced by PHP 8.5, and every program ends with a clean heap.

use super::*;

/// Runs `source` under heap checks and compares its output with PHP's.
fn check(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, expected);
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// `invokeArgs()` reaches builtins that write their first argument, whatever its layout.
#[test]
fn test_reflection_function_runs_by_reference_builtins() {
    check(
        r##"<?php
function run(string $name, array $args): mixed { return (new ReflectionFunction($name))->invokeArgs($args); }
foreach ([[1, 3, 2], ['q' => 2, 'c' => 1], [true, false], []] as $source) {
    foreach (['sort', 'rsort', 'asort', 'arsort', 'ksort', 'krsort', 'array_pop', 'array_shift'] as $name) {
        $list = $source;
        echo $name, json_encode(run($name, [&$list])), json_encode($list), "\n";
        unset($list);
    }
    $list = $source;
    echo run('array_push', [&$list, 5, 'k']), json_encode($list), run('array_unshift', [&$list, 9]), json_encode($list), "\n";
    unset($list);
}
$list = [3, 1, 2];
run('uasort', [&$list, fn($a, $b) => $a <=> $b]);
echo json_encode($list);
run('uksort', [&$list, fn($a, $b) => $a <=> $b]);
echo json_encode($list);
run('usort', [&$list, fn($a, $b) => $b <=> $a]);
echo json_encode($list), "\n";
$names = ['a10', 'a9', 'A1'];
run('natsort', [&$names]);
echo json_encode($names);
run('natcasesort', [&$names]);
echo json_encode($names);
run('shuffle', [&$names]);
echo count($names), run('count', [[1, [2, 3]], COUNT_RECURSIVE]), run('max', [1, 5, 2]), run('min', [['b', 'a']]), "\n";"##,
        r##"sorttrue[1,2,3]
rsorttrue[3,2,1]
asorttrue{"0":1,"2":2,"1":3}
arsorttrue{"1":3,"2":2,"0":1}
ksorttrue[1,3,2]
krsorttrue{"2":2,"1":3,"0":1}
array_pop2[1,3]
array_shift1[3,2]
5[1,3,2,5,"k"]6[9,1,3,2,5,"k"]
sorttrue[1,2]
rsorttrue[2,1]
asorttrue{"c":1,"q":2}
arsorttrue{"q":2,"c":1}
ksorttrue{"c":1,"q":2}
krsorttrue{"q":2,"c":1}
array_pop1{"q":2}
array_shift2{"c":1}
4{"q":2,"c":1,"0":5,"1":"k"}5{"0":9,"q":2,"c":1,"1":5,"2":"k"}
sorttrue[false,true]
rsorttrue[true,false]
asorttrue{"1":false,"0":true}
arsorttrue[true,false]
ksorttrue[true,false]
krsorttrue{"1":false,"0":true}
array_popfalse[true]
array_shifttrue[false]
4[true,false,5,"k"]5[9,true,false,5,"k"]
sorttrue[]
rsorttrue[]
asorttrue[]
arsorttrue[]
ksorttrue[]
krsorttrue[]
array_popnull[]
array_shiftnull[]
2[5,"k"]3[9,5,"k"]
{"1":1,"2":2,"0":3}[3,1,2][3,2,1]
{"2":"A1","1":"a9","0":"a10"}{"2":"A1","1":"a9","0":"a10"}345a
"##,
    );
}

/// A write through `[&$a]` can change the type of `$a`, which the inferred return type follows.
#[test]
fn test_local_rebound_through_a_reference_element_returns_its_new_type() {
    check(
        r##"<?php
function f() { $a = ['x' => 1]; $b = [&$a]; $b[0] = [5, 6]; return $a; }
function g() { $a = 1; $b = ['k' => &$a]; $b['k'] = 's'; return $a; }
class K { function h() { $a = 1; $b = [&$a]; $b[0] = [5, 6]; return $a; } }
function declared(): array { $a = ['x' => 1]; $b = [&$a]; $b[0] = [5, 6]; return $a; }
$closure = function () { $a = 1; $b = [&$a]; $b[0] = [5, 6]; return $a; };
echo json_encode([f(), g(), (new K)->h(), declared(), $closure()]);"##,
        r##"[[5,6],"s",[5,6],[5,6],[5,6]]"##,
    );
}

/// A property with storage implements `get`, and `set` unless it is readonly.
#[test]
fn test_reflection_leaves_out_abstract_hooks_a_backed_property_implements() {
    check(
        r##"<?php
abstract class Base { abstract public int $x { get; set; } }
abstract class Child extends Base { public public(set) readonly int $x; }
class Grandchild extends Child {}
class Plain extends Base { public int $x = 1; }
abstract class Kept extends Base {}
foreach ([Child::class, Grandchild::class, Plain::class, Kept::class] as $class) {
    $property = new ReflectionProperty($class, 'x');
    echo $class, var_export($property->hasHooks(), true);
    foreach ($property->getHooks() as $name => $hook) { echo ' ', $name, $hook->getDeclaringClass()->getName(); }
    echo "\n";
}"##,
        r##"Childtrue setBase
Grandchildtrue setBase
Plainfalse
Kepttrue getBase setBase
"##,
    );
}

/// A static `float` default that folds while compiling is already a float.
#[test]
fn test_reflection_static_float_defaults_are_floats() {
    check(
        r##"<?php
const K = 6;
class N { const N = 6; }
class A { public static float $a = K; public static ?float $b = N::N; public static float $c = N::N / 4 * 2; public static float $l = 3; }
class B extends A { public static float $z = K; }
foreach (['a', 'b', 'c', 'l'] as $name) { var_dump((new ReflectionProperty('A', $name))->getDefaultValue()); }
var_dump((new ReflectionProperty('B', 'z'))->getDefaultValue(), A::$a, B::$z);"##,
        r##"int(6)
float(6)
float(3)
float(3)
int(6)
float(6)
float(6)
"##,
    );
}

/// An `object` value reaches a class parameter, and the wrong class throws `TypeError`.
#[test]
fn test_object_argument_is_checked_against_a_class_parameter_when_called() {
    check(
        r##"<?php
class Probe { public $a = 1; }
class Other {}
class Holder { function take(Probe $p) { return $p->a; } static function st(?Probe $p) { return $p->a; } }
function make(int $i): object { return $i ? new Probe : new Other; }
function inspect(Probe $probe): void { echo $probe->a; }
inspect(make(1));
inspect((new ReflectionClass(Probe::class))->newInstanceWithoutConstructor());
echo (new Holder)->take(make(1)), Holder::st(make(1));
try { inspect(make(0)); } catch (TypeError $error) { echo substr($error->getMessage(), 0, 70); }"##,
        r##"1111inspect(): Argument #1 ($probe) must be of type Probe, Other given, ca"##,
    );
}

/// Arguments already collected by a variadic are released when a later one throws.
#[test]
fn test_throwing_variadic_argument_releases_the_collected_ones() {
    check(
        r##"<?php
function fails(): int { throw new RuntimeException('arg'); }
function collect(mixed ...$items): int { return count($items); }
class Refuses { function __construct(int $n = 0) { if ($n < 0) { throw new RuntimeException('ctor'); } } }
for ($i = 0; $i < 3; $i++) {
    try { collect('a' . $i, fails()); } catch (RuntimeException $error) { echo $error->getMessage(); }
    try { (new ReflectionClass(Refuses::class))->newInstance(fails()); } catch (RuntimeException $error) { echo $error->getMessage(); }
    try { (new ReflectionClass(Refuses::class))->newInstance(-1); } catch (RuntimeException $error) { echo $error->getMessage(); }
    echo collect('b' . $i, strrev('c' . $i)), '|';
}"##,
        r##"argargctor2|argargctor2|argargctor2|"##,
    );
}

/// A write to a private property by a runtime name throws and releases the value once.
#[test]
fn test_refused_runtime_name_write_releases_its_value_once() {
    check(
        r##"<?php
class Locked { private $secret = 1; public $open = 1; }
function put(object $target, string $name, mixed $value): void { $target->$name = $value; }
for ($i = 0; $i < 3; $i++) {
    $box = new Locked;
    try { put($box, 'secret', ['v' . $i]); } catch (Error $error) { echo $error->getMessage(), '|'; }
    put($box, 'open', ['v' . $i]);
    echo json_encode($box->open), '|';
}"##,
        r##"Cannot access private property Locked::$secret|["v0"]|Cannot access private property Locked::$secret|["v1"]|Cannot access private property Locked::$secret|["v2"]|"##,
    );
}

/// A builtin function the source never names is described and called by its run-time name.
#[test]
fn test_reflection_finds_builtins_by_a_name_only_known_at_run_time() {
    check(
        r##"<?php
$run = strrev($argc > 0 ? 'nelrts' : '');
foreach (['tnuoc', 'nelrts', 'tros', 'gnihton'] as $reversed) {
    try { $f = new ReflectionFunction(strrev($reversed)); echo $f->getName(), $f->getNumberOfParameters(), ' ', $f->getReturnType(), ' ', $f->isInternal() ? 'internal' : 'user', "\n"; }
    catch (ReflectionException $e) { echo $e->getMessage(), "\n"; }
}
echo new ReflectionParameter(strrev('tnuoc'), 0), "\n";
echo (new ReflectionFunction($run))->invoke('abc'), "\n";
$values = [3, 1, 2]; (new ReflectionFunction(strrev('tros')))->invokeArgs([&$values]); echo json_encode($values), "\n";
"##,
        r##"count2 int internal
strlen1 int internal
sort2 true internal
Function nothing() does not exist
Parameter #0 [ <required> Countable|array $value ]
3
[1,2,3]
"##,
    );
}

/// What precedes a referenced element of a literal is evaluated before its index.
#[test]
fn test_reference_elements_are_bound_in_source_order() {
    check(
        r##"<?php
function said(string $what, mixed $value): mixed { echo $what, ' '; return $value; }
function at(string $what, int $value): int { echo $what, ' '; return $value; }
function named(string $value): string { echo 'key '; return $value; }
function numbers(): array { echo 'numbers '; return [1, 2]; }
function grow(): int { global $items; $items = [1, 2, 3]; return 9; }
$items = [10, 20];
$list = [said('first', 1), &$items[at('second', 0)]]; $list[1] = 5; echo json_encode([$list, $items]), "\n";
$i = 0;
$list = [$i, &$items[++$i], $i, said('last', 1)]; $list[1] = 7; echo json_encode([$list, $items, $i]), "\n";
$map = ['a' => said('a', 1), named('b') => &$items[at('index', 0)], 'c' => said('c', 0)]; echo json_encode($map), "\n";
$spread = [...numbers(), 9 => &$items[at('index', 0)], ...[4, 5]]; echo json_encode($spread), "\n";
$grown = [grow(), &$items[2]]; $grown[1] = 'n'; echo json_encode([$grown, $items]), "\n";
$source = [1]; $copied = [$source, &$source[3]]; echo json_encode($copied), count($source), "\n";
"##,
        r##"first second [[1,5],[5,20]]
last [[0,7,1,1],[5,7],1]
a key index c {"a":1,"b":5,"c":0}
numbers index {"0":1,"1":2,"9":5,"10":4,"11":5}
[[9,"n"],[1,2,"n"]]
[[1],null]2
"##,
    );
}

/// A method named only by an untyped receiver can be another class's static one, called short.
#[test]
fn test_untyped_receivers_report_missing_static_arguments() {
    check(
        r##"<?php
class P { static function s($a, $b) { return $a . $b; } }
class Q { function s() { return 'q'; } }
function pick(mixed $n): string { return $n->s(); }
echo pick(new Q), "\n";
try { pick(new P); } catch (ArgumentCountError $e) { echo strtok($e->getMessage(), ','), "\n"; }
"##,
        "q\nToo few arguments to function P::s()\n",
    );
}

/// `object` names no class, so a property write finds its slot from the run-time one.
#[test]
fn test_property_writes_through_an_object_type() {
    check(
        r##"<?php
class C {
    public readonly string $id;
    public int $n = 1;
    public static function make(): object {
        $made = (new ReflectionClass(C::class))->newInstanceWithoutConstructor();
        $made->id = 'abc';
        return $made;
    }
}
function set(object $o): void { $o->n = 5; $o->n += 2; }
$c = C::make(); set($c); echo $c->id, $c->n, "\n";
$s = new stdClass; $s->n = 0; set($s); echo $s->n, "\n";
class Bare { public $label; public $other; }
function label(object $o, mixed $p): void { $o->label = 'text'; $p->other = [1, 2]; }
$b = new Bare; var_dump($b->label); label($b, $b); echo $b->label, count($b->other), "\n";
"##,
        "abc7\n7\nNULL\ntext2\n",
    );
}

/// Internal classes the engine refuses to clone, and what extends them, are not cloneable.
#[test]
fn test_uncloneable_internal_classes_say_so() {
    check(
        r##"<?php
class Plain { public function __clone(): void {} }
class Window extends LimitIterator { public function __clone(): void {} }
var_dump((new ReflectionClass('Plain'))->isCloneable());
var_dump((new ReflectionClass('Window'))->isCloneable());
var_dump((new ReflectionClass('WeakReference'))->isCloneable());
var_dump((new ReflectionClass('Generator'))->isCloneable());
"##,
        "bool(true)\nbool(false)\nbool(false)\nbool(false)\n",
    );
}

/// An object the engine made can be reflected although the program never writes its class.
#[test]
fn test_objects_of_unnamed_internal_classes_are_reflected() {
    check(
        r##"<?php
function short(object $o): string { return (new ReflectionClass($o))->getShortName(); }
function code(mixed $level): string { return str_repeat('a', $level); }
try { echo code(-1); } catch (Throwable $e) { echo short($e), ' ', (new ReflectionObject($e))->getParentClass()->getName(), "\n"; }
try { echo intdiv(1, $argc - 1); } catch (Error $e) { echo short($e), "\n"; }
"##,
        "ValueError Error\nDivisionByZeroError\n",
    );
}
