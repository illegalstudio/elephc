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
//! - Covers families that declare no return at all: read inside functions, stored in untyped
//!   properties, and selected by `static::`, as well as overrides that widen a parameter.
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

/// Verifies an override with no declared return keeps its own type when a function, a closure or
/// another function reads the call through the parent, also with a widened parameter.
#[test]
fn test_untyped_override_return_read_inside_functions() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class A { function n(int $r) { return $r; } }
class B extends A { function n(int $r) { return "b$r"; } }
class C extends A { function n(int|string $r) { return "c$r"; } }
class N extends A { function n(int $r) { return null; } }
function via(A $o) { return $o->n(1); }
function through(A $o) { return via($o); }
function closed(A $o) { $f = fn() => $o->n(2); return $f(); }
function listed(A $o) { return [$o->n(3), "k" => through($o)]; }
foreach ([new A, new B, new C, new N] as $o) {
    echo json_encode([via($o), through($o), closed($o), listed($o)]), "\n";
}
echo via(new A), via(new B), via(new C), "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        "[1,1,2,{\"0\":3,\"k\":1}]\n\
         [\"b1\",\"b1\",\"b2\",{\"0\":\"b3\",\"k\":\"b1\"}]\n\
         [\"c1\",\"c1\",\"c2\",{\"0\":\"c3\",\"k\":\"c1\"}]\n\
         [null,null,null,{\"0\":null,\"k\":null}]\n\
         1b1c1\n"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies `mixed` and untyped receivers over unrelated classes read each method's own result.
#[test]
fn test_unrelated_classes_return_different_types_through_one_receiver() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class A { function n() { return 1.5; } }
class B { function n() { return 2; } }
class C { function m(int $r) { return $r; } }
class D { function m(int|string $r) { return "d$r"; } }
interface I { function f(); }
class P implements I { function f() { return 7; } }
class Q implements I { function f() { return "q"; } }
function boxed(mixed $o) { return $o->n(); }
function untyped($o) { return $o->n(); }
function arg($o) { return $o->m(1); }
function iface(I $o) { return $o->f(); }
var_dump(boxed(new A), boxed(new B), untyped(new A), untyped(new B));
var_dump(arg(new C), arg(new D), iface(new P), iface(new Q));
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        "float(1.5)\nint(2)\nfloat(1.5)\nint(2)\n\
         int(1)\nstring(2) \"d1\"\nint(7)\nstring(1) \"q\"\n"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies an argument reaches a declared-return override whose parameter is stored differently
/// than the parent's, for instance and late-static calls, and through two retired slots.
#[test]
fn test_override_with_widened_parameter_receives_the_parent_argument() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class A {
    function n(int $r): int { return $r; }
    function s(string $s, ?A $a) { return $s; }
    static function m(int $r): int { return $r; }
    static function late() { return static::m(3); }
}
class B extends A {
    function n(int|string $r): int { return $r + 1; }
    function s(?string $s, $a) { return [$s, $a === null]; }
    static function m(int|string $r): int { return $r + 1; }
}
class C extends B {
    function n($r): int { return $r + 2; }
    static function m($r): int { return $r + 2; }
}
class D extends C { }
function via(A $o) { return [$o->n(3), $o->s("s", null)]; }
function mid(B $o) { return $o->n("4"); }
foreach ([new A, new B, new C, new D] as $o) { echo json_encode(via($o)), "\n"; }
echo A::late(), B::late(), C::late(), D::late(), "\n";
echo mid(new B), mid(new C), mid(new D), "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        "[3,\"s\"]\n[4,[\"s\",true]]\n[5,[\"s\",true]]\n[5,[\"s\",true]]\n3455\n566\n"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies `static::m()` reads the selected override's result whether the family declares its
/// returns or not, and that the override still sees the called class.
#[test]
fn test_late_static_override_returns_through_parent() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class S {
    static function n() { return 1; }
    static function d(): int|string|array { return 1; }
    static function callN() { return static::n(); }
    static function callD() { return static::d(); }
}
class T extends S {
    static function n() { return static::class; }
    static function d(): string { return static::class . "!"; }
}
class U extends S {
    static function n(): float { return 2.5; }
    static function d(): array { return [4, 5]; }
}
class V extends T { }
echo json_encode([S::callN(), T::callN(), U::callN(), V::callN()]), "\n";
echo json_encode([S::callD(), T::callD(), U::callD(), V::callD()]), "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "[1,\"T\",2.5,\"V\"]\n[1,\"T!\",[4,5],\"V!\"]\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies untyped properties fed by such a call hold every override's result, whatever scalar
/// an earlier write or the default gave the slot.
#[test]
fn test_untyped_property_stores_override_results() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class A { function n(int $r) { return $r; } }
class B extends A { function n(int $r) { return "b$r"; } }
class H {
    public $v; public $i = 0; public static $s; public $built;
    function __construct(A $o) { $this->built = $o->n(9); }
    function put(A $o) { $this->i = $o->n(4); }
}
function set(H $h, A $o) { $h->v = 1; $h->v = $o->n(1); H::$s = $o->n(2); }
foreach ([new A, new B] as $o) {
    $h = new H($o); set($h, $o); $h->put($o);
    echo json_encode([$h->v, $h->i, H::$s, $h->built]), "\n";
}
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "[1,4,2,9]\n[\"b1\",\"b4\",\"b2\",\"b9\"]\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies getters and functions that read a property, and a method whose parameter is fed by
/// an override, are checked again when only the writing function's walk boxes that storage.
#[test]
fn test_readers_follow_storage_boxed_by_an_override_result() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class A { function n(int $r) { return $r; } }
class B extends A { function n(int $r) { return "b$r"; } }
class H {
    public $v = 0; public static $s = 0;
    function get() { return $this->v; }
    static function shared() { return self::$s; }
    function both() { return [$this->get(), self::shared()]; }
    function take($x) { return $x; }
}
function read(H $h) { return $h->v; }
function outer(H $h) { return [read($h), $h->get()]; }
function put(H $h, A $o) { $h->v = $o->n(1); H::$s = $o->n(2); }
function feed(H $h, A $o) { return $h->take($o->n(3)); }
$h = new H;
echo json_encode(outer($h)), "\n";
foreach ([new A, new B] as $o) {
    put($h, $o);
    echo json_encode([$h->get(), H::shared(), $h->both(), outer($h), feed($h, $o)]), "\n";
}
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        "[0,0]\n[1,2,[1,2],[1,1],3]\n[\"b1\",\"b2\",[\"b1\",\"b2\"],[\"b1\",\"b1\"],\"b3\"]\n"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies an adapted slot whose ancestor counts its arguments with `func_num_args()` forwards
/// exactly the supplied arguments, and never fewer than the ancestor's required parameters.
#[test]
fn test_adapted_override_counts_arguments_after_required_parameters() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class P {
    function m(string $s, int $f = 0, $c = null): string|false { return "P" . func_num_args() . $s; }
    static function s(string $s, int $f = 0): string|false { return "S" . func_num_args() . $s; }
    static function late(string $s) { return static::s($s) . static::s($s, 2); }
}
class C extends P {
    function m(string $s, int|string $f = 7, mixed $c = "d"): string|false { return "C" . func_num_args() . "$s$f$c;"; }
    static function s(string $s, int|string $f = 7): string|false { return "T" . func_num_args() . "$s$f;"; }
}
class D extends P {
    function m(string $s, int|string $f = 8, mixed $c = "e", int $x = 3): string|false {
        return "D" . func_num_args() . "$s$f$c$x;";
    }
}
function call(P $p) { return $p->m("a") . $p->m("a", 1) . $p->m("a", 1, "q"); }
foreach ([new P, new C, new D] as $o) { echo call($o), "\n"; }
echo P::late("t"), "|", C::late("t"), "|", D::late("t"), "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        "P1aP2aP3a\nC1a7d;C2a1d;C3a1q;\nD1a8e3;D2a1e3;D3a1q3;\nS1tS2t|T1t7;T2t2;|S1tS2t\n"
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

/// Named arguments collected by a source variadic reach a retyped override without counting as
/// arguments, and the parameters their caller omitted still take the override's defaults.
#[test]
fn test_retyped_override_applies_its_defaults_before_a_named_variadic_tail() {
    let out = compile_and_run(
        r#"<?php
class P {
    static function f($x = 0, ...$r): mixed { return "P" . func_num_args() . json_encode([$x, $r]); }
    static function go() { return [static::f(e: 1), static::f(3, e: 1), static::f(3, 4, e: 1)]; }
    function m(string $s, int $a = 1, $b = 2, ...$r): mixed { return "P" . func_num_args() . $s; }
    function run() { return [$this->m("s", e: 1), $this->m("s", 9, e: 1), $this->m("s", 9, 8, 7, e: 1)]; }
}
class C extends P {
    static function f($x = 7, ...$r): string { return "C" . func_num_args() . json_encode([$x, $r]); }
    function m(string $s, int $a = 10, $b = 20, ...$r): string {
        return "C" . func_num_args() . json_encode([$s, $a, $b, $r]);
    }
}
echo implode(" ", P::go()), "\n", implode(" ", C::go()), "\n";
echo implode(" ", (new P)->run()), "\n", implode(" ", (new C)->run()), "\n";
"#,
    );
    assert_eq!(
        out,
        concat!(
            "P0[0,{\"e\":1}] P1[3,{\"e\":1}] P2[3,{\"0\":4,\"e\":1}]\n",
            "C0[7,{\"e\":1}] C1[3,{\"e\":1}] C2[3,{\"0\":4,\"e\":1}]\n",
            "P1s P2s P4s\n",
            "C1[\"s\",10,20,{\"e\":1}] C2[\"s\",9,20,{\"e\":1}] C4[\"s\",9,8,{\"0\":7,\"e\":1}]\n",
        )
    );
}

/// A function that decrements a property served by `__get()` compiles when that method also returns
/// strings and null, although its inferred return leaves the integer out.
#[test]
fn test_function_counting_down_from_a_mixed_magic_property_compiles() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Counter {
    private $count = 3;
    private $label = "x";
    function __get(string $name) {
        if ($name === "total") { return $this->count; }
        if ($name === "title") { return $this->label; }
        return null;
    }
}
function run() {
    $c = new Counter();
    for ($i = $c->total; $i;) { echo --$i; }
    echo $c->title;
}
run();
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "210x");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A function that returns a `foreach` key keeps the string an undeclared `key()` override
/// returns, although the parent's `key()` returns an integer and no call names the method.
#[test]
fn test_foreach_key_from_a_retyped_override_keeps_its_type() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class P implements Iterator {
    protected int $i = 0;
    #[\ReturnTypeWillChange] function current() { return 1; }
    #[\ReturnTypeWillChange] function key() { return 7; }
    function next(): void { $this->i++; }
    function rewind(): void { $this->i = 0; }
    function valid(): bool { return $this->i < 2; }
}
class C extends P {
    #[\ReturnTypeWillChange] function current() { return "v" . $this->i; }
    #[\ReturnTypeWillChange] function key() { return "k" . $this->i; }
}
function firstKey(P $p) { foreach ($p as $k => $v) { return $k; } }
function firstValue(P $p) { foreach ($p as $v) { return $v; } }
function lastKey(P $p) { $r = null; foreach ($p as $k => $v) { $r = $k; } return $r; }
var_dump(firstKey(new P), firstKey(new C), firstValue(new C), lastKey(new P), lastKey(new C));
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        "int(7)\nstring(2) \"k0\"\nstring(2) \"v0\"\nint(7)\nstring(2) \"k1\"\n"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
