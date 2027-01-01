//! Purpose:
//! End-to-end tests of `Closure`-typed parameters, returns and properties receiving a value
//! whose class only the running program knows.
//!
//! Called from:
//! - `cargo test --test codegen_tests_data types::closure_boundaries`.
//!
//! Key details:
//! - Expected output was produced by PHP 8.5.
//! - PHP converts no callable name, callable array or invokable object to a `Closure`.

use super::*;

/// A `Closure` or `?Closure` parameter of a function, method, static method or constructor
/// accepts closures and first-class callables held in a `mixed` or `callable` value, and
/// refuses callable names, callable arrays, invokable objects and scalars, naming the type.
#[test]
fn test_closure_parameter_checks_boxed_values() {
    let out = compile_and_run(
        r#"<?php
class Inv { public function __invoke(string $s): string { return "inv " . $s; } }
class Box {
    public string $seen = "";
    public function __construct(?Closure $f = null) { $this->seen = $f === null ? "none" : $f("ctor"); }
    public function run(Closure $f): string { return $f("method"); }
    public static function stat(Closure $f): string { return $f("static"); }
}
function plain(Closure $f): string { return $f("abc"); }
function nullable(?Closure $f): string { return $f === null ? "null" : $f("abc"); }
function m(mixed $v): mixed { return $v; }
function msg(TypeError $e): string { return explode(", called in", $e->getMessage())[0]; }
function viaMixed(mixed $v): void {
    try { echo plain($v), "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
    try { echo nullable($v), "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
    try { echo (new Box())->run($v), "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
    try { echo Box::stat($v), "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
    try { echo (new Box($v))->seen, "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
}
function viaCallable(callable $c): void {
    try { echo plain($c), "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
    try { echo nullable($c), "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
    try { echo (new Box())->run(f: $c), "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
}
$prefix = "own ";
viaMixed(fn(string $s): string => $prefix . $s);
viaMixed(strtoupper(...));
viaMixed("strtoupper");
viaMixed(null);
viaMixed(m(new Inv()));
viaMixed([new Inv(), "__invoke"]);
viaMixed(42);
viaCallable(fn(string $s): string => $prefix . $s);
viaCallable(strtoupper(...));
viaCallable("strtoupper");
viaCallable(new Inv());
viaCallable([new Inv(), "__invoke"]);
"#,
    );
    assert_eq!(
        out,
        r#"own abc
own abc
own method
own static
own ctor
ABC
ABC
METHOD
STATIC
CTOR
plain(): Argument #1 ($f) must be of type Closure, string given
nullable(): Argument #1 ($f) must be of type ?Closure, string given
Box::run(): Argument #1 ($f) must be of type Closure, string given
Box::stat(): Argument #1 ($f) must be of type Closure, string given
Box::__construct(): Argument #1 ($f) must be of type ?Closure, string given
plain(): Argument #1 ($f) must be of type Closure, null given
null
Box::run(): Argument #1 ($f) must be of type Closure, null given
Box::stat(): Argument #1 ($f) must be of type Closure, null given
none
plain(): Argument #1 ($f) must be of type Closure, Inv given
nullable(): Argument #1 ($f) must be of type ?Closure, Inv given
Box::run(): Argument #1 ($f) must be of type Closure, Inv given
Box::stat(): Argument #1 ($f) must be of type Closure, Inv given
Box::__construct(): Argument #1 ($f) must be of type ?Closure, Inv given
plain(): Argument #1 ($f) must be of type Closure, array given
nullable(): Argument #1 ($f) must be of type ?Closure, array given
Box::run(): Argument #1 ($f) must be of type Closure, array given
Box::stat(): Argument #1 ($f) must be of type Closure, array given
Box::__construct(): Argument #1 ($f) must be of type ?Closure, array given
plain(): Argument #1 ($f) must be of type Closure, int given
nullable(): Argument #1 ($f) must be of type ?Closure, int given
Box::run(): Argument #1 ($f) must be of type Closure, int given
Box::stat(): Argument #1 ($f) must be of type Closure, int given
Box::__construct(): Argument #1 ($f) must be of type ?Closure, int given
own abc
own abc
own method
ABC
ABC
METHOD
plain(): Argument #1 ($f) must be of type Closure, string given
nullable(): Argument #1 ($f) must be of type ?Closure, string given
Box::run(): Argument #1 ($f) must be of type Closure, string given
plain(): Argument #1 ($f) must be of type Closure, Inv given
nullable(): Argument #1 ($f) must be of type ?Closure, Inv given
Box::run(): Argument #1 ($f) must be of type Closure, Inv given
plain(): Argument #1 ($f) must be of type Closure, array given
nullable(): Argument #1 ($f) must be of type ?Closure, array given
Box::run(): Argument #1 ($f) must be of type Closure, array given
"#,
    );
}

/// A `Closure` or `?Closure` return of a function, method or arrow function checks a `mixed`
/// value, and one declared `callable`, before the caller can invoke it.
#[test]
fn test_closure_return_checks_boxed_values() {
    let out = compile_and_run(
        r#"<?php
class Inv { public function __invoke(): int { return 7; } }
class Src {
    public function __construct(private mixed $v) {}
    public function get(): Closure { return $this->v; }
    public function maybe(): ?Closure { return $this->v; }
}
function fromMixed(mixed $v): Closure { return $v; }
function fromCallable(callable $c): Closure { return $c; }
function maybe(mixed $v): ?Closure { return $v; }
function attempt(mixed $v): void {
    try { echo fromMixed($v)("abc"), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { $f = maybe($v); echo $f === null ? "null" : $f("abc"), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { echo (new Src($v))->get()("abc"), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { $f = (new Src($v))->maybe(); echo $f === null ? "null" : $f("abc"), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
attempt(strlen(...));
attempt(fn(string $s): int => strlen($s) + 1);
attempt("strlen");
attempt(null);
attempt(new Inv());
attempt([1, 2]);
foreach ([strlen(...), "strlen", new Inv()] as $c) {
    try { echo fromCallable($c)("abcd"), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
$arrow = fn(mixed $v): Closure => $v;
try { $arrow("strlen"); } catch (TypeError $e) { echo "arrow refused\n"; }
echo $arrow(strlen(...))("ab"), "\n";
"#,
    );
    assert_eq!(
        out,
        r#"3
3
3
3
4
4
4
4
fromMixed(): Return value must be of type Closure, string returned
maybe(): Return value must be of type ?Closure, string returned
Src::get(): Return value must be of type Closure, string returned
Src::maybe(): Return value must be of type ?Closure, string returned
fromMixed(): Return value must be of type Closure, null returned
null
Src::get(): Return value must be of type Closure, null returned
null
fromMixed(): Return value must be of type Closure, Inv returned
maybe(): Return value must be of type ?Closure, Inv returned
Src::get(): Return value must be of type Closure, Inv returned
Src::maybe(): Return value must be of type ?Closure, Inv returned
fromMixed(): Return value must be of type Closure, array returned
maybe(): Return value must be of type ?Closure, array returned
Src::get(): Return value must be of type Closure, array returned
Src::maybe(): Return value must be of type ?Closure, array returned
4
fromCallable(): Return value must be of type Closure, string returned
fromCallable(): Return value must be of type Closure, Inv returned
arrow refused
2
"#,
    );
}

/// Typed instance, static and promoted `Closure` properties refuse every value but a closure,
/// from `mixed` and from `callable`, and keep the accepted one callable.
#[test]
fn test_closure_property_checks_boxed_values() {
    let out = compile_and_run(
        r#"<?php
class Inv { public function __invoke(string $s): string { return "inv " . $s; } }
class K {
    public ?Closure $n = null;
    public static ?Closure $sn = null;
    public static Closure $s;
    public Closure $p;
}
class P { public function __construct(public Closure $f, private ?Closure $g = null) {} }
function store(mixed $v): void {
    $k = new K();
    try { $k->p = $v; echo ($k->p)("p"), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { $k->n = $v; echo $k->n === null ? "null" : ($k->n)("n"), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { K::$s = $v; echo (K::$s)("s"), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { K::$sn = $v; echo K::$sn === null ? "null" : (K::$sn)("sn"), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { $q = new P($v); echo ($q->f)("f"), "\n"; } catch (TypeError $e) { echo explode(", called in", $e->getMessage())[0], "\n"; }
}
function storeCallable(callable $c): void {
    $k = new K();
    try { $k->p = $c; echo ($k->p)("p"), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { K::$s = $c; echo (K::$s)("s"), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
$prefix = "own ";
store(fn(string $s): string => $prefix . $s);
store(strtoupper(...));
store("strtoupper");
store(null);
store(new Inv());
store(1.5);
storeCallable(strtoupper(...));
storeCallable("strtoupper");
"#,
    );
    assert_eq!(
        out,
        r#"own p
own n
own s
own sn
own f
P
N
S
SN
F
Cannot assign string to property K::$p of type Closure
Cannot assign string to property K::$n of type ?Closure
Cannot assign string to property K::$s of type Closure
Cannot assign string to property K::$sn of type ?Closure
P::__construct(): Argument #1 ($f) must be of type Closure, string given
Cannot assign null to property K::$p of type Closure
null
Cannot assign null to property K::$s of type Closure
null
P::__construct(): Argument #1 ($f) must be of type Closure, null given
Cannot assign Inv to property K::$p of type Closure
Cannot assign Inv to property K::$n of type ?Closure
Cannot assign Inv to property K::$s of type Closure
Cannot assign Inv to property K::$sn of type ?Closure
P::__construct(): Argument #1 ($f) must be of type Closure, Inv given
Cannot assign float to property K::$p of type Closure
Cannot assign float to property K::$n of type ?Closure
Cannot assign float to property K::$s of type Closure
Cannot assign float to property K::$sn of type ?Closure
P::__construct(): Argument #1 ($f) must be of type Closure, float given
P
S
Cannot assign string to property K::$p of type Closure
Cannot assign string to property K::$s of type Closure
"#,
    );
}

/// The optimizer keeps a call whose only effect is the `Closure` check, and the `catch` that
/// observes it; spread, named-spread and named arguments run the same check, as does a value
/// narrowed by `is_callable()`.
#[test]
fn test_closure_checks_survive_the_optimizer_and_spreads() {
    let out = compile_and_run(
        r#"<?php
function pure(Closure $f): int { return 1; }
function nop(?Closure $f): void {}
function ordered(Closure $f, int $n): string { return "body"; }
function narrowed(mixed $v): string {
    if (is_callable($v)) { try { return "closure " . pure($v); } catch (TypeError $e) { return "not a closure"; } }
    return "no";
}
function run(mixed $m): void {
    try { pure($m); echo "kept\n"; } catch (TypeError $e) { echo "caught pure\n"; }
    try { nop($m); echo "kept\n"; } catch (TypeError $e) { echo "caught nop\n"; }
    try { echo ordered(...[$m, 3]), "\n"; } catch (TypeError $e) { echo "caught spread\n"; }
    try { echo ordered(...["n" => 3, "f" => $m]), "\n"; } catch (TypeError $e) { echo "caught named spread\n"; }
    try { echo ordered(n: 3, f: $m), "\n"; } catch (TypeError $e) { echo "caught named\n"; }
}
run("strlen");
run(strlen(...));
echo narrowed("strlen"), "\n", narrowed(strlen(...)), "\n", narrowed(3), "\n";
"#,
    );
    assert_eq!(
        out,
        r#"caught pure
caught nop
caught spread
caught named spread
caught named
kept
kept
body
body
body
not a closure
closure 1
no
"#,
    );
}

/// Accepted closures and refused owned values are released exactly once at every boundary.
#[test]
fn test_closure_checks_balance_ownership() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class D { public function __construct(public string $n) {} public function __destruct() { echo "drop ", $this->n, "\n"; }
  public function __invoke(): string { return $this->n; } }
class K { public ?Closure $n = null; public Closure $p; public static ?Closure $s = null; }
function m(mixed $v): mixed { return $v; }
function mk(string $n): mixed { $d = new D($n); return function () use ($d): string { return $d->n; }; }
function take(Closure $f): string { return $f(); }
function give(mixed $v): Closure { return $v; }
function go(): void {
    echo take(mk("a")), "\n";
    try { take(m(new D("b"))); } catch (TypeError) { echo "refused b\n"; }
    $f = give(mk("c")); echo $f(), "\n"; unset($f);
    try { give(m(new D("d"))); } catch (TypeError) { echo "refused d\n"; }
    $k = new K(); $k->p = mk("e"); echo ($k->p)(), "\n"; $k->p = mk("f");
    try { $k->p = m(new D("g")); } catch (TypeError) { echo "refused g\n"; }
    $k->n = mk("h"); $k->n = null;
    K::$s = mk("i"); K::$s = null;
    try { K::$s = m(new D("j")); } catch (TypeError) { echo "refused j\n"; }
    unset($k);
    echo "end\n";
}
go();
"#,
    );
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        r#"drop a
a
drop b
refused b
c
drop c
drop d
refused d
e
drop e
drop g
refused g
drop h
drop i
drop j
refused j
drop f
end
"#,
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `new static($value)` checks a `callable` or `mixed` value against the `Closure` parameter of
/// the constructor selected at run time, and unboxes the accepted closure.
#[test]
fn test_closure_parameter_checks_late_static_construction() {
    let out = compile_and_run(
        r#"<?php
class K { static function make(callable $c): static { return new static($c); } static function mix(mixed $c): static { return new static($c); } static function mkc(Closure $c): static { return new static($c); } static function mks(callable $c): self { return new self($c); } function __construct(public Closure $p) { echo "ctor "; } }
$c = fn($x) => $x;
{ $k = K::mkc($c); echo ($k->p)('q'), "\n"; }
{ $k = K::mks($c); echo ($k->p)('q'), "\n"; }
{ $k = K::make($c); echo ($k->p)('q'), "\n"; }
{ $k = K::mix($c); echo ($k->p)('q'), "\n"; }
foreach (["make", "mix"] as $m) { try { $k = $m === "make" ? K::make("strrev") : K::mix("strrev"); echo ($k->p)('q'), "\n"; } catch (TypeError $e) { echo explode(", called", $e->getMessage())[0], "\n"; } }
"#,
    );
    assert_eq!(
        out,
        r#"ctor q
ctor q
ctor q
ctor q
K::__construct(): Argument #1 ($p) must be of type Closure, string given
K::__construct(): Argument #1 ($p) must be of type Closure, string given
"#,
    );
}

/// An element of an array unpacked at run time, positional or string-keyed, is checked and
/// unboxed once when it binds a `Closure` parameter.
#[test]
fn test_closure_parameter_checks_dynamically_unpacked_elements() {
    let out = compile_and_run(
        r#"<?php
class T { public static function hit(int $n): int { return $n; } }
function call(Closure $callback, int $n): int { return $callback($n); }
function maybe(?Closure $callback, int $n): int { return $callback === null ? -1 : $callback($n); }
function attempt(array $args): void {
    try { echo call(...$args), "\n"; } catch (TypeError $e) { echo explode(", called in", $e->getMessage())[0], "\n"; }
    try { echo maybe(...$args), "\n"; } catch (TypeError $e) { echo explode(", called in", $e->getMessage())[0], "\n"; }
}
attempt([T::hit(...), 9]);
attempt([fn(int $n): int => $n * 2, 21]);
attempt(["n" => 4, "callback" => T::hit(...)]);
attempt(["abs", 3]);
attempt([[new T(), "hit"], 1]);
attempt([null, 1]);
"#,
    );
    assert_eq!(
        out,
        r#"9
9
42
42
4
4
call(): Argument #1 ($callback) must be of type Closure, string given
maybe(): Argument #1 ($callback) must be of type ?Closure, string given
call(): Argument #1 ($callback) must be of type Closure, array given
maybe(): Argument #1 ($callback) must be of type ?Closure, array given
call(): Argument #1 ($callback) must be of type Closure, null given
-1
"#,
    );
}

/// `CallbackFilterIterator` and its recursive variant store a descriptor but declare PHP's
/// `callable`, so a `callable` value holding a name, an array or an invokable object binds.
#[test]
fn test_spl_callback_filters_accept_every_declared_callable() {
    let out = compile_and_run(
        r#"<?php
function keepEven(mixed $value, mixed $key, Iterator $iterator): bool { return $value % 2 === 0; }
class Keep {
    public static function odd(mixed $value): bool { return $value % 2 === 1; }
    public function __invoke(mixed $value): bool { return $value > 2; }
}
class Filter extends CallbackFilterIterator {
    public static function make(Iterator $iterator, callable $callback): CallbackFilterIterator { return new parent($iterator, $callback); }
}
foreach (['keepEven', [Keep::class, 'odd'], new Keep(), fn(mixed $v): bool => $v === 4] as $callback) {
    echo implode(",", iterator_to_array(Filter::make(new ArrayIterator([1, 2, 3, 4]), $callback), false)), "\n";
}
$tree = new RecursiveArrayIterator([1, [2, 3], 4]);
function leafOrBranch(mixed $value, mixed $key, RecursiveIterator $iterator): bool { return $iterator->hasChildren() || $value > 1; }
function walk(RecursiveIterator $tree, callable $callback): string {
    return implode(",", iterator_to_array(new RecursiveIteratorIterator(new RecursiveCallbackFilterIterator($tree, $callback)), false));
}
echo walk($tree, 'leafOrBranch'), "\n";
"#,
    );
    assert_eq!(
        out,
        r#"2,4
1,3
3,4
4
2,3,4
"#,
    );
}

/// A callable array satisfies `Closure|array` as an array at every parameter, property and return,
/// instead of being refused as a name PHP cannot convert to a `Closure`.
#[test]
fn test_closure_or_array_boundaries_keep_a_callable_array() {
    let out = compile_and_run(
        r#"<?php
class T { public static function hit(): int { return 1; } public function __construct(public Closure|array|null $p = null) {} public Closure|array $q; static Closure|array $s; function m(Closure|iterable $c) { return is_array($c) ? 'arr' : 'clo'; } static function sm(null|array|Closure $c) { return is_array($c) ? 'arr' : 'clo'; } }
function r(bool $b): Closure|array { return $b ? [T::class, 'hit'] : fn() => 1; }
function r2(): Closure|array { return [T::class, 'hit']; }
function nm(int $a, Closure|array $cb): string { return is_array($cb) ? 'arr' : 'clo'; }
$t = new T([T::class, 'hit']); echo is_array($t->p) ? 'arr' : 'clo', "\n";
$t->q = [T::class, 'hit']; echo is_array($t->q) ? 'arr' : 'clo', "\n";
T::$s = [T::class, 'hit']; echo is_array(T::$s) ? 'arr' : 'clo', "\n";
echo $t->m([T::class, 'hit']), T::sm([$t, 'm']), "\n";
echo is_array(r(true)) ? 'arr' : 'clo', is_array(r(false)) ? 'arr' : 'clo', is_array(r2()) ? 'arr' : 'clo', "\n";
echo nm(cb: [T::class, 'hit'], a: 1), "\n";
$f = function (Closure|array $cb): string { return is_array($cb) ? 'arr' : 'clo'; }; echo $f([T::class, 'hit']), $f(fn() => 1), "\n";
"#,
    );
    assert_eq!(
        out,
        r#"arr
arr
arr
arrarr
arrcloarr
arr
arrclo
"#,
    );
}

/// PHP checks the implementation it runs: a `callable` parameter implementing `Closure` accepts a
/// function name passed through the interface.
#[test]
fn test_interface_closure_parameter_widened_to_callable_takes_a_name() {
    let out = compile_and_run(
        r#"<?php
interface I { function on(Closure $f); }
class B implements I { function on(callable $f) { echo 'ok'; } }
function go(I $a, callable $c) { $a->on($c); }
go(new B, 'strlen'); go(new B, fn() => 1); echo "\n";
"#,
    );
    assert_eq!(
        out,
        r#"okok
"#,
    );
}

/// The refusal of a `Closure` parameter names the class whose method runs, for instance calls
/// through an interface with narrower and wider implementations.
#[test]
fn test_interface_closure_parameters_check_the_selected_implementation() {
    let out = compile_and_run(
        r#"<?php
interface I { function on(Closure $f); static function so(Closure $f); }
class B implements I { function on(callable $f) { echo 'B', $f('abc'); } static function so(callable $f) { echo 'b', $f('ab'); } }
class C implements I { function on(Closure $f) { echo 'C', $f('abc'); } static function so(Closure $f) { echo 'c', $f('ab'); } }
class D extends C { function on(?Closure $f) { echo 'D', $f('abc'); } }
function go(I $a, callable $c) { try { $a->on($c); } catch (TypeError $e) { echo explode(', called', $e->getMessage())[0]; } echo "\n"; }
foreach ([new B, new C, new D] as $o) { go($o, 'strlen'); go($o, strlen(...)); }
"#,
    );
    assert_eq!(
        out,
        r#"B3
B3
C::on(): Argument #1 ($f) must be of type Closure, string given
C3
D::on(): Argument #1 ($f) must be of type ?Closure, string given
D3
"#,
    );
}

/// `?Closure` widened to `?callable` or `mixed` accepts the unconverted value.
#[test]
fn test_nullable_closure_parameters_widen_to_callable_or_mixed() {
    let out = compile_and_run(
        r#"<?php
interface I { function on(?Closure $f); }
class B implements I { function on(?callable $f) { echo 'B', $f ? $f('abc') : 'null'; } }
class M implements I { function on(mixed $f) { echo 'M', gettype($f); } }
class C implements I { function on(?Closure $f) { echo 'C', $f ? $f('abc') : 'null'; } }
function go(I $a, ?callable $c) { try { $a->on($c); } catch (TypeError $e) { echo explode(', called', $e->getMessage())[0]; } echo "\n"; }
foreach ([new B, new M, new C] as $o) { go($o, 'strlen'); go($o, strlen(...)); go($o, null); }
"#,
    );
    assert_eq!(
        out,
        r#"B3
B3
Bnull
Mstring
Mobject
MNULL
C::on(): Argument #1 ($f) must be of type ?Closure, string given
C3
Cnull
"#,
    );
}

/// `$this->m()` on an abstract method and `static::m()` check the parameter of the class that runs.
#[test]
fn test_abstract_and_late_static_closure_parameters_follow_the_called_class() {
    let out = compile_and_run(
        r#"<?php
abstract class A { abstract function on(?Closure $f); static function make(callable $c) { static::so($c); } static function so(?Closure $f) { echo 'A', $f('abc'); } function via(callable $c) { $this->on($c); } }
class B extends A { function on(?callable $f) { echo 'B', $f('abc'); } static function so(?callable $f) { echo 'Bs', $f('abc'); } }
class C extends A { function on(?Closure $f) { echo 'C', $f('abc'); } }
function t(callable $x) { try { $x(); } catch (TypeError $e) { echo explode(', called', $e->getMessage())[0]; } echo "\n"; }
t(fn() => (new B)->via('strlen')); t(fn() => (new C)->via('strlen')); t(fn() => B::make('strlen')); t(fn() => C::make('strlen')); t(fn() => A::make('strlen'));
"#,
    );
    assert_eq!(
        out,
        r#"B3
C::on(): Argument #1 ($f) must be of type ?Closure, string given
Bs3
A::so(): Argument #1 ($f) must be of type ?Closure, string given
A::so(): Argument #1 ($f) must be of type ?Closure, string given
"#,
    );
}

/// Named, string-key-unpacked, nullsafe and `call_user_func()` calls reach a widened parameter
/// declared by a class, a trait or a parent.
#[test]
fn test_widened_closure_parameter_binds_named_unpacked_and_nullsafe_arguments() {
    let out = compile_and_run(
        r#"<?php
interface I { function on(int $n, Closure $f); }
class B implements I { function on(int $n, callable $f) { echo 'B', $n, $f('abc'); } }
trait T { function on(int $n, callable $f) { echo 'T', $n, $f('abc'); } }
class C implements I { use T; }
class P { function on(int $n, callable $f) { echo 'P', $n, $f('abc'); } } class Q extends P implements I {}
function named(I $a, callable $c) { $a->on(f: $c, n: 2); echo "\n"; }
function spreadk(I $a, callable $c) { $a->on(...['f' => $c, 'n' => 3]); echo "\n"; }
function ns(?I $a, callable $c) { $a?->on(4, $c); echo "\n"; }
function arrc(I $a, callable $c) { call_user_func([$a, 'on'], 5, $c); echo "\n"; }
foreach ([new B, new C, new Q] as $o) { named($o, 'strlen'); spreadk($o, 'strlen'); ns($o, 'strlen'); ns(null, 'strlen'); arrc($o, 'strlen'); }
"#,
    );
    assert_eq!(
        out,
        r#"B23
B33
B43

B53
T23
T33
T43

T53
P23
P33
P43

P53
"#,
    );
}

/// Inherited, overriding, trait, private and constructor parameters each report the method PHP
/// runs; a private method ignores a wider method of the same name below it.
#[test]
fn test_closure_parameters_name_the_declaring_class_and_skip_private_methods() {
    let out = compile_and_run(
        r#"<?php
abstract class A { abstract function on(Closure $f); function go(callable $c) { try { $this->on($c); } catch (TypeError $e) { echo explode(', called', $e->getMessage())[0]; } echo "\n"; } }
class B extends A { function on(Closure $f) { echo 'B', $f('abc'); } }
class C extends B { }
class D extends B { function on(Closure $g) { echo 'D', $g('abc'); } }
trait T { abstract function on(Closure $f); function go(callable $c) { try { $this->on($c); } catch (TypeError $e) { echo explode(', called', $e->getMessage())[0]; } echo "\n"; } }
class E { use T; function on(Closure $f) { echo 'E', $f('abc'); } }
foreach ([new B, new C, new D, new E] as $o) { $o->go('strlen'); $o->go(strlen(...)); }
class P { private function on(Closure $f) { echo 'P', $f('abc'); } function go(callable $c) { try { $this->on($c); } catch (TypeError $e) { echo explode(', called', $e->getMessage())[0]; } echo "\n"; } }
class Q extends P { function on(mixed $f) { echo 'Q'; } } (new Q)->go('strlen'); (new Q)->go(strlen(...));
class K { public $f; function __construct(Closure $f) { $this->f = $f; } } class L extends K { function __construct(callable $f) { echo 'L'; } }
function mk(callable $c) { try { new K($c); echo 'K'; } catch (TypeError $e) { echo explode(', called', $e->getMessage())[0]; } new L($c); echo "\n"; } mk('strlen'); mk(strlen(...));
"#,
    );
    assert_eq!(
        out,
        r#"B::on(): Argument #1 ($f) must be of type Closure, string given
B3
B::on(): Argument #1 ($f) must be of type Closure, string given
B3
D::on(): Argument #1 ($g) must be of type Closure, string given
D3
E::on(): Argument #1 ($f) must be of type Closure, string given
E3
P::on(): Argument #1 ($f) must be of type Closure, string given
P3
K::__construct(): Argument #1 ($f) must be of type Closure, string givenL
KL
"#,
    );
}

/// A generator method checks its `Closure` parameter when it is called, by implementation.
#[test]
fn test_generator_closure_parameter_checks_the_selected_implementation() {
    let out = compile_and_run(
        r#"<?php
interface I { function gen(Closure $f): iterable; }
class B implements I { function gen(callable $f): iterable { yield $f('abc'); } }
class C implements I { function gen(Closure $f): iterable { yield $f('abc'); } }
function go(I $a, callable $c) { try { foreach ($a->gen($c) as $x) echo $x; } catch (TypeError $e) { echo explode(', called', $e->getMessage())[0]; } echo "\n"; }
foreach ([new B, new C] as $o) { go($o, 'strlen'); go($o, strlen(...)); }
"#,
    );
    assert_eq!(
        out,
        r#"3
3
C::gen(): Argument #1 ($f) must be of type Closure, string given
3
"#,
    );
}

/// A `?Foo` parameter overridden as `mixed` accepts any value for the overriding class.
#[test]
fn test_overridden_class_parameter_accepts_what_the_override_accepts() {
    let out = compile_and_run(
        r#"<?php
class Foo { public $n = 1; }
class A { function on(?Foo $f) { echo 'A', $f?->n; } }
class B extends A { function on(mixed $f) { echo 'B', gettype($f); } }
function go(A $a, mixed $c) { try { $a->on($c); } catch (TypeError $e) { echo explode(', called', $e->getMessage())[0]; } echo "\n"; }
foreach ([new A, new B] as $o) { go($o, new Foo); go($o, null); go($o, 'x'); }
"#,
    );
    assert_eq!(
        out,
        r#"A1
A
A::on(): Argument #1 ($f) must be of type ?Foo, string given
Bobject
BNULL
Bstring
"#,
    );
}

/// A parent method whose override takes any `callable` still refuses a function name itself.
#[test]
fn test_overridden_closure_parameter_refuses_a_name_on_the_declaring_class() {
    let out = compile_and_run(
        r#"<?php class A { function on(Closure $f) { echo 'A'; } } class B extends A { function on(callable $f) { echo 'ok'; } } function go(A $a, callable $c) { $a->on($c); } try { go(new A, 'strlen'); } catch (TypeError $e) { echo explode(', called', $e->getMessage())[0]; } go(new A, fn() => 1); echo PHP_EOL;
"#,
    );
    assert_eq!(
        out,
        r#"A::on(): Argument #1 ($f) must be of type Closure, string givenA
"#,
    );
}

/// A pure closure literal whose `Closure` parameter refuses the argument keeps the surrounding
/// `catch (TypeError)`, called directly, through `|>`, by name, unpacked or through a variable.
#[test]
fn test_discarded_closure_literal_calls_keep_their_type_error() {
    let out = compile_and_run(
        r#"<?php
class Inv { function __invoke() { return 1; } }
function run(callable $c): void {
    try { (function (Closure $f): int { return 1; })($c); echo 'no'; } catch (TypeError $e) { echo 'caught'; }
    try { $c |> (function (Closure $f): int { return 1; }); echo 'no'; } catch (TypeError $e) { echo 'caught'; }
    try { $c |> (fn(?Closure $f): int => 1); echo 'no'; } catch (TypeError $e) { echo 'caught'; }
    try { (static fn(Closure|array $f): int => 1)(f: $c); echo 'no'; } catch (TypeError $e) { echo 'caught'; }
    try { (function (Closure $f, int $d = 1): int { return 1; })(...[$c]); echo 'no'; } catch (TypeError $e) { echo 'caught'; }
    $k = function (Closure $f): int { return 1; };
    try { $k($c); echo 'no'; } catch (TypeError $e) { echo 'caught'; }
    try { $c |> $k; echo 'no'; } catch (TypeError $e) { echo 'caught'; }
    echo "\n";
}
run('strlen'); run(new Inv()); run(fn() => 1);
echo strlen(...) |> (fn(Closure $f): int => $f('abcd')), "\n";
"#,
    );
    assert_eq!(
        out,
        r#"caughtcaughtcaughtcaughtcaughtcaughtcaught
caughtcaughtcaughtcaughtcaughtcaughtcaught
nonononononono
4
"#,
    );
}

/// elephc extension: a static `callable(T): U` property shares its representation with `Closure`
/// but takes any callable, while the `?Closure` one beside it refuses all but closures.
#[test]
fn test_static_callable_signature_properties_accept_every_callable() {
    let out = compile_and_run(
        r#"<?php
class T { static function dbl(int $x): int { return $x * 2; } function __invoke(int $x): int { return $x + 100; } }
class H { static callable(int): int $s; static null|callable(int): int $n = null; static ?Closure $c = null; }
function go(callable $c): void {
    H::$s = $c; H::$n = $c; echo (H::$s)(5), ' ', (H::$n)(6), ' ';
    try { H::$c = $c; echo (H::$c)(7); } catch (TypeError $e) { echo $e->getMessage(); }
    echo "\n";
}
go('abs'); go([T::class, 'dbl']); go(new T); go(fn(int $x): int => -$x);
"#,
    );
    assert_eq!(
        out,
        r#"5 6 Cannot assign string to property H::$c of type ?Closure
10 12 Cannot assign array to property H::$c of type ?Closure
105 106 Cannot assign T to property H::$c of type ?Closure
-5 -6 -7
"#,
    );
}

/// A piped value reaching a `Closure` parameter is released once, whether the callee accepts or
/// refuses it, for a function, a closure literal and a closure held in a variable.
#[test]
fn test_piped_closure_arguments_are_released_once() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Inv { function __invoke() { return 1; } }
function f(Closure $f): int { return 1; }
function run(callable $c): void {
    try { echo $c |> f(...); } catch (TypeError $e) { echo 'T'; }
    try { echo $c |> (fn(?Closure $f): int => 2); } catch (TypeError $e) { echo 'T'; }
    $k = function (Closure $f): int { return 3; };
    try { echo $c |> $k; } catch (TypeError $e) { echo 'T'; }
}
run('strlen'); run(new Inv()); run(fn() => 1);
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "TTTTTT123");
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// A `Closure` function returning a literal on one path and a runtime value on another promises
/// neither the literal's parameters nor its return type, through `if`, ternary, `match`, a
/// variable, `switch`, `try`, methods, closures and pipes.
#[test]
fn test_unresolvable_callable_return_leaves_the_result_signature_unknown() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function pick(mixed $v): Closure { if ($v === null) { return fn(int $x): int => $x + 1; } return $v; }
function viaCallable(callable $c, bool $b): callable { if ($b) { return fn(int $x): int => $x + 1; } return $c; }
function tern(mixed $v): Closure { return $v === null ? fn(int $x): int => $x + 1 : $v; }
function mat(mixed $v): Closure { return match (true) { $v === null => fn(int $x): int => $x + 1, default => $v }; }
function viaVar(mixed $v): Closure { $r = fn(int $x): int => $x + 1; if ($v !== null) { $r = $v; } return $r; }
function sw(mixed $v): Closure { switch ($v === null) { case true: return fn(int $x): int => $x + 1; default: return $v; } }
function tr(mixed $v): Closure { try { if ($v === null) { return fn(int $x): int => $x + 1; } return $v; } finally { echo ''; } }
class P {
    function pick(mixed $v): Closure { if ($v === null) { return fn(int $x): int => $x + 1; } return $v; }
    static function spick(mixed $v): Closure { if ($v === null) { return fn(int $x): int => $x + 1; } return $v; }
}
function takesStr(string $s): string { return "[$s]"; }
function takesInt(int $i): int { return $i * 2; }
$s = fn(string $s): string => "<$s>";
$five = fn(int $s): string => "5";
$p = new P;
echo pick($s)("b"), viaCallable($s, false)("b"), tern($s)("b"), mat($s)("b"), viaVar($s)("b"), sw($s)("b"), tr($s)("b"), $p->pick($s)("b"), P::spick($s)("b"), "\n";
echo pick($five)(7) + 1, ' ', takesStr(pick($five)(7)), ' ', takesInt(pick($five)(7)), ' ', pick($five)(7) . 'x', ' ', gettype(pick($five)(7)), "\n";
var_dump(pick($five)(7) === "5", pick($five)(7) == 5, pick(null)(7) === 8, $p->pick($five)(7) === "5", P::spick($five)(7) . "z");
$f = pick($five); $r = $f(1); echo $r . 'y', $r + 1, gettype($r), "\n";
$g = pick($s); echo $g("q"), strlen($g("qq")), "\n";
$arrow = fn(mixed $v): Closure => pick($v); echo $arrow($s)("arrow"), ' ', $arrow($five)(1) + 2, "\n";
$lit = function (mixed $v): Closure { if ($v === null) { return fn(int $x): int => $x + 1; } return $v; }; echo $lit($s)("lit"), ' ', $lit(null)(1), "\n";
$fl = pick(fn(float $x): float => $x / 2); echo $fl(3.0) + 1, ' ', gettype($fl(1.0)), "\n";
$ar = pick(fn(int $n): array => [$n, $n]); echo count($ar(4)), "\n";
echo "b" |> pick($s), "\n";
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        r#"<b><b><b><b><b><b><b><b><b>
6 [5] 10 5x string
bool(true)
bool(true)
bool(true)
bool(true)
string(2) "5z"
5y6string
<q>4
<arrow> 7
<lit> 2
2.5 double
2
<b>
"#,
    );
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// Returns that agree keep their signature, next to `null` and direct recursion.
#[test]
fn test_agreeing_callable_returns_keep_their_shared_signature() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function same(bool $b): Closure { if ($b) { return fn(int $x): int => $x + 1; } return fn(int $x): int => $x + 2; }
function maybe(bool $b): ?Closure { if ($b) { return null; } return fn(int $x): int => $x + 2; }
function rec(int $n): Closure { if ($n > 0) { return rec($n - 1); } return fn(string $x): string => $x . '!'; }
class Q { function rec(int $n): Closure { if ($n > 0) { return $this->rec($n - 1); } return fn(string $x): string => $x . '!'; }
 static function srec(int $n): Closure { if ($n > 0) { return self::srec($n - 1); } return fn(string $x): string => $x . '?'; } }
function takesInt(int $i): int { return $i * 2; }
echo takesInt(same(true)(1)) + 1, ' ', takesInt(same(false)(1)), ' ', takesInt(maybe(false)(3)), ' ', strlen(rec(2)("ab")), ' ', (new Q)->rec(2)("cd"), ' ', Q::srec(1)("ef"), "\n";
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        r#"5 6 10 3 cd! ef?
"#,
    );
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// An interface `Closure` slot holds only a callable's descriptor. For a wider implementation any
/// other value throws a catchable `TypeError` (PHP passes it); callables of every form still work.
#[test]
fn test_widened_closure_parameter_refuses_values_its_slot_cannot_hold() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Inv { function __invoke() { return 'inv'; } function m() { return 'm'; } }
interface I { function on(Closure $f); }
class M implements I { function on(mixed $f) { echo gettype($f), "\n"; } }
class N implements I { function on(?callable $f) { echo $f(), "\n"; } }
function run(callable $f): void { try { $f(); } catch (TypeError $e) { echo explode(', called', $e->getMessage())[0], "\n"; } }
function viaI(I $i, mixed $c): void { $i->on($c); }
function name(): string { return 'name'; }
foreach ([null, 5, 1.5, true, "no such", [1], new stdClass(), fn() => 'fn'] as $v) { run(fn() => viaI(new M(), $v)); }
foreach (["name", [new Inv(), 'm'], new Inv(), fn() => 'fn'] as $v) { run(fn() => viaI(new N(), $v)); }
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        r#"I::on(): Argument #1 ($f) must be of type Closure, null given
I::on(): Argument #1 ($f) must be of type Closure, int given
I::on(): Argument #1 ($f) must be of type Closure, float given
I::on(): Argument #1 ($f) must be of type Closure, true given
I::on(): Argument #1 ($f) must be of type Closure, string given
I::on(): Argument #1 ($f) must be of type Closure, array given
I::on(): Argument #1 ($f) must be of type Closure, stdClass given
object
name
m
inv
fn
"#,
    );
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// An override declaring `callable` checks its own value on entry, so a nullable or union callable
/// still compiles at the `Closure` parameter it widens, for instance, abstract and `static::` calls.
#[test]
fn test_override_declaring_callable_accepts_nullable_and_union_callables() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class T { static function m() {} }
function d($v): string { return is_array($v) ? 'array' : (is_object($v) ? get_class($v) : var_export($v, true)); }
class A { function on(?Closure $f) { echo "A\n"; } function arr(Closure|array $f) { echo "A\n"; } }
class B extends A { function on(?callable $f) { echo 'B ', d($f), "\n"; } function arr(callable|array $f) { echo 'B ', d($f), "\n"; } }
class C extends A { function on(callable|int|null $f) { echo 'C ', d($f), "\n"; } }
abstract class P { abstract function on(?Closure $f); }
class Q extends P { function on(?callable $f) { echo 'Q ', d($f), "\n"; } }
class S { static function on(?Closure $f) { echo "S\n"; } static function go(callable|int $c): void { static::on($c); } }
class U extends S { static function on(?callable $f) { echo 'U ', d($f), "\n"; } }
function viaA(A $a, callable|int $c): void { $a->on($c); }
function viaArr(A $a, ?callable $c): void { $a->arr($c); }
function viaP(P $p, callable|int $c): void { $p->on($c); }
function run(callable $f): void { try { $f(); } catch (TypeError $e) { echo explode(', called', $e->getMessage())[0], "\n"; } }
foreach (['strlen', ['T', 'm'], fn() => 1, 5] as $v) {
    run(fn() => viaA(new B(), $v));
    run(fn() => viaA(new C(), $v));
    run(fn() => viaP(new Q(), $v));
    run(fn() => U::go($v));
}
foreach (['strlen', ['T', 'm'], fn() => 1, null] as $v) { run(fn() => viaArr(new B(), $v)); }
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        r#"B 'strlen'
C 'strlen'
Q 'strlen'
U 'strlen'
B array
C array
Q array
U array
B Closure
C Closure
Q Closure
U Closure
B::on(): Argument #1 ($f) must be of type ?callable, int given
C 5
Q::on(): Argument #1 ($f) must be of type ?callable, int given
U::on(): Argument #1 ($f) must be of type ?callable, int given
B 'strlen'
B array
B Closure
B::arr(): Argument #1 ($f) must be of type callable|array, null given
"#,
    );
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}
