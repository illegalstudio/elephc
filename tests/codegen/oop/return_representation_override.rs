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

/// Verifies untyped static overrides that return in different shapes reach a `static::` caller
/// of the ancestor as `mixed`, including from an untyped abstract or interface declaration.
#[test]
fn test_untyped_static_override_family_returns_through_late_static_call() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class A { static function s($x) { return 1; } static function late($v) { return static::s($v); } }
class B extends A { static function s($x) { return "str" . $x; } }
class C extends B { static function s($x) { return [1.5]; } }
class D extends A {}
interface I { static function mk(string $x); }
abstract class M implements I { static function go() { return static::mk("m"); } }
class M1 extends M { static function mk(string $x) { return $x . "!"; } }
class M2 extends M { static function mk(string $x) { return null; } }
class M3 extends M { static function mk(string $x) { return 2.5; } }
for ($i = 0; $i < $argc; $i++) {
    echo json_encode([A::late(1), B::late(1), C::late(1), D::late(1), B::s(2)]), "\n";
    echo json_encode([M1::go(), M2::go(), M3::go()]), "\n";
}
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "[1,\"str1\",[1.5],1,\"str2\"]\n[\"m!\",null,2.5]\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies an untyped abstract static declaration takes the type its implementations declare,
/// and that a declared static override keeps an untyped family that already agrees with it
/// unboxed: a static override has no adapter that would box its result.
#[test]
fn test_declared_static_override_family_returns_through_late_static_call() {
    let out = compile_and_run(
        r#"<?php
abstract class A { abstract static function s(string $x); static function late() { return static::s("w"); } }
class B extends A { static function s(string $x): string { return $x; } }
class C extends A { static function s(string $x) { return $x . "c"; } }
class P { static function s(string $x) { return "p" . $x; } static function late() { return static::s("w"); } }
class Q extends P { static function s(string $x): string { return "q" . $x; } }
class R extends P { static function s(string $x) { return "r" . $x; } }
var_dump(B::late(), C::late(), P::late(), Q::late(), R::late());
"#,
    );
    assert_eq!(
        out,
        "string(1) \"w\"\nstring(2) \"wc\"\nstring(2) \"pw\"\nstring(2) \"qw\"\nstring(2) \"rw\"\n"
    );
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
