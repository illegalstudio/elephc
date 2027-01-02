//! Purpose:
//! Reflection reads that follow the running program: statics, hooks, magic reads, generators.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every expected output was produced by PHP 8.5.

use super::*;

/// `getStaticVariables()` reads what the function last stored, shared by inherited methods.
#[test]
fn test_reflection_static_variables_report_their_current_value() {
    let out = compile_and_run(r##"<?php
function c() { static $n = 0; static $l = []; $n++; $l[] = $n; }
c(); c();
echo json_encode((new ReflectionFunction('c'))->getStaticVariables()), "\n";
class K {
    function m() { static $x = 5; $x *= 2; return $x; }
    static function s() { static $z; $z .= 'a'; }
}
class L extends K {}
echo json_encode((new ReflectionMethod('K', 'm'))->getStaticVariables()), "\n";
(new K)->m(); (new L)->m(); K::s();
echo json_encode((new ReflectionMethod('K', 'm'))->getStaticVariables());
echo json_encode((new ReflectionMethod('L', 'm'))->getStaticVariables());
echo json_encode((new ReflectionMethod('K', 's'))->getStaticVariables()), "\n";
$f = function () { static $q = 1; $q++; };
$f(); $f();
echo json_encode((new ReflectionFunction($f))->getStaticVariables()), "\n";
"##);
    assert_eq!(out, r##"{"n":2,"l":[1,2]}
{"x":5}
{"x":20}{"x":20}{"z":"a"}
{"q":3}
"##);
}

/// A static whose initializer needs the function to run reads as null until it does.
#[test]
fn test_reflection_static_variables_wait_for_dynamic_initializers() {
    let out = compile_and_run(r##"<?php
function make() { echo "made;"; return 7; }
function d() { static $a = make(); static $o = new stdClass; return $o; }
$r = new ReflectionFunction('d');
var_dump($r->getStaticVariables());
$o = d();
$now = $r->getStaticVariables();
var_dump($now['a'], $now['o'] === $o);
"##);
    assert_eq!(out, r##"array(2) {
  ["a"]=>
  NULL
  ["o"]=>
  NULL
}
made;int(7)
bool(true)
"##);
}

/// A `set` hook may accept more than its property, and both reflectors say so.
#[test]
fn test_reflection_reports_the_written_set_hook_type() {
    let out = compile_and_run(r##"<?php
class T {
    public int $a { set(int|string $value) => (int) $value; }
    public int $b { set => $value; }
}
foreach (['a', 'b'] as $name) {
    $p = new ReflectionProperty('T', $name);
    echo $p->getType(), ' ', $p->getSettableType(), ' ';
    echo $p->getHook(PropertyHookType::Set)->getParameters()[0]->getType(), "\n";
}
"##);
    assert_eq!(out, r##"int string|int string|int
int int int
"##);
}

/// Reading a private property its constructor unset calls `__get()`, as in php-src bug #72174.
#[test]
fn test_reflection_property_read_reaches_magic_get_after_unset() {
    let out = compile_and_run(r##"<?php
class F {
    private $bar;
    private $kept = 'k';
    public function __construct() { unset($this->bar); }
    public function __get($n) { return "get:$n"; }
}
echo (new ReflectionProperty('F', 'bar'))->getValue(new F), ' ';
echo (new ReflectionProperty('F', 'kept'))->getValue(new F), "\n";
"##);
    assert_eq!(out, r##"get:bar k
"##);
}

/// Dumps print an anonymous class name up to its NUL byte; `get_class()` keeps all of it.
#[test]
fn test_dumps_cut_anonymous_class_names_at_the_nul() {
    let out = compile_and_run(r##"<?php
$o = new class { public $x = 1; };
$r = new ReflectionClass($o);
var_dump($o);
print_r($o);
var_dump(str_contains(get_class($o), "\0"), $r->isInstance($o), $r->getMethods());
class Q {}
var_dump(new Q);
print_r(new Q);
"##);
    assert_eq!(out, r##"object(class@anonymous)#1 (1) {
  ["x"]=>
  int(1)
}
class@anonymous Object
(
    [x] => 1
)
bool(true)
bool(true)
array(0) {
}
object(Q)#3 (0) {
}
Q Object
(
)
"##);
}

/// A generator method of an anonymous class resolves to its reflector.
#[test]
fn test_reflection_generator_names_an_anonymous_class_method() {
    let out = compile_and_run(r##"<?php
$o = new class { function a() { yield 1; } };
$g = $o->a();
$r = new ReflectionGenerator($g);
echo get_class($r->getFunction()), ' ', $r->getFunction()->getName(), ' ';
$g->current();
echo $r->getTrace()[0]['function'], ' ', $r->getThis() === $o ? 'same' : 'other', "\n";
"##);
    assert_eq!(out, r##"ReflectionMethod a a same
"##);
}

/// A body that only throws returns nothing to check; a short `set` still backs its property.
#[test]
fn test_throwing_hooks_and_arrow_functions_satisfy_their_types() {
    let out = compile_and_run(r##"<?php
class T {
    public string $a { get => throw new Exception("ga"); set => throw new Exception("sa"); }
    public string $v { get => throw new Exception("gv"); }
}
$t = new T;
$calls = [fn() => $t->a, function () use ($t) { $t->a = "x"; }, fn() => $t->v, fn(): string => throw new Exception("arrow")];
foreach ($calls as $call) {
    try { $call(); } catch (Exception $e) { echo $e->getMessage(), "\n"; }
}
var_dump((new ReflectionProperty('T', 'a'))->isVirtual(), (new ReflectionProperty('T', 'v'))->isVirtual());
"##);
    assert_eq!(out, r##"ga
sa
gv
arrow
bool(false)
bool(true)
"##);
}

/// `$value::class` on `mixed` names the object or raises the engine's `TypeError`.
#[test]
fn test_class_name_of_a_mixed_value() {
    let out = compile_and_run(r##"<?php
function k(mixed $m): void {
    try { echo $m::class, "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
foreach ([new stdClass, 1, "s", null, [1], 1.5, function () {}] as $m) { k($m); }
"##);
    assert_eq!(out, r##"stdClass
Cannot use "::class" on int
Cannot use "::class" on string
Cannot use "::class" on null
Cannot use "::class" on array
Cannot use "::class" on float
Closure
"##);
}

/// `static` names the reflected class for `invoke()`, the declaring one for `getClosure()`.
#[test]
fn test_reflected_static_call_keeps_the_class_it_was_looked_up_in() {
    let out = compile_and_run(r##"<?php
class A { public static function b() { return static::class; } protected static function q() { return static::class . 'q'; } }
class B extends A {}
class C extends B { public static function b() { return 'c' . parent::b(); } }
foreach (['A', 'B', 'C'] as $c) {
    foreach (['b', 'q'] as $n) {
        $m = new ReflectionMethod($c, $n);
        echo $m->class, ' ', $m->invoke(null), ' ', $m->invokeArgs(null, []), ' ', $m->getClosure()(), "\n";
    }
}
echo ReflectionMethod::createFromMethodName('b::b')->invoke(null), "\n";
"##);
    assert_eq!(out, r##"A A A A
A Aq Aq Aq
A B B A
A Bq Bq Aq
C cC cC cC
A Cq Cq Aq
B
"##);
}

/// Internal parameters report the constant php-src writes as their default.
#[test]
fn test_internal_defaults_name_their_constants() {
    let out = compile_and_run(r##"<?php
foreach (['sort', 'str_pad', 'explode', 'round'] as $f) {
    foreach ((new ReflectionFunction($f))->getParameters() as $p) {
        if ($p->isDefaultValueAvailable() && $p->isDefaultValueConstant()) {
            echo $f, ' ', $p->getName(), ' ', $p->getDefaultValueConstantName(), "\n";
        }
    }
}
$p = (new ReflectionMethod('DateTimeZone', 'listIdentifiers'))->getParameters()[0];
var_dump($p->getDefaultValueConstantName(), $p->getDefaultValue());
echo $p, "\n";
$p = (new ReflectionObject(function ($b = 0) {}))->getMethod('__invoke')->getParameters()[0];
var_dump($p->isOptional(), $p->isDefaultValueAvailable());
"##);
    assert_eq!(out, r##"sort flags SORT_REGULAR
str_pad pad_type STR_PAD_RIGHT
explode limit PHP_INT_MAX
round mode RoundingMode::HalfAwayFromZero
string(17) "DateTimeZone::ALL"
int(2047)
Parameter #0 [ <optional> int $timezoneGroup = DateTimeZone::ALL ]
bool(true)
bool(false)
"##);
}

/// A virtual hooked property has no storage, so no dump lists it.
#[test]
fn test_dumps_leave_out_virtual_properties() {
    let out = compile_and_run(r##"<?php
class V {
    public string $v { get => "x"; }
    protected string $w { get => "y"; }
    public int $b = 1 { get => $this->b; }
    public string $u;
}
$v = new V;
var_dump($v);
print_r($v);
"##);
    assert_eq!(out, r##"object(V)#1 (1) {
  ["b"]=>
  int(1)
  ["u"]=>
  uninitialized(string)
}
V Object
(
    [b] => 1
)
"##);
}

/// `next()` starts a new generator, then resumes it.
#[test]
fn test_next_on_a_new_generator_leaves_its_first_yield() {
    let out = compile_and_run(r##"<?php
function three() { echo "[in]"; yield 1; yield 2; yield 3; }
$g = three(); $g->next(); echo $g->current(), "\n"; $g->next(); echo $g->current(), "\n";
foreach (three() as $x) { echo $x; }
echo "\n";
function one() { yield 1; }
$g = one(); $g->next(); var_dump($g->valid());
"##);
    assert_eq!(out, r##"[in]2
3
[in]123
bool(false)
"##);
}

/// `Foo &$x = null` accepts a call without the argument and a null variable.
#[test]
fn test_null_default_makes_a_by_reference_class_parameter_nullable() {
    let out = compile_and_run(r##"<?php
class Foo { public int $a = 1; }
function f(Foo &$x = null) { if ($x !== null) { $x->a = 5; } }
$q = new Foo; f($q); f(); echo $q->a, "\n";
$n = null; f($n); var_dump($n);
var_dump((new ReflectionFunction('f'))->getParameters()[0]->allowsNull());
"##);
    assert_eq!(out, r##"5
NULL
bool(true)
"##);
}

/// An argument of a wider class reaches a narrower parameter, or raises PHP's `TypeError`.
#[test]
fn test_wider_object_argument_is_checked_when_the_call_runs() {
    let out = compile_and_run(r##"<?php
interface HasArea { function area(): float; }
abstract class Shape {}
class Circle extends Shape implements HasArea {
    public function __construct(public float $r) {}
    function area(): float { return $this->r * 2; }
}
class Square extends Shape {}
class Holder {
    public function __construct(public ?Circle $c = null) {}
    static function s(Circle $c): float { return $c->r; }
}
function make(int $i): ?Shape { return $i === 0 ? null : ($i === 1 ? new Circle(2.5) : new Square); }
function sure(int $i): Shape { return $i === 1 ? new Circle(3.5) : new Square; }
function area(): HasArea { return new Circle(9.5); }
function r(Circle $c): float { return $c->r; }
function n(?Circle $c, int $k = 1): string { return $c === null ? "null" : "circle" . $c->r . $k; }
for ($i = 0; $i < 3; $i++) {
    foreach (['r', 'n', 'new', 'static', 'plain', 'local', 'named'] as $w) {
        try {
            $x = make($i);
            echo $w, $i, ":", match ($w) {
                'r' => r(make($i)),
                'n' => n(make($i), 4),
                'new' => (new Holder(make($i)))->c?->r ?? 'none',
                'static' => Holder::s(make($i)),
                'plain' => r(sure($i)),
                'local' => r($x),
                'named' => n(k: 7, c: make($i)),
            }, "\n";
        } catch (TypeError $e) { echo strstr($e->getMessage(), ', called', true), "\n"; }
    }
}
$s = sure(1);
echo r($s), r($s), n($s), r(area()), "\n";
function named(ReflectionNamedType $t): string { return $t->getName(); }
function z(int $a, int|string $b, $c) {}
foreach ((new ReflectionFunction('z'))->getParameters() as $p) {
    try { echo named($p->getType()), "\n"; } catch (TypeError $e) { echo "TypeError\n"; }
}
"##);
    assert_eq!(out, r##"r0:r(): Argument #1 ($c) must be of type Circle, null given
n0:null
new0:none
static0:Holder::s(): Argument #1 ($c) must be of type Circle, null given
plain0:r(): Argument #1 ($c) must be of type Circle, Square given
local0:r(): Argument #1 ($c) must be of type Circle, null given
named0:null
r1:2.5
n1:circle2.54
new1:2.5
static1:2.5
plain1:3.5
local1:2.5
named1:circle2.57
r2:r(): Argument #1 ($c) must be of type Circle, Square given
n2:n(): Argument #1 ($c) must be of type ?Circle, Square given
new2:Holder::__construct(): Argument #1 ($c) must be of type ?Circle, Square given
static2:Holder::s(): Argument #1 ($c) must be of type Circle, Square given
plain2:r(): Argument #1 ($c) must be of type Circle, Square given
local2:r(): Argument #1 ($c) must be of type Circle, Square given
named2:n(): Argument #1 ($c) must be of type ?Circle, Square given
3.53.5circle3.519.5
int
TypeError
TypeError
"##);
}

/// A dynamic property created through reflection is reported at the caller's line.
#[test]
fn test_prelude_writes_report_the_calling_line() {
    let out = compile_and_run(r##"<?php
class A { public $a; }
#[AllowDynamicProperties] class B { }
$b = new B; $b->dyn = 1;
set_error_handler(function (int $no, string $message, string $file, int $line): bool { echo $message, " @", $line, "\n"; return true; });
$p = new ReflectionProperty($b, 'dyn');
$p->setValue(new B, 1);
$a = new A; @$a->dyn = 1;
$p = new ReflectionProperty($a, 'dyn');
$p->setValue(new A, 1);
function w($p) {
    $p->setValue(new A, 2);
}
w($p);
"##);
    assert_eq!(out, r##"Creation of dynamic property A::$dyn is deprecated @8
Creation of dynamic property A::$dyn is deprecated @10
Creation of dynamic property A::$dyn is deprecated @12
"##);
}

/// `get_declared_classes()` gives the name `ReflectionClass` accepts.
#[test]
fn test_declared_classes_list_anonymous_classes_by_their_php_name() {
    let out = compile_and_run(r##"<?php
$anon = new class { };
foreach (get_declared_classes() as $c) {
    if (str_contains($c, "anonymous")) { var_dump($c === $anon::class, (new ReflectionClass($c))->isAnonymous()); }
}
"##);
    assert_eq!(out, r##"bool(true)
bool(true)
"##);
}

/// `getRawValue()` and `setRawValue()` use the property as the class of the object declares it.
#[test]
fn test_raw_property_access_follows_the_object_class() {
    let out = compile_and_run(r##"<?php
class Base {
    public $v { get => 'computed'; }
    public $w { set { } }
    public $plain = 'base';
}
class Child extends Base {
    public $v { get { echo "[get]"; return $this->v; } set { echo "[set]"; $this->v = $value; } }
    public $plain { get { echo "[get]"; return $this->plain; } set { echo "[set]"; $this->plain = $value; } }
}
foreach (['v', 'plain', 'w'] as $name) {
    foreach ([new Base, new Child] as $object) {
        $p = new ReflectionProperty(Base::class, $name);
        try { $p->setRawValue($object, 1); var_dump($p->getRawValue($object)); } catch (Error $e) { echo $e->getMessage(), "\n"; }
    }
}
#[AllowDynamicProperties] class Bag { }
$bag = new Bag; $bag->x = 1;
$p = new ReflectionProperty($bag, 'x');
var_dump($p->getValue($bag), @$p->getValue(new Bag), @$p->getRawValue(new Bag));
"##);
    assert_eq!(out, r##"Property Base::$v is read-only
int(1)
int(1)
int(1)
Must not write to virtual property Base::$w
Must not write to virtual property Child::$w
int(1)
NULL
NULL
"##);
}

/// A variable a loop rebound to a base object fails the narrower parameter at run time.
#[test]
fn test_object_replaced_by_a_loop_is_checked_when_it_is_passed() {
    let out = compile_and_run(r##"<?php
class Base {}
class D extends Base { public int $n = 5; public function __destruct() { echo "[d]"; } }
function needD(D $x): void { echo $x->n, "\n"; }
function run(Base $item, bool $throw): void {
    $e = new D();
    try { foreach ([$item] as $e) { if ($throw) { throw new Exception('t'); } } } catch (Exception $c) { }
    try { needD($e); } catch (TypeError $t) { echo get_class($t), "\n"; }
}
run(new Base, true); run(new Base, false); run(new D, true);
function late(): void {
    $e = new D();
    try { foreach ([new Base()] as $e) { throw new Exception('t'); } } catch (Exception $c) { needD($e); }
}
try { late(); } catch (TypeError $t) { echo "late\n"; }
"##);
    assert_eq!(out, r##"[d]TypeError
[d]TypeError
[d]5
[d][d]late
"##);
}

/// A write by name checks a `Closure` property, as one through its reflector does.
#[test]
fn test_closure_property_takes_a_value_known_at_run_time() {
    let out = compile_and_run(r##"<?php
class Box { public ?Closure $cb = null; public Closure $strict; public int $n = 0; }
function w(object $o, string $p, mixed $v): void { $o->$p = $v; }
$b = new Box; $f = fn($x) => $x + 1;
w($b, 'strict', $f); echo ($b->strict)(2), "\n";
try { w($b, 'strict', 5); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
w($b, 'cb', $f); echo ($b->cb)(2), "\n"; w($b, 'cb', null); var_dump($b->cb);
w($b, 'n', 7); echo $b->n, "\n";
for ($i = 0; $i < 3; $i++) { (new ReflectionProperty(Box::class, 'strict'))->setValue($b, fn($x) => $x * 2); }
echo ($b->strict)(4), "\n";
"##);
    assert_eq!(out, r##"3
Cannot assign int to property Box::$strict of type Closure
3
NULL
7
8
"##);
}

/// A reference reflector keeps the referenced cell alive, not the array it was found in.
#[test]
fn test_reflection_reference_releases_the_source_array() {
    let out = compile_and_run(
        r##"<?php
class D { function __destruct(){ echo "D gone\n"; } }
function f(){ $x = 1; $a = [&$x, new D]; $r = ReflectionReference::fromArrayElement($a, 0); unset($a); echo "after unset\n"; $id=$r->getId(); $b=[&$x]; var_dump($id === ReflectionReference::fromArrayElement($b,0)->getId()); unset($r); echo "end\n"; }
f();
"##,
    );
    assert_eq!(out, r##"D gone
after unset
bool(true)
end
"##);
}

/// Static variables declared in the branches of a `switch` are listed in source order.
#[test]
fn test_reflection_lists_static_variables_of_switch_branches() {
    let out = compile_and_run(
        r##"<?php
function f($n) {
    switch ($n) {
        case 1: static $a = 1; ++$a;
        default: static $b = 5; ++$b;
        case 2: static $c = 7;
    }
}
f($argc);
print_r((new ReflectionFunction('f'))->getStaticVariables());
"##,
    );
    assert_eq!(
        out,
        r##"Array
(
    [a] => 2
    [b] => 6
    [c] => 7
)
"##
    );
}

/// Reflection methods warn only in the PHP versions that deprecate them.
#[test]
fn test_reflection_deprecations_follow_the_php_version() {
    use elephc::php_version::PhpVersion;
    let source = r##"<?php
set_error_handler(function (int $level, string $message) { echo 'notice=', $message, "\n"; return true; });
class P { public $p = 1; public int $q; public static $s = 1; private function m() {} }
$method = new ReflectionMethod('P', 'm');
$method->setAccessible(true);
$property = new ReflectionProperty('P', 'p');
$property->setAccessible(true);
var_dump((new ReflectionClass('P'))->getConstant('NONE'));
var_dump((new ReflectionProperty('P', 'q'))->getDefaultValue());
(new ReflectionProperty('P', 's'))->setValue(2);
echo P::$s, "\n", (new ReflectionMethod('P::m'))->name, "\n";
foreach (['ReflectionMethod', 'ReflectionProperty'] as $class) {
    $method = new ReflectionMethod($class, 'setAccessible');
    var_dump($method->isDeprecated(), count($method->getAttributes()));
}
"##;
    // (profile, notices, whether `setAccessible()` is deprecated)
    for (profile, notices, deprecated) in
        [(PhpVersion::Php82, 0, false), (PhpVersion::Php83, 1, false), (PhpVersion::Php84, 2, false), (PhpVersion::Php85, 6, true)]
    {
        let out = compile_and_run_with_php_version(source, profile);
        assert_eq!(out.matches("notice=").count(), notices, "{profile:?}: {out}");
        let flag = if deprecated { "bool(true)\nint(1)\n" } else { "bool(false)\nint(0)\n" };
        assert!(out.ends_with(&flag.repeat(2)), "{profile:?}: {out}");
    }
}

/// Fibers, generators and attributes written in an included file report that file.
#[test]
fn test_reflected_positions_name_the_included_file() {
    let library = r##"<?php
#[Attribute]
class Tag { function __construct(public int $n) { if ($n > 5) { throw new Exception('big'); } } }
#[Tag(9)]
class Big {}
#[Tag('x')]
class Bad {}
function pause(int $n) {
    return Fiber::suspend($n);
}
function outer_gen() { yield 1;
    yield from inner_gen(); }
function inner_gen() {
    yield 2; }
"##;
    let main = r##"<?php
require __DIR__ . '/lib/live.php';
function names(array $trace): string {
    $out = [];
    foreach ($trace as $f) { $out[] = local($f['function']) . '@' . local($f['file'] ?? '-') . ':' . ($f['line'] ?? '-'); }
    return implode(' ', $out);
}
function local(?string $file): string { return str_replace(__DIR__ . '/', '', (string) $file); }
$fiber = new Fiber(function () {
    pause(1);
    Fiber::suspend(2); });
$fiber->start();
$r = new ReflectionFiber($fiber);
echo local($r->getExecutingFile()), ':', $r->getExecutingLine(), ' ', names($r->getTrace()), "\n";
$fiber->resume();
echo local($r->getExecutingFile()), ':', $r->getExecutingLine(), ' ', names($r->getTrace()), "\n";
$g = outer_gen();
$r = new ReflectionGenerator($g);
echo names($r->getTrace()), ' ', $r->getFunction()->getName(), "\n";
$g->next();
echo names($r->getTrace()), ' ', local($r->getExecutingFile()), "\n";
foreach (['Big', 'Bad'] as $class) {
    try { (new ReflectionClass($class))->getAttributes()[0]->newInstance(); }
    catch (Throwable $e) { echo local($e->getMessage()), ' ', names($e->getTrace()), "\n"; }
}
"##;
    let out = compile_and_run_files(&[("test.php", main), ("lib/live.php", library)], "test.php");
    assert_eq!(
        out,
        r##"lib/live.php:9 suspend@lib/live.php:9 pause@test.php:10 {closure:test.php:9}@-:-
test.php:11 suspend@test.php:11 {closure:test.php:9}@-:-
outer_gen@-:- outer_gen
inner_gen@lib/live.php:12 outer_gen@-:- lib/live.php
big __construct@lib/live.php:4 newInstance@test.php:23
Tag::__construct(): Argument #1 ($n) must be of type int, string given, called in lib/live.php on line 6 __construct@lib/live.php:6 newInstance@test.php:23
"##
    );
}

/// A running generator's trace lists the generators it delegates to, never the functions it calls.
#[test]
fn test_generator_trace_of_a_running_generator_leaves_out_its_calls() {
    let out = compile_and_run(
        r##"<?php
function names(array $t): string { $o = []; foreach ($t as $f) { $o[] = ($f['class'] ?? '') . ($f['type'] ?? '') . $f['function'] . ':' . ($f['line'] ?? '-'); } return implode(' ', $o); }
function inspect($g) { echo names((new ReflectionGenerator($g))->getTrace()), "\n"; }
class K { static function deep($g) {
    inspect($g); } }
function g() {
    global $me;
    inspect($me);
    yield 1;
    K::deep($me);
    yield from h();
}
function h() {
    global $me;
    K::deep($me);
    echo names((new ReflectionGenerator($me))->getTrace()), "\n";
    yield 2;
}
function outer($g) { inspect($g); }
function run($g) { $g->current(); $g->next(); $g->next(); }
$me = g(); run($me);
$me = g(); outer($me); $me->current(); outer($me);
"##,
    );
    assert_eq!(
        out,
        r##"g:-
g:-
h:11 g:-
h:11 g:-
g:-
g:-
g:-
"##
    );
}

/// Reading the stack or the position of a fiber through its reflector keeps no reference to it.
#[test]
fn test_reflected_fiber_is_released() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
function pause(int $n): int { return Fiber::suspend($n) + 1; }
$fiber = new Fiber(function () {
    $r = new ReflectionFiber(Fiber::getCurrent());
    echo $r->getExecutingLine(), count($r->getTrace());
    pause(1);
});
$fiber->start();
echo count((new ReflectionFiber($fiber))->getTrace(0)), "\n";
$fiber->resume(1);
"##,
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert_eq!(out.stdout, "523\n");
}

/// Reading statics never runs an initializer with a call in it, wherever the call is.
#[test]
fn test_reflection_static_variables_leave_nested_calls_to_the_function() {
    let out = compile_and_run_with_heap_debug(r##"<?php
function make() { echo "make\n"; return 7; }
function pick($seed = null) { static $x = $seed ?? make(); return $x; }
function arr() { static $x = [1, make()]; return $x[1]; }
function assoc() { static $x = ['a' => 1, 'b' => make()]; return $x['b']; }
function tern() { static $x = PHP_INT_SIZE == 8 ? make() : 0; return $x; }
function plain() { static $x = 3 + 4; return $x; }
foreach (['pick', 'arr', 'assoc', 'tern', 'plain'] as $f) { echo $f, "\n"; var_dump((new ReflectionFunction($f))->getStaticVariables()); }
var_dump(pick(5), arr(), assoc(), tern(), plain());
var_dump((new ReflectionFunction('pick'))->getStaticVariables());
"##);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert_eq!(out.stdout, r##"pick
array(1) {
  ["x"]=>
  NULL
}
arr
array(1) {
  ["x"]=>
  NULL
}
assoc
array(1) {
  ["x"]=>
  NULL
}
tern
array(1) {
  ["x"]=>
  NULL
}
plain
array(1) {
  ["x"]=>
  int(7)
}
make
make
make
int(5)
int(7)
int(7)
int(7)
int(7)
array(1) {
  ["x"]=>
  int(5)
}
"##);
}

/// Reflection reports the initializers PHP evaluates while compiling, and null for the others.
#[test]
fn test_reflection_static_variables_follow_compile_time_evaluation() {
    let out = compile_and_run(r##"<?php
class Base { const B = 2; }
class K extends Base {
    const X = 5; const Y = [1, 2]; const Z = FOO;
    function own() { static $a = self::X; static $b = self::Y; static $c = self::class . parent::class; static $d = K::X + 1; static $e = Base::B; static $f = ReflectionMethod::IS_FINAL; }
    function literal() { static $a = null ?? 4; static $b = 0 ?: 6; static $c = [...[1, 2], 'k' => 3]; static $d = (int) "12"; static $e = [1, 2][1]; static $f = M_PI > 3; static $g = [self::X => K::class]; }
    function later() { static $a = FOO; static $b = 'a' . FOO; static $c = self::Z; static $d = self::LAST; static $e = Other::X; static $f = static::class; static $g = E::A; }
    const LAST = 8;
}
class Other { const X = 9; }
enum E: int { case A = 1; }
const FOO = 3;
foreach (['own', 'literal', 'later'] as $m) { echo json_encode((new ReflectionMethod('K', $m))->getStaticVariables()), "\n"; }
(new K)->later();
echo json_encode((new ReflectionMethod('K', 'later'))->getStaticVariables()), "\n";
"##);
    assert_eq!(out, r##"{"a":5,"b":[1,2],"c":"KBase","d":6,"e":2,"f":32}
{"a":4,"b":6,"c":{"0":1,"1":2,"k":3},"d":12,"e":2,"f":true,"g":{"5":"K"}}
{"a":null,"b":null,"c":null,"d":null,"e":null,"f":null,"g":null}
{"a":3,"b":"a3","c":3,"d":8,"e":9,"f":"K","g":1}
"##);
}

/// A generator that has not started already has its receiver and the arguments it was created with.
#[test]
fn test_reflection_generator_describes_a_generator_that_has_not_started() {
    let out = compile_and_run_with_heap_debug(r##"<?php
class Box { public function __construct(public $v) {} public function __destruct() { echo "~{$this->v} "; } }
interface HasRun { function run(string $a, ?Box $b = null); }
trait T { function viaTrait(string $s) { yield $s; } }
class P implements HasRun { use T; public int $id = 1;
  function run(string $a, ?Box $b = null) { yield $a; }
  private function hidden(float $f, bool ...$flags) { yield $f; }
  function make() { return $this->hidden(1.5, true, false); }
  static function st(iterable $i, callable $c) { yield 1; }
  function __invoke(int|string $u) { yield $u; } }
class Q extends P { public int $id = 2; }
function named(int $a = 1, int $b = 2, int ...$rest) { yield $a; }
function secret($user, #[SensitiveParameter] $pw) { yield $user; }
function refs(string &$s, array &$a) { yield $s; }
function outer($x) { yield from named($x); }
function txt($v) { if ($v instanceof SensitiveParameterValue) return 'SENS:' . $v->getValue(); if ($v instanceof Closure) return 'closure'; if ($v instanceof Box) return "Box{$v->v}"; return is_array($v) ? '[' . implode(',', array_map('txt', $v)) . ']' : var_export($v, true); }
function show($label, $g, $options = 1) { $r = new ReflectionGenerator($g); $t = $r->getThis(); echo $label, ': ', $t === null ? 'null' : get_class($t), ' ';
  foreach ($r->getTrace($options) as $e) { echo $e['class'] ?? '-', $e['type'] ?? ' ', str_contains($e['function'], '{closure') ? 'closure' : $e['function'], ' ', isset($e['args']) ? txt($e['args']) : 'noargs', isset($e['object']) ? ' obj' : '', ' keys=', implode(',', array_keys($e)); } echo "\n"; }
$p = new P; $q = new Q; $s = 'str'; $a = [1, 2]; $n = null; $k = 5;
show('method', $p->run('x')); show('method2', $p->run('x', new Box(1))); show('inherited', $q->run('y', null)); show('trait', $q->viaTrait('tt'));
show('private', $q->make()); show('static', Q::st([1], 'strlen')); show('invoke', $p('u'));
show('named', named(b: 7)); show('named2', named()); show('rest', named(1, 2, 3, 4)); show('unpack', named(...[9, 8, 7]));
show('secret', secret('me', 'pw'));
$g = refs($s, $a); show('refs', $g); $s .= '!'; $a[] = 3; show('refs changed', $g); echo $g->current(), "\n"; show('refs run', $g);
show('ignore', $p->run('x'), 2); show('ignore+obj', $p->run('x'), 3); show('none', $p->run('x'), 0);
show('closure', (function ($a, ...$r) use ($k) { yield $k; })(1, 2)); show('static closure', (static function ($a) use (&$k) { yield $k; })(new Box(2)));
show('fcc', ($q->run(...))('fcc')); show('delegating', outer(3)); $g = outer(3); $g->current(); show('delegated', $g);
$g = $p->run('kept', new Box(3)); $r = new ReflectionGenerator($g); $o = $r->getThis(); $tr = $r->getTrace(); unset($g, $r); echo "freed? "; unset($tr); echo $o === $p ? "same\n" : "other\n";
$g = named(1); foreach ($g as $_); try { (new ReflectionGenerator($g))->getThis(); } catch (ReflectionException $e) { echo $e->getMessage(), "\n"; }
$g = $p->run('later'); $r = new ReflectionGenerator($g); $r->getTrace(); echo $g->current(), ' '; $g->next(); var_dump($g->valid());
"##);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert_eq!(out.stdout, r##"method: P P->run ['x'] obj keys=function,class,object,type,args
method2: P P->run ['x',Box1] obj keys=function,class,object,type,args
~1 inherited: Q P->run ['y',NULL] obj keys=function,class,object,type,args
trait: Q P->viaTrait ['tt'] obj keys=function,class,object,type,args
private: Q P->hidden [1.5,true,false] obj keys=function,class,object,type,args
static: null P::st [[1],'strlen'] keys=function,class,type,args
invoke: P P->__invoke ['u'] obj keys=function,class,object,type,args
named: null - named [1,7] keys=function,args
named2: null - named [] keys=function,args
rest: null - named [1,2,3,4] keys=function,args
unpack: null - named [9,8,7] keys=function,args
secret: null - secret ['me',SENS:pw] keys=function,args
refs: null - refs ['str',[1,2]] keys=function,args
refs changed: null - refs ['str!',[1,2,3]] keys=function,args
str!
refs run: null - refs ['str!',[1,2,3]] keys=function,args
ignore: P P->run noargs keys=function,class,type
ignore+obj: P P->run noargs obj keys=function,class,object,type
none: P P->run ['x'] keys=function,class,type,args
closure: null - closure [1,2] keys=function,args
static closure: null - closure [Box2] keys=function,args
~2 fcc: Q P->run ['fcc'] obj keys=function,class,object,type,args
delegating: null - outer [3] keys=function,args
delegated: null - named [3] keys=file,line,function,args- outer [3] keys=function,args
freed? ~3 same
Cannot fetch information from a closed Generator
later bool(false)
"##);
}

/// Reading the receiver of a bound closure's frame leaves the closure its own reference.
#[test]
fn test_backtrace_of_a_bound_closure_keeps_its_receiver_alive() {
    let out = compile_and_run_with_heap_debug(r##"<?php
class Loud { public function __construct(public string $n) {} public function __destruct() { echo "~{$this->n} "; }
  function cl() { return function ($x) { $o = debug_backtrace()[0]['object']; unset($o); $o = debug_backtrace()[0]['object']; return $this->n . $o->n . $x; }; } }
$l = new Loud('a'); $f = $l->cl(); echo $f(1), $f(2), "\n"; unset($l); echo $f(3), "\n"; unset($f); echo "|\n";
"##);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert_eq!(out.stdout, r##"aa1aa2
aa3
~a |
"##);
}

/// `getFunction()` of a generator made by a closure reflects that very closure.
#[test]
fn test_reflection_generator_function_is_the_closure_that_was_called() {
    let out = compile_and_run_with_heap_debug(r##"<?php
class C { public $id = 7; function g($k) { return function ($x = 1) use ($k) { static $s = 3; yield $k; yield $this->id; }; } }
function named() { yield 1; }
$o = new C; $c = $o->g(5); $g = $c(2);
function show($g, $o, $c) { $f = (new ReflectionGenerator($g))->getFunction(); var_dump($f::class, $f->isClosure(), $f->getClosureThis() === $o, $f->getClosureUsedVariables(), $f->getStaticVariables());
  $h = $f->getClosure(); var_dump($h === $c); foreach ($h(1) as $v) echo $v, ','; echo "\n"; }
show($g, $o, $c); $g->current(); var_dump((new ReflectionGenerator($g))->getFunction()->getClosure() === $c);
$f = (new ReflectionGenerator(named()))->getFunction(); var_dump($f->isClosure(), $f->getName());
$g2 = (function () { yield 1; })(); $f = (new ReflectionGenerator($g2))->getFunction(); var_dump($f->isClosure());
$g3 = (function () { yield 1; })->bindTo($o, C::class)(); $f = (new ReflectionGenerator($g3))->getFunction(); var_dump($f->isClosure(), $f->getClosureThis() === $o);
"##);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert_eq!(out.stdout, r##"string(18) "ReflectionFunction"
bool(true)
bool(true)
array(0) {
}
array(2) {
  ["k"]=>
  int(5)
  ["s"]=>
  int(3)
}
bool(true)
5,7,
bool(true)
bool(false)
string(5) "named"
bool(true)
bool(true)
bool(true)
"##);
}

/// Every Closure object counts, first-class callables included; string and array callables do not.
#[test]
fn test_reflection_generator_function_of_every_callable_form() {
    let out = compile_and_run_with_heap_debug(r##"<?php
class C { function m() { yield 1; } static function s() { yield 2; } }
function n() { yield 3; }
$o = new C;
foreach ([$o->m(...), Closure::fromCallable('C::s'), n(...), 'n', [$o, 'm']] as $c) { $f = (new ReflectionGenerator($c()))->getFunction(); echo $f::class, ' ', $f->getName(), ' ', json_encode($f->isClosure()), "\n"; }
"##);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert_eq!(out.stdout, r##"ReflectionFunction m true
ReflectionFunction s true
ReflectionFunction n true
ReflectionFunction n false
ReflectionMethod m false
"##);
}

/// However the closure is called, its generator keeps it alive, also in a cycle.
#[test]
fn test_generator_owns_the_closure_that_created_it() {
    let out = compile_and_run_with_heap_debug(r##"<?php
class D { public $n; function __construct($n) { $this->n = $n; } function __destruct() { echo "~{$this->n} "; } }
function who($g) { $f = (new ReflectionGenerator($g))->getFunction(); return $f; }
$k = 3; $d = function () use ($k) { yield $k; }; $g = $d(); var_dump(who($g)->getClosure() === $d);
$g = call_user_func($d); var_dump(who($g)->getClosure() === $d);
$g = call_user_func_array($d, []); var_dump(who($g)->getClosure() === $d);
$g = (function () use ($k) { yield $k; })(); var_dump(who($g)->getClosureUsedVariables());
$g = (fn() => yield 5)(); var_dump(who($g)->isClosure()); echo $g->current(), "\n";
function refgen(array &$a) { foreach ($a as $v) yield $v; }
$arr = [1, 2]; $c = refgen(...); foreach ($c($arr) as $v) echo $v; echo json_encode($arr), "\n";
$inner = function () { yield 1; yield 2; }; $outer = function () use ($inner) { foreach ($inner() as $x) yield $x; }; $g = $outer(); foreach ($g as $v) { echo $v, who($g)->getClosure() === $outer ? 'y' : 'n'; } echo "\n";
$o = new D('o'); $c = function () use ($o) { yield 1; }; $g = $c(); unset($c, $o); echo "alive "; $h = who($g)->getClosure(); unset($g); echo "held "; foreach ($h() as $v) echo $v; unset($h); echo "end\n";
function cyc() { $o = new D('cycle'); $c = function () use (&$g, $o) { yield $g; }; $g = $c(); }
cyc(); gc_collect_cycles(); echo "collected\n";
$st = function () { static $n = 0; $n++; yield $n; }; foreach ([1, 2] as $_) foreach ($st() as $v) echo $v; echo json_encode(who($st())->getStaticVariables()), "\n";
class I { function __invoke() { yield 1; } static function s() { yield 2; } } $f = who((new I)()); echo $f::class, $f->getName(), "\n"; $f = who((I::s(...))()); echo $f::class, $f->getName(), "\n"; $m = 's'; $f = who(I::$m()); echo $f::class, $f->getName(), "\n";
array_map(function ($x) use ($k) { yield $x + $k; }, [1, 2])[1]->current() === 5 and print("mapped\n");
"##);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert_eq!(out.stdout, r##"bool(true)
bool(true)
bool(true)
array(0) {
}
bool(true)
5
12[1,2]
1y2y
alive held 1~o end
~cycle collected
12{"n":2}
ReflectionMethod__invoke
ReflectionFunctions
ReflectionMethods
mapped
"##);
}

/// Rebinding, `call()` and method closures are found with their receiver.
#[test]
fn test_reflection_generator_function_of_bound_closures() {
    let out = compile_and_run_with_heap_debug(r##"<?php
class M { public $l = [1, 2]; function each() { foreach ($this->l as $k => $_) yield $this->l[$k]; } }
$m = new M; $e = $m->each(...); foreach ($e() as $v) echo $v; echo "\n";
echo (new ReflectionGenerator($e()))->getFunction()->isClosure() ? "y\n" : "n\n";
$b = function () { yield $this->l[1]; }; $g = Closure::bind($b, $m, M::class)(); $f = (new ReflectionGenerator($g))->getFunction(); echo $f->getClosureThis() === $m ? 'y' : 'n', $f->getClosureScopeClass()->name, "\n";
$g = $b->call($m); echo $g->current(), (new ReflectionGenerator($g))->getFunction()->getClosureThis() === $m ? 'y' : 'n', "\n";
"##);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert_eq!(out.stdout, r##"12
y
yM
2y
"##);
}

/// PHP reports no used variables for a closure that is a generator.
#[test]
fn test_generator_closures_report_no_used_variables() {
    let out = compile_and_run_with_heap_debug(r##"<?php
$k = 1; $j = 2;
var_dump((new ReflectionFunction(function () use ($k, &$j) { yield $k; }))->getClosureUsedVariables());
var_dump((new ReflectionFunction(function ($a, $b = 2) use ($k) { yield $k; }))->getClosureUsedVariables());
var_dump((new ReflectionFunction(fn() => yield $k))->getClosureUsedVariables());
var_dump((new ReflectionFunction(function ($a, $b = 2) use ($k) { return $k; }))->getClosureUsedVariables());
"##);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert_eq!(out.stdout, r##"array(0) {
}
array(0) {
}
array(0) {
}
array(1) {
  ["k"]=>
  int(1)
}
"##);
}

/// A closure called through its descriptor may hold a raw null where a receiver would be.
#[test]
fn test_backtrace_of_a_closure_without_a_receiver_has_no_object() {
    let out = compile_and_run_with_heap_debug(r##"<?php
class A { function m($c) { return $c(1); } }
function t() { $t = debug_backtrace()[0]; return isset($t['object']) ? 'object' : 'none'; }
$c = function ($x) { $t = debug_backtrace()[0]; return $t['function'][0] . (isset($t['object']) ? 'object' : 'none') . implode(',', array_keys($t)); };
echo $c(1), "\n", call_user_func($c, 2), "\n", (new A)->m($c), "\n";
$s = static function () { return count(debug_backtrace()[0]); }; echo $s(), call_user_func($s), "\n";
"##);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert_eq!(out.stdout, r##"{nonefile,line,function,args
{nonefile,line,function,args
{nonefile,line,function,args
44
"##);
}

/// A static its function uses as a reference lives in a cell of its own. `getStaticVariables()`
/// reads that cell, runs a constant initializer before the first call and leaves any other one to
/// the function.
#[test]
fn test_reflection_reads_statics_used_as_references() {
    let out = compile_and_run_with_heap_debug(r##"<?php
function made() { echo "[made]"; return "m"; }
function counts($p) { static $a = 1, $n = null, $l = []; $r = &$a; $r++; $q = &$l; $q[] = $p; $m = &$n; $m = $p; return $a; }
function lazy($p) { static $o = made(); static $k = strtoupper($p); $r = &$o; $s = &$k; $r .= "!"; return "$o$k"; }
class K { static function next() { static $c = 10; $r = &$c; $r += 5; return $c; } }
function show($function) { echo json_encode($function->getStaticVariables()), "\n"; }
$bump = function ($x) { static $t = [0]; $r = &$t; $r[] = $x; return count($t); };
foreach ([new ReflectionFunction('counts'), new ReflectionFunction('lazy'), new ReflectionMethod('K', 'next'), new ReflectionFunction($bump)] as $function) show($function);
echo counts("a"), counts("b"), lazy("w"), lazy("z"), K::next(), $bump(4), "\n";
foreach ([new ReflectionFunction('counts'), new ReflectionFunction('lazy'), new ReflectionMethod('K', 'next'), new ReflectionFunction($bump)] as $function) show($function);
echo counts("c"), lazy("y"), K::next(), $bump(5), "\n";
"##);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, r##"{"a":1,"n":null,"l":[]}
{"o":null,"k":null}
{"c":10}
{"t":[0]}
23[made]m!Wm!!W152
{"a":3,"n":"b","l":["a","b"]}
{"o":"m!!","k":"W"}
{"c":15}
{"t":[0,4]}
4m!!!W203
"##);
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}
