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
