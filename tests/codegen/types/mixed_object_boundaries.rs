//! Purpose:
//! Regression coverage for issue #2309: a `mixed` or `object|null` value reaching a return,
//! parameter or typed property declared as a class, interface, `object` or nullable/union of
//! those compiles, and PHP's runtime check throws its exact `TypeError`.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every fixture mixes values that pass with values that fail, so both the accepted edge
//!   (the object arrives intact) and the rejected edge (PHP's message) are asserted.
//! - Argument messages end in `called in <file> on line N`; the fixtures keep the line and
//!   drop the temporary path, so `ELEPHC_PHP_CHECK=1` compares them with php byte for byte.

use super::*;

/// Issue #2526: generic object storage preserves a Closure's tag, identity and callable payload.
#[test]
fn test_mixed_closure_survives_generic_object_boundaries() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
final class Holder {
    public object $value;
    public static object $shared;
}
final class GenericPropertyTarget { public string $marker = 'property'; }
function relay_object(object $value): object { return $value; }
function widen_object(object $value): object|false { return $value; }
function identity_mixed(mixed $value): mixed { return $value; }
function invoke_mixed(mixed $callable, int $value): int { return $callable($value); }
function read_generic_property(object $value): string { return $value->marker; }
function read_nullable_generic_property(?object $value): string { return $value?->marker ?? 'null'; }
$ordinary = new stdClass();
$ordinaryReturned = relay_object($ordinary);
$holder = new Holder();
$holder->value = $ordinary;
Holder::$shared = $ordinary;
echo get_class($ordinaryReturned), '|', get_class($holder->value), '|',
    get_class(Holder::$shared), "\n";
echo (int) ($ordinaryReturned === $ordinary), '|', (int) ($holder->value === $ordinary), '|',
    (int) (Holder::$shared === $ordinary), "\n";
echo read_generic_property(new GenericPropertyTarget()), '|',
    read_nullable_generic_property(new GenericPropertyTarget()), "\n";
$ordinaryWeak = WeakReference::create(identity_mixed($ordinary));
echo get_class($ordinaryWeak->get()), '|', (int) ($ordinaryWeak->get() === $ordinary), "\n";
unset($ordinaryWeak, $ordinaryReturned, $holder, $ordinary);
$closure = fn(int $value): int => $value + 1;
$mixed = identity_mixed($closure);
$returned = relay_object($mixed);
$returnedFromUnion = relay_object(widen_object($closure));
$holder = new Holder();
$holder->value = $mixed;
Holder::$shared = $mixed;
echo get_class($returned), '|', get_class($holder->value), '|', get_class(Holder::$shared), "\n";
echo (int) ($returned === $closure), '|', (int) ($holder->value === $closure), '|',
    (int) (Holder::$shared === $closure), "\n";
$instanceCall = $holder->value;
$staticCall = Holder::$shared;
echo invoke_mixed($returned, 1), '|', invoke_mixed($instanceCall, 2), '|',
    invoke_mixed($staticCall, 3), "\n";
echo get_class($returnedFromUnion), '|', (int) ($returnedFromUnion === $closure), '|',
    invoke_mixed($returnedFromUnion, 4), "\n";
echo (int) (spl_object_id($returned) === spl_object_id($closure)), '|',
    (int) (spl_object_hash($returned) === spl_object_hash($closure)), "\n";
$closureWeak = WeakReference::create($mixed);
echo get_class($closureWeak->get()), '|', (int) ($closureWeak->get() === $closure), '|',
    invoke_mixed($closureWeak->get(), 5), "\n";
