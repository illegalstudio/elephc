//! Purpose:
//! End-to-end codegen tests for overrides whose return type travels in a different shape than
//! the method they replace (`mixed` parent, `int` or `string` child), called through the parent.
//!
//! Called from:
//! - `cargo test --test codegen_tests_oop` through the OOP test module.
//!
//! Key details:
//! - A call through the parent type reads the parent's return representation, so the override is
//!   reached through a retired vtable slot whose EIR adapter boxes its result.
//! - Covers foreach over a typed `Iterator` source and direct calls, user `Iterator`s and
//!   `ArrayIterator` subclasses (also as `ArrayObject` iterator classes), and calls from eval().
//! - Expected output is copied from PHP 8.5.

use super::*;

/// Verifies `current(): int`, `current(): string` and `key(): int` overrides keep their values
/// when foreach or a direct call reaches them through the `mixed`-returning parent.
#[test]
fn test_scalar_return_override_through_mixed_parent() {
    let out = compile_and_run(
        r#"<?php
class Walk implements Iterator {
    protected int $i = 0;
    public function current(): mixed { return "w" . $this->i; }
    public function key(): mixed { return "k" . $this->i; }
    public function next(): void { $this->i++; }
    public function valid(): bool { return $this->i < 2; }
    public function rewind(): void { $this->i = 0; }
}
class IntWalk extends Walk {
    public function current(): int { return $this->i * 10; }
    public function key(): int { return $this->i + 100; }
}
class StrWalk extends Walk { public function current(): string { return "s" . $this->i; } }
class LastWalk extends IntWalk { public function current(): int { return 5; } }
function loop(Walk $w) { foreach ($w as $k => $v) { echo $k, "=>", gettype($v), ":", $v, "\n"; } }
function peek(Walk $w) { $w->rewind(); var_dump($w->current(), $w->key()); }
loop(new IntWalk()); loop(new StrWalk()); loop(new LastWalk());
peek(new IntWalk()); peek(new StrWalk()); peek(new LastWalk());
class KeyIt extends ArrayIterator { public function key(): int { return 7; } }
class StrIt extends ArrayIterator { public function current(): string { return "s" . parent::current(); } }
class IntIt extends ArrayIterator { public function current(): int { return parent::current() * 2; } }
function each_it(ArrayIterator $a) { foreach ($a as $k => $v) { echo $k, "=", $v, "\n"; } }
function first(ArrayIterator $a) { var_dump($a->key(), $a->current()); }
each_it(new KeyIt([1, 2])); each_it(new StrIt([1, 2])); each_it(new IntIt([1, 2]));
first(new KeyIt([1])); first(new StrIt([1])); first(new IntIt([3]));
foreach (new ArrayObject([1, 2], 0, StrIt::class) as $k => $v) { echo "ao ", $k, "=", $v, "\n"; }
foreach (new ArrayObject([1, 2], 0, KeyIt::class) as $k => $v) { echo "ao ", $k, "=", $v, "\n"; }
echo eval('each_it(new KeyIt([4])); first(new StrIt([5])); return "eval";'), "\n";
"#,
    );
    assert_eq!(
        out,
        "100=>integer:0\n\
         101=>integer:10\n\
         k0=>string:s0\n\
         k1=>string:s1\n\
         100=>integer:5\n\
         101=>integer:5\n\
         int(0)\n\
         int(100)\n\
         string(2) \"s0\"\n\
         string(2) \"k0\"\n\
         int(5)\n\
         int(100)\n\
         7=1\n\
         7=2\n\
         0=s1\n\
         1=s2\n\
         0=2\n\
         1=4\n\
         int(7)\n\
         int(1)\n\
         int(0)\n\
         string(2) \"s1\"\n\
         int(0)\n\
         int(6)\n\
         ao 0=s1\n\
         ao 1=s2\n\
         ao 7=1\n\
         ao 7=2\n\
         7=4\n\
         int(0)\n\
         string(2) \"s5\"\n\
         eval\n"
    );
}