unset($closureWeak, $returned, $returnedFromUnion, $instanceCall, $staticCall, $holder, $mixed, $closure);
"#,
    );
    assert_eq!(
        out.stdout,
        "stdClass|stdClass|stdClass\n1|1|1\nproperty|property\nstdClass|1\nClosure|Closure|Closure\n1|1|1\n2|3|4\nClosure|1|5\n1|1\nClosure|1|6\n",
        "{}",
        out.stderr
    );
    assert!(out.success, "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A closure loaded from an eval-visible Mixed local transfers its owner into object boxing.
#[test]
fn test_mixed_closure_object_argument_releases_eval_visible_owner() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function accept_object(object $value): void {}
$captured = str_repeat('c', 30);
$closure = fn(): string => $captured;
$weak = WeakReference::create($closure);
accept_object($closure);
unset($closure);
echo $weak->get() === null ? 'dead' : 'live';
unset($weak, $captured);
gc_collect_cycles();
$source = '; // ' . $argc;
eval($source);
"#,
    );
    assert_eq!(out.stdout, "dead", "{}", out.stderr);
    assert!(out.success, "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Issue #2309 repro: an array element read (`mixed`) returned from `?Timer`, as revolt's
/// `TimerQueue::extract()` does.
#[test]
fn test_mixed_array_element_returns_through_a_nullable_class_return() {
    let out = compile_and_run(
        r#"<?php
final class Timer { public function __construct(public readonly string $id) {} }

final class TimerQueue {
    /** @var array<int, Timer> */
    private array $timers = [];
    public function add(Timer $t): void { $this->timers[] = $t; }
    public function extract(): ?Timer {
        $t = $this->timers[0] ?? null;
        return $t;
    }
}
$q = new TimerQueue(); $q->add(new Timer('a'));
echo $q->extract()?->id, "\n";
"#,
    );
    assert_eq!(out, r#"a
"#);
}

/// A `mixed` value returned from class, interface, `object`, nullable, union, `static` and
/// `self` declarations: matching values pass, others throw PHP's `Return value` `TypeError`.
#[test]
fn test_mixed_reaches_class_like_returns_with_runtime_type_errors() {
    let out = compile_and_run(
        r#"<?php
interface Shape { public function name(): string; }
final class Sq implements Shape { public function name(): string { return "sq"; } }
final class Tri implements Shape { public function name(): string { return "tri"; } }
class Base {
    public static function make(mixed $m): static { return $m; }
    public function me(mixed $m): self { return $m; }
}
final class Child extends Base {}
final class R {
    public static function cls(mixed $m): Sq { return $m; }
    public static function ifc(mixed $m): Shape { return $m; }
    public static function obj(mixed $m): object { return $m; }
    public static function nul(mixed $m): ?Sq { return $m; }
    public static function uni(mixed $m): Sq|Tri|null { return $m; }
}
function show(mixed $v): string { return $v === null ? "null" : get_class($v); }
$cases = [new Sq(), new Tri(), new Child(), new Base(), 7, null];
foreach ($cases as $m) {
    try { echo show(R::cls($m)), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { echo show(R::ifc($m)), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { echo show(R::obj($m)), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { echo show(R::nul($m)), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { echo show(R::uni($m)), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { echo show(Child::make($m)), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { echo show((new Child())->me($m)), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
"#,
    );
    assert_eq!(out, r#"Sq
Sq
Sq
Sq
Sq
Base::make(): Return value must be of type Child, Sq returned
Base::me(): Return value must be of type Base, Sq returned
R::cls(): Return value must be of type Sq, Tri returned
Tri
Tri
R::nul(): Return value must be of type ?Sq, Tri returned
Tri
Base::make(): Return value must be of type Child, Tri returned
Base::me(): Return value must be of type Base, Tri returned
R::cls(): Return value must be of type Sq, Child returned
R::ifc(): Return value must be of type Shape, Child returned
Child
R::nul(): Return value must be of type ?Sq, Child returned
R::uni(): Return value must be of type Sq|Tri|null, Child returned
Child
Child
R::cls(): Return value must be of type Sq, Base returned
R::ifc(): Return value must be of type Shape, Base returned
Base
R::nul(): Return value must be of type ?Sq, Base returned
R::uni(): Return value must be of type Sq|Tri|null, Base returned
Base::make(): Return value must be of type Child, Base returned
Base
R::cls(): Return value must be of type Sq, int returned
R::ifc(): Return value must be of type Shape, int returned
R::obj(): Return value must be of type object, int returned
R::nul(): Return value must be of type ?Sq, int returned
R::uni(): Return value must be of type Sq|Tri|null, int returned
Base::make(): Return value must be of type Child, int returned
Base::me(): Return value must be of type Base, int returned
R::cls(): Return value must be of type Sq, null returned
R::ifc(): Return value must be of type Shape, null returned
R::obj(): Return value must be of type object, null returned
null
null
Base::make(): Return value must be of type Child, null returned
Base::me(): Return value must be of type Base, null returned
"#);
}

/// A `mixed` argument bound to class, interface, `object`, nullable, union and promoted
/// constructor parameters, from a local and from a call result that cannot be re-read.
#[test]
fn test_mixed_reaches_class_like_parameters_with_runtime_type_errors() {
    let out = compile_and_run(
        r#"<?php
interface Shape { public function name(): string; }
final class Sq implements Shape { public function name(): string { return "sq"; } }
final class Tri implements Shape { public function name(): string { return "tri"; } }
final class Holder { public function __construct(public ?Shape $shape) {} }
function msg(TypeError $e): string {
    $text = $e->getMessage();
    $at = strpos($text, ', called in ');
    return $at === false ? $text : substr($text, 0, $at) . " @" . substr($text, strrpos($text, " ") + 1);
}
function cls(Sq $s): string { return $s->name(); }
function ifc(Shape $s): string { return $s->name(); }
function obj(object $o): string { return get_class($o); }
function nul(?Sq $s): string { return $s === null ? "null" : $s->name(); }
function uni(Sq|Tri|null $s): string { return $s === null ? "null" : $s->name(); }
function pick(int $i): mixed { $all = [new Sq(), new Tri(), 7, null]; return $all[$i]; }
foreach ([0, 1, 2, 3] as $i) {
    $m = pick($i);
    try { echo cls(pick($i)), "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
    try { echo ifc($m), "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
    try { echo obj(pick($i)), "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
    try { echo nul($m), "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
    try { echo uni(pick($i)), "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
    try { $h = new Holder($m); echo $h->shape?->name() ?? "null", "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
}
"#,
    );
    assert_eq!(out, r#"sq
sq
Sq
sq
sq
sq
cls(): Argument #1 ($s) must be of type Sq, Tri given @19
tri
Tri
nul(): Argument #1 ($s) must be of type ?Sq, Tri given @22
tri
tri
cls(): Argument #1 ($s) must be of type Sq, int given @19
ifc(): Argument #1 ($s) must be of type Shape, int given @20
obj(): Argument #1 ($o) must be of type object, int given @21
nul(): Argument #1 ($s) must be of type ?Sq, int given @22
uni(): Argument #1 ($s) must be of type Sq|Tri|null, int given @23
Holder::__construct(): Argument #1 ($shape) must be of type ?Shape, int given @24
cls(): Argument #1 ($s) must be of type Sq, null given @19
ifc(): Argument #1 ($s) must be of type Shape, null given @20
obj(): Argument #1 ($o) must be of type object, null given @21
null
null
null
"#);
}

/// An `object|null` value reaching `?Class` properties, parameters and returns (revolt's
/// `DriverSuspension::$suspendedFiber`), plus a `mixed` value stored to a `Class` property.
#[test]
fn test_object_or_null_reaches_narrower_class_boundaries() {
    let out = compile_and_run(
        r#"<?php
final class Fiberish { public function hi(): string { return "hi"; } }
final class Suspension {
    public ?Fiberish $suspended = null;
    public Fiberish $current;
    public function park(object|null $fiber): void { $this->suspended = $fiber; }
    public function own(mixed $fiber): void { $this->current = $fiber; }
    public function back(object|null $fiber): ?Fiberish { return $fiber; }
}
function take(?Fiberish $f): string { return $f === null ? "null" : $f->hi(); }
function relay(object|null $o): string { return take($o); }
function msg(TypeError $e): string {
    $text = $e->getMessage();
    $at = strpos($text, ', called in ');
    return $at === false ? $text : substr($text, 0, $at) . " @" . substr($text, strrpos($text, " ") + 1);
}
$s = new Suspension();
foreach ([new Fiberish(), new ArrayObject([]), null] as $o) {
    try { $s->park($o); echo $s->suspended?->hi() ?? "null", "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
    try { $s->own($o); echo $s->current->hi(), "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
    try { echo $s->back($o)?->hi() ?? "null", "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
    try { echo relay($o), "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
}
"#,
    );
    assert_eq!(out, r#"hi
hi
hi
hi
Cannot assign ArrayObject to property Suspension::$suspended of type ?Fiberish
Cannot assign ArrayObject to property Suspension::$current of type Fiberish
Suspension::back(): Return value must be of type ?Fiberish, ArrayObject returned
take(): Argument #1 ($f) must be of type ?Fiberish, ArrayObject given @11
null
Cannot assign null to property Suspension::$current of type Fiberish
null
null
"#);
}

/// A WeakMap lookup returned from `?Val`, and return-boundary `TypeError`s caught around a
/// callee with no other throw and unwound through `finally`.
#[test]
fn test_mixed_class_returns_from_weak_map_and_through_finally() {
    let out = compile_and_run(
        r#"<?php
final class Key {}
final class Val { public function __construct(public string $v) {} }
final class Store {
    private WeakMap $map;
    public function __construct() { $this->map = new WeakMap(); }
    public function put(Key $k, mixed $v): void { $this->map[$k] = $v; }
    public function get(Key $k): ?Val { return isset($this->map[$k]) ? $this->map[$k] : null; }
}
function unchecked(mixed $m): Key { return $m; }
function guarded(mixed $m): Key { try { return $m; } finally { echo "finally|"; } }
$s = new Store(); $hit = new Key(); $bad = new Key();
$s->put($hit, new Val("found"));
$s->put($bad, "text");
echo $s->get($hit)?->v, "|", var_export($s->get(new Key()), true), "\n";
try { $s->get($bad); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
foreach ([new Key(), 1.5] as $m) {
    try { unchecked($m); echo "ok\n"; } catch (TypeError $e) { echo "caught: ", $e->getMessage(), "\n"; }
    try { guarded($m); echo "ok\n"; } catch (TypeError $e) { echo "caught: ", $e->getMessage(), "\n"; }
}
"#,
    );
    assert_eq!(out, r#"found|NULL
Store::get(): Return value must be of type ?Val, string returned
ok
finally|ok
caught: unchecked(): Return value must be of type Key, float returned
finally|caught: guarded(): Return value must be of type Key, float returned
"#);
}

/// Named arguments reach the same class checks as positional ones: nullable, union, `object`
/// and promoted constructor parameters, in any order, after every argument was evaluated.
#[test]
fn test_mixed_named_arguments_reach_class_like_parameter_checks() {
    let out = compile_and_run(
        r#"<?php
interface Shape {}
final class T implements Shape { public function __construct(public string $id = "t") {} }
final class Box {
    public function __construct(public ?Shape $a = null, public string $label = "-") {}
    public function pair(T $first, ?T $second = null, object|null $third = null): string {
        return $first->id . "/" . ($second?->id ?? "null") . "/" . ($third === null ? "null" : get_class($third));
    }
    public static function one(Shape|null $s, int $n = 0): string { return ($s === null ? "null" : get_class($s)) . $n; }
}
function getMixed(mixed $v): mixed { return $v; }
function trace(string $tag, mixed $v): mixed { echo "[eval $tag]"; return $v; }
function msg(TypeError $e): string { return explode(", called in", $e->getMessage())[0]; }
$b = new Box();
try { echo $b->pair(second: getMixed(new T("s")), first: getMixed(new T("f"))), "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
try { echo $b->pair(getMixed(new T("f")), third: getMixed(new ArrayObject([]))), "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
try { echo $b->pair(getMixed(new T("f")), third: getMixed(5)), "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
try { echo $b->pair(second: trace("s", "str"), first: trace("f", new T("f"))), "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
try { echo $b->pair(first: trace("f", 1.5), second: trace("s", new T("s"))), "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
try { echo Box::one(n: 3, s: getMixed(new T())), "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
try { echo Box::one(n: 3, s: getMixed([])), "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
try { $x = new Box(label: "x", a: getMixed("nope")); echo $x->label, "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
"#,
    );
    assert_eq!(out, r#"f/s/null
f/null/ArrayObject
Box::pair(): Argument #3 ($third) must be of type ?object, int given
[eval s][eval f]Box::pair(): Argument #2 ($second) must be of type ?T, string given
[eval f][eval s]Box::pair(): Argument #1 ($first) must be of type T, float given
T3
Box::one(): Argument #1 ($s) must be of type ?Shape, array given
Box::__construct(): Argument #1 ($a) must be of type ?Shape, string given
"#);
}

/// A `?object` parameter returned from a `?Class` function is checked at run time, so the
/// optimizer must keep the call and the `catch`/`finally` that observe its `TypeError`.
#[test]
fn test_nullable_object_parameter_return_keeps_its_type_error() {
    let out = compile_and_run(
        r#"<?php
final class T {}
function narrow(?object $o): ?T { return $o; }
function probe(object $a): string {
    try { narrow($a); return "no throw"; } catch (TypeError $e) { return "caught"; }
}
function cleanup(object $a): string {
    $r = "none";
    try { narrow($a); $r = "no throw"; } finally { echo "finally|"; }
    return $r;
}
$a = new ArrayObject([]);
echo probe($a), "\n";
try { echo cleanup($a), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(out, "caught\nfinally|narrow(): Return value must be of type ?T, ArrayObject returned\n");
}

/// Issue #2526: every generic `object` boundary accepts Closure through boxed storage.
#[test]
fn test_closure_is_accepted_at_generic_object_boundaries() {
    let out = compile_and_run(
        r#"<?php
function asObject(mixed $m): object { return $m; }
function asNullable(mixed $m): ?object { return $m; }
function take(object $o): string { return get_class($o); }
function getMixed(mixed $v): mixed { return $v; }
function msg(TypeError $e): string { return explode(", called in", $e->getMessage())[0]; }
$f = fn() => 1;
try { asObject($f); echo "accepted\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
var_dump(asNullable($f) instanceof Closure);
try { echo take(getMixed($f)), "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
try { echo take(o: getMixed($f)), "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
$m = getMixed($f);
try { echo take($m), "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
echo get_class(asObject(new ArrayObject([]))), "\n";
"#,
    );
    assert_eq!(out, r#"accepted
bool(true)
Closure
Closure
Closure
ArrayObject
"#);
}

/// Dynamic unpack keeps generic `object` arguments boxed for Closure and ordinary objects.
#[test]
fn test_dynamic_unpack_preserves_generic_object_boxes() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function keepObject(object $value): object { return $value; }
$closure = fn(): int => 1;
$ordinary = new stdClass();
$closureArgs = ['value' => $closure];
$ordinaryArgs = ['value' => $ordinary];
$mixedClosure = keepObject(...[...$closureArgs]);
$mixedOrdinary = keepObject(...[...$ordinaryArgs]);
echo get_class($mixedClosure), '|', (int) ($mixedClosure === $closure), "\n";
echo get_class($mixedOrdinary), '|', (int) ($mixedOrdinary === $ordinary), "\n";
unset($mixedClosure, $mixedOrdinary, $closureArgs, $ordinaryArgs, $closure, $ordinary);
"#,
    );
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "Closure|1\nstdClass|1\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// PHP evaluates every argument before it checks a declared parameter type, so a rejected
/// `mixed` argument still lets a later argument's side effects run, positional or named; a
/// named-class declaration still receives the unboxed object when the check passes.
#[test]
fn test_mixed_class_parameter_checks_run_after_later_arguments() {
    let out = compile_and_run(
        r#"<?php
class T { public string $tag = "t"; }
function take(?T $t, mixed $later): string { return "body " . ($t?->tag ?? "null"); }
function raw(T $t, mixed $later): string { return "raw " . $t->tag; }
function getMixed(mixed $v): mixed { return $v; }
function side(string $label): int { echo "side ", $label, "\n"; return 1; }
function msg(TypeError $e): string { return explode(", called in", $e->getMessage())[0]; }
try { echo take(getMixed(42), side("a")), "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
try { echo take(later: side("b"), t: getMixed(42)), "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
try { echo take(getMixed(new T()), side("c")), "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
try { echo raw(getMixed("s"), side("d")), "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
try { echo raw(getMixed(new T()), side("e")), "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
"#,
    );
    assert_eq!(out, r#"side a
take(): Argument #1 ($t) must be of type ?T, int given
side b
take(): Argument #1 ($t) must be of type ?T, int given
side c
body t
side d
raw(): Argument #1 ($t) must be of type T, string given
side e
raw t
"#);
}

/// A statically unpacked string key binds a named parameter through the call planner, so a
/// `mixed` element reaching a class-like parameter gets the same runtime check.
#[test]
fn test_unpacked_named_mixed_argument_reaches_class_parameter_check() {
    let out = compile_and_run(
        r#"<?php
class T {}
function take(?T $t): string { return $t === null ? "null" : get_class($t); }
function getMixed(mixed $v): mixed { return $v; }
function msg(TypeError $e): string { return explode(", called in", $e->getMessage())[0]; }
try { echo take(...['t' => getMixed(42)]), "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
echo take(...['t' => getMixed(new T())]), "\n";
"#,
    );
    assert_eq!(out, "take(): Argument #1 ($t) must be of type ?T, int given\nT\n");
}

/// The check decision reads a named source's type when it is evaluated: a later argument that
/// retypes the same local must not hide the `mixed` value already saved for the parameter.
#[test]
fn test_named_mixed_source_check_ignores_later_retyping_write() {
    let out = compile_and_run(
        r#"<?php
class T {}
function take(?T $t, mixed $later): string { return "body"; }
function probe(array $a): string {
    try { return take(t: $a['k'], later: $a = ['k' => new T()]); }
    catch (TypeError $e) { return explode(", called in", $e->getMessage())[0]; }
}
echo probe(['k' => 42]), "\n";
"#,
    );
    assert_eq!(out, "take(): Argument #1 ($t) must be of type ?T, int given\n");
}

/// A deferred class check reads its `mixed` local after every later argument ran, so a later
/// argument that overwrites that local must not free the value the check and callee receive.
/// The local is the only owner here, with no `catch (TypeError)` elsewhere in the program.
#[test]
fn test_deferred_class_check_keeps_a_mixed_local_overwritten_by_a_later_argument() {
    let out = compile_and_run(
        r#"<?php
final class Timer { public function __construct(public string $id) {} }
function nul(?Timer $t, int $n): string { return $t?->id ?? "null"; }
function raw(Timer $t, int $n): string { return $t->id; }
function uni(Timer|ArrayObject $t, int $n): string { return $t instanceof Timer ? $t->id : "ao"; }
function getMixed(mixed $v): mixed { return $v; }
$a = getMixed(new Timer('a')); echo nul($a, ($a = 7)), "\n";
$b = getMixed(new Timer('b')); echo nul(t: $b, n: ($b = 7)), "\n";
$c = getMixed(new Timer('c')); echo raw(t: $c, n: ($c = 7)), "\n";
$d = getMixed(new Timer('d')); echo uni($d, ($d = 7)), "\n";
$e = getMixed(new Timer('e')); echo uni(t: $e, n: ($e = 7)), "\n";
$f = getMixed(new Timer('f')); echo raw(n: ($f = 7), t: getMixed(new Timer('g'))), "\n";
"#,
    );
    assert_eq!(out, "a\nb\nc\nd\ne\ng\n");
}

/// A call that unpacks into a function reading `func_get_args()` binds every parameter from a
/// boxed slot; a class-like parameter still gets its runtime class check there.
#[test]
fn test_unpacked_call_into_func_get_args_function_checks_class_parameters() {
    let out = compile_and_run(
        r#"<?php
class T {}
function take(?T $t): void { echo count(func_get_args()), "\n"; }
function raw(T $t): void { echo get_class($t), " ", count(func_get_args()), "\n"; }
function getMixed(mixed $v): mixed { return $v; }
function msg(TypeError $e): string { return explode(", called in", $e->getMessage())[0]; }
try { take(getMixed(42), ...[1]); } catch (TypeError $e) { echo msg($e), "\n"; }
try { take(getMixed(new T()), ...[1]); } catch (TypeError $e) { echo msg($e), "\n"; }
try { take(getMixed(null), ...[1, 2]); } catch (TypeError $e) { echo msg($e), "\n"; }
try { raw(getMixed("s"), ...[1]); } catch (TypeError $e) { echo msg($e), "\n"; }
try { raw(new T(), ...[1]); } catch (TypeError $e) { echo msg($e), "\n"; }
"#,
    );
    assert_eq!(out, "take(): Argument #1 ($t) must be of type ?T, int given\n2\n3\n\
raw(): Argument #1 ($t) must be of type T, string given\nT 2\n");
}

/// A deferred class check that throws after the variadic tail array was built releases that
/// array while unwinding.
#[test]
fn test_deferred_class_check_releases_the_variadic_tail_when_it_throws() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class T {}
function ordered(T $first, T ...$rest): void { echo "body\n"; }
function getMixed(mixed $v): mixed { return $v; }
function msg(TypeError $e): string { return explode(", called in", $e->getMessage())[0]; }
try { ordered(getMixed(null), new T(), new T()); } catch (TypeError $e) { echo msg($e), "\n"; }
ordered(getMixed(new T()), new T());
"#,
    );
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "ordered(): Argument #1 ($first) must be of type T, null given\nbody\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// The optimizer must see the runtime class check of a by-value `?T`, union or `object`
/// parameter: a call into an otherwise pure or non-throwing body keeps its `TypeError` and
/// the `catch` that observes it.
#[test]
fn test_class_parameter_checks_keep_calls_and_catches_in_optimizer() {
    let out = compile_and_run(
        r#"<?php
class T {}
function nul(?T $t): void { echo "nul body\n"; }
function uni(T|ArrayObject|null $t): void { echo "uni body\n"; }
function nobj(?object $o): int { return 1; }
function obj(object $o): void {}
function run(mixed $m): void {
    try { nul($m); } catch (TypeError $e) { echo "caught nul\n"; }
    try { uni($m); } catch (TypeError $e) { echo "caught uni\n"; }
    try { nobj($m); echo "kept nothing\n"; } catch (TypeError $e) { echo "caught nobj\n"; }
    try { obj($m); } catch (TypeError $e) { echo "caught obj\n"; }
    echo "after\n";
}
run(42);
"#,
    );
    assert_eq!(out, "caught nul\ncaught uni\ncaught nobj\ncaught obj\nafter\n");
}

/// A named argument after a dynamic associative spread into a variadic signature lowers through
/// the dynamic named-spread branch, which must record the class check of its `mixed` source too.
#[test]
fn test_named_mixed_argument_after_dynamic_spread_reaches_class_parameter_check() {
    let out = compile_and_run(
        r#"<?php
class T {}
function take(?T $t, mixed ...$rest): string { return $t === null ? "null" : get_class($t); }
function getMixed(mixed $v): mixed { return $v; }
function msg(TypeError $e): string { return explode(", called in", $e->getMessage())[0]; }
$args = ['x' => 1];
try { echo take(...$args, t: getMixed(42)), "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
echo take(...$args, t: getMixed(new T())), "\n";
"#,
    );
    assert_eq!(out, "take(): Argument #1 ($t) must be of type ?T, int given\nT\n");
}

/// PHP checks every parameter in declaration order once all arguments were evaluated, so a
/// `mixed` local bound to an earlier class-like by-reference parameter, or reaching an earlier
/// re-read `T` parameter, reports its `TypeError` before a later deferred check does. The
/// reference check reads the value the local holds at the boundary.
#[test]
fn test_class_checks_of_reference_parameters_keep_parameter_order() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
interface I {}
class T implements I {}
class U {}
function take(?T &$first, ?T $second) { echo "take\n"; $first = new T(); }
function iface(I &$first, ?I $second) { echo "iface\n"; }
function gap(T|U|null &$first, int $n, ?T $second) { echo "gap\n"; }
function plain(T &$first) { echo "plain\n"; }
function reread(?T $first, T $second) { echo "reread\n"; }
function refLater(?T $first, T &$second) { echo "refLater\n"; }
function unionLater(?T $first, T $second) { echo "unionLater\n"; }
function arrFirst(?array &$first, ?T $second) { echo "arrFirst\n"; }
function tf(bool $b): T|false { return $b ? new T() : false; }
function tn(bool $b): ?T { return $b ? new T() : null; }
function src(int $i): mixed { return $i == 0 ? "bad" : 7; }
function side(): mixed { echo "side\n"; return 7; }
function msg(TypeError $e): string { return explode(", called in", $e->getMessage())[0]; }
$a = src(0);
$b = src(1);
try { take($a, $b); } catch (TypeError $e) { echo msg($e), "\n"; }
try { take(second: $b, first: $a); } catch (TypeError $e) { echo msg($e), "\n"; }
try { take($a, side()); } catch (TypeError $e) { echo msg($e), "\n"; }
try { iface($a, $b); } catch (TypeError $e) { echo msg($e), "\n"; }
try { gap($a, 1, $b); } catch (TypeError $e) { echo msg($e), "\n"; }
try { plain($a); } catch (TypeError $e) { echo msg($e), "\n"; }
try { reread($a, $b); } catch (TypeError $e) { echo msg($e), "\n"; }
try { refLater($a, $b); } catch (TypeError $e) { echo msg($e), "\n"; }
$false = tf(false);
$null = tn(false);
try { unionLater($a, $false); } catch (TypeError $e) { echo msg($e), "\n"; }
try { unionLater($a, $null); } catch (TypeError $e) { echo msg($e), "\n"; }
try { unionLater(null, $false); } catch (TypeError $e) { echo msg($e), "\n"; }
$object = tf(true);
unionLater(null, $object);
try { arrFirst($a, $b); } catch (TypeError $e) { echo msg($e), "\n"; }
$list = src(1);
try { arrFirst($list, $list = null); } catch (TypeError $e) { echo msg($e), "\n"; }
$c = src(0);
take($c, $c = new T());
$d = src(0);
try { take($d, $d = src(1)); } catch (TypeError $e) { echo msg($e), "\n"; }
$g = null;
take($g, null);
echo get_class($g), "\n";
"#,
    );
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        concat!(
            "take(): Argument #1 ($first) must be of type ?T, string given\n",
            "take(): Argument #1 ($first) must be of type ?T, string given\n",
            "side\n",
            "take(): Argument #1 ($first) must be of type ?T, string given\n",
            "iface(): Argument #1 ($first) must be of type I, string given\n",
            "gap(): Argument #1 ($first) must be of type T|U|null, string given\n",
            "plain(): Argument #1 ($first) must be of type T, string given\n",
            "reread(): Argument #1 ($first) must be of type ?T, string given\n",
            "refLater(): Argument #1 ($first) must be of type ?T, string given\n",
            "unionLater(): Argument #1 ($first) must be of type ?T, string given\n",
            "unionLater(): Argument #1 ($first) must be of type ?T, string given\n",
            "unionLater(): Argument #2 ($second) must be of type T, false given\n",
            "unionLater\n",
            "arrFirst(): Argument #1 ($first) must be of type ?array, string given\n",
            "arrFirst\n",
            "take\n",
            "take(): Argument #1 ($first) must be of type ?T, int given\n",
            "take\n",
            "T\n",
        )
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A non-reference `callable` parameter, checked on callee entry, keeps PHP's parameter order
/// with the parameters the caller checks itself: `cT(callable $c, ?T $b)` with both invalid
/// reports `$c`, by value or with `$b` by reference, positional or named, on a method too.
#[test]
fn test_callable_parameter_checks_keep_parameter_order() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class T {}
function lenOf(string $s): int { return strlen($s); }
function m(mixed $v): mixed { return $v; }
function msg(TypeError $e): string {
    $text = $e->getMessage();
    $at = strpos($text, ', called in ');
    return $at === false ? $text : substr($text, 0, $at) . " @" . substr($text, strrpos($text, " ") + 1);
}
function cT(callable $c, ?T $b) { echo "cT ", $c("ab"), "\n"; }
function Tc(?T $b, callable $c) { echo "Tc ", $c("abc"), "\n"; }
function cRT(callable $c, ?T &$b) { echo "cRT ", $c("abcd"), "\n"; }
function only(callable $c, int $n) { echo "only ", $c("x"), "\n"; }
class K { public function run(callable $c, ?T $b) { echo "run ", $c("k"), "\n"; } }
$bad = m("nope");
$fn = m("lenOf");
$str = m("str");
$nul = m(null);
try { cT($bad, $str); } catch (TypeError $e) { echo msg($e), "\n"; }
try { cT(m("nope"), m("str")); } catch (TypeError $e) { echo msg($e), "\n"; }
try { cT($bad, $nul); } catch (TypeError $e) { echo msg($e), "\n"; }
try { cT($fn, $str); } catch (TypeError $e) { echo msg($e), "\n"; }
cT($fn, $nul);
cT(m(fn($s) => strtoupper($s)), m(new T()));
try { Tc($str, $bad); } catch (TypeError $e) { echo msg($e), "\n"; }
try { Tc($nul, $bad); } catch (TypeError $e) { echo msg($e), "\n"; }
Tc($nul, $fn);
$x = m("str");
try { cRT($bad, $x); } catch (TypeError $e) { echo msg($e), "\n"; }
$y = m(null);
cRT($fn, $y);
try { cT(b: $str, c: $bad); } catch (TypeError $e) { echo msg($e), "\n"; }
only($fn, 2);
$k = new K();
try { $k->run($bad, $str); } catch (TypeError $e) { echo msg($e), "\n"; }
$k->run($fn, $nul);
$z = m("nope");
try { cT($z, $z = m("str")); } catch (TypeError $e) { echo msg($e), "\n"; }
"#,
    );
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        concat!(
            "cT(): Argument #1 ($c) must be of type callable, string given @19\n",
            "cT(): Argument #1 ($c) must be of type callable, string given @20\n",
            "cT(): Argument #1 ($c) must be of type callable, string given @21\n",
            "cT(): Argument #2 ($b) must be of type ?T, string given @22\n",
            "cT 2\n",
            "cT AB\n",
            "Tc(): Argument #1 ($b) must be of type ?T, string given @25\n",
            "Tc(): Argument #2 ($c) must be of type callable, string given @26\n",
            "Tc 3\n",
            "cRT(): Argument #1 ($c) must be of type callable, string given @29\n",
            "cRT 4\n",
            "cT(): Argument #1 ($c) must be of type callable, string given @32\n",
            "only 1\n",
            "K::run(): Argument #1 ($c) must be of type callable, string given @35\n",
            "run 1\n",
            "cT(): Argument #1 ($c) must be of type callable, string given @38\n",
        )
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies the caller-side `callable` check lets go of the value it read once the check is
/// done: an invokable object passed as `mixed` dies when its last visible owner is unset, as
/// in php, whether the check accepts it (positional or named), rejects it, or guards a return.
#[test]
fn test_callable_parameter_check_releases_its_copy() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class T {}
class Inv {
    public function __construct(private string $name) {}
    public function __invoke(string $s): int { return strlen($s); }
    public function __destruct() { echo "drop ", $this->name, "\n"; }
}
function m(mixed $v): mixed { return $v; }
function cT(callable $c, ?T $b) { echo "cT ", $c("ab"), "\n"; }
function back(mixed $v): callable { return $v; }
function go() {
    $a = m(new Inv("a"));
    cT($a, m(null));
    unset($a);
    echo "a unset\n";
    $b = m(new Inv("b"));
    cT(b: m(null), c: $b);
    unset($b);
    echo "b unset\n";
    $c = m(new Inv("c"));
    try { cT($c, m("str")); } catch (TypeError) { echo "TypeError\n"; }
    unset($c);
    echo "c unset\n";
    $d = back(m(new Inv("d")));
    echo "d ", $d("abc"), "\n";
    unset($d);
    echo "d unset\n";
}
go();
echo "end\n";
"#,
    );
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        concat!(
            "cT 2\n", "drop a\n", "a unset\n",
            "cT 2\n", "drop b\n", "b unset\n",
            "TypeError\n", "drop c\n", "c unset\n",
            "d 3\n", "drop d\n", "d unset\n",
            "end\n",
        )
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// An interface dispatch checks the nullable class argument after unboxing the caller's Mixed.
#[test]
fn test_mixed_nullable_interface_parameter_is_checked_at_runtime() {
    let output = compile_and_run(r#"<?php
class X {}
interface I { public function f(?X $a): void; }
class C implements I {
    public function f(?X $a): void { echo $a === null ? "null" : "object"; }
}
function run(I $i, mixed $v): void { $i->f($v); }
$c = new C();
run($c, null);
run($c, new X());
try { run($c, 1); } catch (TypeError $e) { echo "rejected"; }
"#);
    assert_eq!(output, "nullobjectrejected");
}