/// Verifies the boxed return adapter releases every value it boxes.
#[test]
fn test_scalar_return_override_through_mixed_parent_is_heap_clean() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Cell { public function get(): mixed { return 0; } }
class IntCell extends Cell { public function get(): int { return 3; } }
class StrCell extends Cell { public function get(): string { return str_repeat("x", 3); } }
class StrIt extends ArrayIterator { public function current(): string { return "s" . parent::current(); } }
function take(Cell $c): int { $v = $c->get(); return is_int($v) ? $v : strlen($v); }
function walk(ArrayIterator $it): int { $n = 0; foreach ($it as $v) { $n += strlen($v); } return $n; }
$n = 0;
for ($i = 0; $i < 200; $i++) {
    $n += take(new IntCell()) + take(new StrCell());
    $n += walk(new StrIt([$i, "ab"]));
}
echo $n, "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "2490\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies untyped override families whose members return in different shapes.
///
/// A caller typed as the parent reads the parent's return representation, so an untyped family
/// whose bodies disagree (`int` and `string`, `array` and `int`, empty and `int`, a trait's
/// `float` and `bool`) is boxed as `mixed` throughout, and a declared override of an untyped
/// parent (`g(): int`, `w(): void`) is reached through the boxing adapter.
#[test]
fn test_untyped_override_family_returns_through_parent() {
    let out = compile_and_run(
        r#"<?php
class P { public function f() { return 1; } public function g() { return "s"; } }
class C extends P { public function f() { return "abc"; } public function g(): int { return 5; } }
function cp(P $p) { var_dump($p->f(), $p->g()); }
cp(new C); cp(new P);
class Q { public function f() { return 1.5; } }
class R extends Q { public function f() { return 2; } }
function cq(Q $q) { var_dump($q->f()); }
cq(new R);
class V { public function f() { } public function hook() { } }
class W extends V { public function f() { return 5; } public function hook(): string { return "x"; } }
function cv(V $v) { var_dump($v->f(), $v->hook()); }
cv(new W);
abstract class AP { abstract public function f(); }
class AC extends AP { public function f() { return "ok"; } }
function ca(AP $p) { var_dump($p->f()); }
ca(new AC);
class A1 { public function f() { return [1, 2]; } }
class B1 extends A1 { public function f() { return "str"; } }
class C1 extends B1 { public function f(): int { return 3; } }
function fa(A1 $a) { var_dump($a->f()); }
fa(new A1); fa(new B1); fa(new C1);
var_dump((new C1)->f() + 1);
trait Tr { public function t() { return 1.5; } }
class P3 { use Tr; }
class Q3 extends P3 { public function t() { return true; } }
function ft(P3 $p) { var_dump($p->t()); }
ft(new P3); ft(new Q3);
class P6 { public function w() { return 1; } }
class Q6 extends P6 { public function w(): void { echo "void\n"; } }
function fw(P6 $p) { var_dump($p->w()); }
fw(new Q6);
"#,
    );
    assert_eq!(
        out,
        r#"string(3) "abc"
int(5)
int(1)
string(1) "s"
int(2)
int(5)
string(1) "x"
string(2) "ok"
array(2) {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
string(3) "str"
int(3)
int(4)
float(1.5)
bool(true)
void
NULL
"#
    );
}

/// Verifies widened untyped families and their adapters release every boxed result.
#[test]
fn test_untyped_override_family_returns_are_heap_clean() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class P { public function f() { return 1; } public function g() { return "s"; } }
class C extends P { public function f() { return str_repeat("a", 3); } public function g(): int { return 5; } }
class A1 { public function f() { return [1, 2]; } }
class B1 extends A1 { public function f() { return str_repeat("b", 2); } }
class C1 extends B1 { public function f(): int { return 3; } }
function cp(P $p): int { $f = $p->f(); $g = $p->g(); return (is_int($f) ? $f : strlen($f)) + (is_int($g) ? $g : strlen($g)); }
function fa(A1 $a): int { $v = $a->f(); return is_array($v) ? count($v) : (is_int($v) ? $v : strlen($v)); }
$n = 0;
for ($i = 0; $i < 100 + ($argc > 5 ? 1 : 0); $i++) {
    $n += cp(new C) + cp(new P) + fa(new A1) + fa(new B1) + fa(new C1);
}
echo $n, "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "1700\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies narrower magic-method and interface-method overrides box through the parent type.
///
/// `__invoke()` and `__get()` keep their exact parameter shape, but an `int` override of a
/// `mixed` parent still needs the adapter behind the inherited slot, as `f(): int` does when
/// called through the interface.
#[test]
fn test_magic_method_return_override_through_parent() {
    let out = compile_and_run(
        r#"<?php
interface I { public function f(): mixed; }
class A implements I { public function f(): mixed { return "a"; } public function self() { return $this->f(); } }
class B extends A { public function f(): int { return 42; } }
function ci(I $i) { var_dump($i->f()); }
ci(new B); var_dump((new B)->self());
class C { public function __invoke(): mixed { return "c"; } }
class D extends C { public function __invoke(): int { return 3; } }
function inv(C $c) { var_dump($c()); var_dump($c->__invoke()); }
inv(new D);
class G { public function __get($n): mixed { return "g"; } }
class H extends G { public function __get($n): int { return 4; } }
function gg(G $g) { var_dump($g->zz); var_dump($g->__get("q")); }
gg(new H);
"#,
    );
    assert_eq!(
        out,
        "int(42)\n\
         int(42)\n\
         int(3)\n\
         int(3)\n\
         int(4)\n\
         int(4)\n"
    );
}

/// Verifies untyped `__destruct()` and `__clone()` overrides whose bodies return different
/// shapes (nothing, `never`, an int, a string) keep their own representations: the runtime
/// discards those results, so widening the family to a boxed `mixed` leaked one cell per
/// destroyed or cloned object. Expected output is copied from PHP 8.5.
#[test]
fn test_destructor_and_clone_override_families_are_heap_clean() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class P { public $v; public function __construct() { $this->v = [1]; } public function __destruct() { echo "P|"; } public function __clone() { echo "pc|"; } }
class T extends P { public function __destruct() { echo "T|"; throw new Exception("x"); } public function __clone() { throw new Exception("c"); } }
class U extends P { public function __destruct() { echo "U|"; return 5; } public function __clone() { return "s"; } }
for ($i = 0; $i < 3; $i++) {
    $p = new P(); $q = clone $p; unset($p, $q);
    $u = new U(); $w = clone $u; unset($u, $w);
    try { $t = new T(); unset($t); } catch (Exception $e) { echo "caught|"; }
    try { $c = clone (new T()); } catch (Exception $e) { echo "cc|"; }
}
echo "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        "pc|P|P|U|U|T|caught|T|T|cc|pc|P|P|U|U|T|caught|T|T|cc|pc|P|P|U|U|T|caught|T|T|cc|\n"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies a variadic method whose override narrows the return keeps its retired slot on the
/// physical adapter, so a `func_num_args()` parent links and both bodies see their own
/// argument counts. Expected output is copied from PHP 8.5.
#[test]
fn test_variadic_override_narrowing_the_return_links_and_counts_arguments() {
    let out = compile_and_run(
        r#"<?php
class P { public function f($x = 0, ...$rest): mixed { return func_num_args() + $x - $x; } }
class C extends P { public function f($x = 0, ...$rest): int { return 10 + func_num_args() + $x - $x; } }
function g(P $p) { return $p->f(1, 2, 3); }
var_dump(g(new P()));
var_dump(g(new C()));
var_dump((new C())->f());
"#,
    );
    assert_eq!(out, "int(3)\nint(13)\nint(10)\n");
}

/// Verifies functions and closures calling an untyped method whose overrides return other shapes.
///
/// Functions are resolved before method bodies, so they used to keep the parent's own type and
/// read the override's string or `null` as an integer.
#[test]
fn test_function_reads_the_unified_return_of_an_untyped_override_family() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class A { public function n(int $r) { return $r; } }
class B extends A { public function n(int $r) { return "b$r"; } }
class V { public function n() { } }
class W extends V { public function n() { return null; } }
class X extends W { public function n() { return true; } }
class L { public function n() { return [1]; } }
class M extends L { public function n() { return ["a" => 1]; } }
class K extends A { public function n(int $r) { return parent::n($r) . "k"; } }
function via(A $o) { return $o->n(1); }
function local(A $o) { $x = $o->n(2); return $x; }
function twice(A $o) { return via($o); }
function typed(A $o): string { return $o->n(4); }
function show(A $o) { echo $o->n(3), gettype($o->n(3)), "|"; }
function v(V $o) { return $o->n(); }
function l(L $o) { return $o->n(); }
$c = fn(A $o) => $o->n(5);
foreach ([new A, new B, new K] as $o) {
    show($o);
    var_dump(via($o), local($o), twice($o), typed($o), $c($o));
}
var_dump(v(new V), v(new W), v(new X));
echo json_encode([l(new L), l(new M)]), "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        r#"3integer|int(1)
int(2)
int(1)
string(1) "4"
int(5)
b3string|string(2) "b1"
string(2) "b2"
string(2) "b1"
string(2) "b4"
string(2) "b5"
3kstring|string(2) "1k"
string(2) "2k"
string(2) "1k"
string(2) "4k"
string(2) "5k"
NULL
NULL
bool(true)
[[1],{"a":1}]
"#
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies `static::` calls reaching overrides that return in another representation, inferred
/// or declared, through a grandchild, a variadic, `func_num_args()` and an abstract parent.
#[test]
fn test_static_override_returns_through_late_static_binding() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class P {
    public static function n($a, ...$r) { return $a; }
    public static function k($a) { return [$a]; }
    public static function w() { return static::class; }
    public static function d(): int|string|null { return 1; }
    public static function c() { return func_num_args(); }
    public static function e() { return 1; }
    public static function run($a) {
        return json_encode([static::n($a, 1, 2), static::k($a), static::w(), static::d(), static::c(1, 2, 3), static::e()]);
    }
    public function inst() { return json_encode([static::k("i"), static::d()]); }
}
class Q extends P {
    public static function n($a, ...$r) { return "q" . $a . count($r); }
    public static function k($a) { return "k$a"; }
    public static function w() { return [static::class]; }
    public static function d(): ?string { return static::class; }
    public static function c() { return "c" . func_num_args(); }
    public static function e(): string { return "e"; }
}
class R extends Q {
    public static function d(): string { return "R" . static::class; }
    public static function k($a) { return parent::k($a) . "!"; }
}
class S extends R {}
abstract class F {
    abstract public static function make();
    public static function build() { return static::make(); }
}
class F1 extends F { public static function make() { return 1.5; } }
class F2 extends F { public static function make() { return "two"; } }
function s() { return Q::k("f") . P::n(1); }
foreach (['P', 'Q', 'R', 'S'] as $c) {
    echo $c::run("x"), "\n";
}
echo (new P)->inst(), (new S)->inst(), s(), "\n";
var_dump(F1::build(), F2::build(), Q::d(), S::k(3), P::e(), R::e());
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        r#"["x",["x"],"P",1,3,1]
["qx2","kx",["Q"],"Q","c3","e"]
["qx2","kx!",["R"],"RR","c3","e"]
["qx2","kx!",["S"],"RS","c3","e"]
[["i"],1]["ki!","RS"]kf1
float(1.5)
string(3) "two"
string(1) "Q"
string(3) "k3!"
int(1)
string(1) "e"
"#
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A caller that omits a source variadic's optional arguments reaches a retyped override with the
/// same argument count, and the override applies its own defaults.
#[test]
fn test_retyped_override_sees_only_the_arguments_its_caller_passed() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
class P {
    public static function f($x = 0, ...$r): mixed { return func_num_args(); }
    public static function none() { return static::f(); }
    public static function one() { return static::f(3); }
    public static function many() { return static::f(3, "a", [5]); }
    public function m(string $s, $x = [0], ...$r): mixed { return func_num_args(); }
    public function short() { return $this->m("s"); }
    public function long() { return $this->m("s", [3], "a"); }
}
class C extends P {
    public static function f($x = 7, ...$r): int { return func_num_args() * 10 + $x; }
    public function m(string $s, $x = [1, 2], ...$r): string { return $s . count($x) . func_num_args(); }
}
echo P::none(), " ", P::one(), " ", P::many(), "\n";
echo C::none(), " ", C::one(), " ", C::many(), "\n";
foreach ([new P, new C] as $o) { echo $o->short(), " ", $o->long(), "\n"; }
"##,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        r##"0 1 3
7 13 33
1 3
s21 s13
"##
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// The adapter that converts a retyped override's result is not a PHP frame, neither in
/// `debug_backtrace()` nor in an exception's trace.
#[test]
fn test_retyped_override_adapter_is_absent_from_backtraces() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
function trace() {
    $names = [];
    foreach (debug_backtrace() as $f) { $names[] = ($f['class'] ?? '') . ($f['type'] ?? '') . $f['function']; }
    return implode(" ", $names);
}
class P {
    public static function f(int $x): mixed { return $x; }
    public static function call() { return static::f(1); }
    public function m(int $x): mixed { return $x; }
    public function run() { return $this->m(1); }
}
class C extends P {
    public static function f(int $x): string { return trace(); }
    public function m(int $x): string { return trace(); }
}
echo C::call(), "\n", (new C)->run(), "\n";
class D extends P { public static function f(int $x): int { throw new Exception("e"); } }
try { D::call(); } catch (Exception $e) { echo substr_count($e->getTraceAsString(), "#"), "\n"; }
"##,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        r##"trace C::f P::call
trace C->m P->run
3
"##
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
