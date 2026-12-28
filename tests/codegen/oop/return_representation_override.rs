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

/// Verifies a function without a declared return follows the return types of the overrides its
/// parent-typed receiver can reach, through callers, methods, properties and arrays, whichever
/// class is declared first. Expected output is copied from PHP 8.3.
#[test]
fn test_untyped_functions_forward_the_return_of_an_untyped_override() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class H { public $p; public static $s; function set(A $o) { $this->p = $o->m(1); self::$s = outer($o); return $this->p; } }
class A { function m(int $x) { return $x; } }
class B extends A { function m(int $x) { return "s$x"; } }
class C extends A { function m(int $x): string { return "c$x"; } }
class V { function id(A $o) { return outer($o); } }
function outer(A $o) { return inner($o); }
function inner(A $o) { return $o->m(4); }
function viaMethod(A $o) { return (new V)->id($o); }
function rec(A $o, int $n) { if ($n == 0) return $o->m(5); return rec($o, $n - 1); }
function arr(A $o) { return [$o->m(6)]; }
foreach ([1, 2, 3] as $k) {
    $o = $k == 1 ? new A : ($k == 2 ? new B : new C);
    var_dump(inner($o), outer($o), viaMethod($o), rec($o, 2), arr($o)[0]);
    $h = new H;
    var_dump($h->set($o), $h->p, H::$s);
}
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        "int(4)\nint(4)\nint(4)\nint(5)\nint(6)\nint(1)\nint(1)\nint(4)\n\
         string(2) \"s4\"\nstring(2) \"s4\"\nstring(2) \"s4\"\nstring(2) \"s5\"\nstring(2) \"s6\"\n\
         string(2) \"s1\"\nstring(2) \"s1\"\nstring(2) \"s4\"\n\
         string(2) \"c4\"\nstring(2) \"c4\"\nstring(2) \"c4\"\nstring(2) \"c5\"\nstring(2) \"c6\"\n\
         string(2) \"c1\"\nstring(2) \"c1\"\nstring(2) \"c4\"\n"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Source shared by the callable-dispatch tests: every way to call a method bound from a
/// parent-typed receiver, over an untyped and a declared override.
const BOUND_OVERRIDE_SOURCE: &str = r#"<?php
class A { function m(int $x) { return $x; } function __invoke($x) { return $x; } }
class B extends A { function m(int $x) { return "s$x"; } function __invoke($x) { return "i$x"; } }
class C extends A { function m(int $x): string { return "c$x"; } }
class D extends B { }
function f1(A $o) { $c = $o->m(...); return $c(3); }
function f2(A $o) { return ($o->m(...))(5); }
function f3(A $o) { return array_map($o->m(...), [7])[0]; }
function f4(A $o) { return call_user_func($o->m(...), 8); }
function f5(A $o) { $c = [$o, 'm']; return $c(9); }
function f6(A $o) { return call_user_func($o, 1) . call_user_func_array($o, [2]) . $o(3); }
function f7(A $o) { $c = Closure::fromCallable([$o, 'm']); return $c(4); }
function show(A $o) { var_dump(f1($o), f2($o), f3($o), f4($o), f5($o), f6($o), f7($o)); }
show(new A); show(new B); show(new C); show(new D);
"#;

/// Output of [`BOUND_OVERRIDE_SOURCE`], copied from PHP 8.3.
fn bound_override_output() -> String {
    let ints = "int(3)\nint(5)\nint(7)\nint(8)\nint(9)\nstring(3) \"123\"\nint(4)\n".to_string();
    let strings = |tag: &str, invoked: &str| {
        let line = |n: &str| format!("string(2) \"{tag}{n}\"\n");
        format!(
            "{}{}{}{}{}string({}) \"{invoked}\"\n{}",
            line("3"), line("5"), line("7"), line("8"), line("9"), invoked.len(), line("4"),
        )
    };
    format!("{ints}{}{}{}", strings("s", "i1i2i3"), strings("c", "123"), strings("s", "i1i2i3"))
}

/// Verifies a callable bound to a parent-typed receiver runs the override of the receiver's
/// runtime class and keeps its return type.
#[test]
fn test_bound_method_callables_run_the_runtime_override() {
    assert_eq!(compile_and_run(BOUND_OVERRIDE_SOURCE), bound_override_output());
}

/// Verifies the late-bound callables release every bound receiver, argument and result.
#[test]
fn test_bound_method_callables_run_the_runtime_override_heap_clean() {
    let out = compile_and_run_with_heap_debug(BOUND_OVERRIDE_SOURCE);
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, bound_override_output());
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies late-bound callables on an abstract parent, with stack-passed and variadic
/// arguments, and with an override that returns its own argument (which the caller must not
/// release twice). Expected output is copied from PHP 8.3.
#[test]
fn test_bound_method_callables_pass_arguments_to_the_runtime_override() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
abstract class S { abstract function m(int $x); function via(int $x) { return ($this->m(...))($x); } }
class T extends S { function m(int $x) { return $x + 1; } }
class U extends S { function m(int $x) { return "u$x"; } }
function ab(S $o) { $c = $o->m(...); return [$c(2), $o->via(3)]; }
echo json_encode([ab(new T), ab(new U)]), "\n";
class M1 { function big($a, $b, $c, $d, $e, $f, $g, $h, $i) { return $a + $i; } }
class M2 extends M1 { function big($a, $b, $c, $d, $e, $f, $g, $h, $i) { return "$a-$i"; } }
function bg(M1 $o) { $c = $o->big(...); return [$c(1,2,3,4,5,6,7,8,9), call_user_func($c, 1,2,3,4,5,6,7,8,9)]; }
echo json_encode([bg(new M1), bg(new M2)]), "\n";
class R1 { function f(string $a, int ...$r) { return $a . count($r); } }
class R2 extends R1 { function f(string $a, int ...$r) { return array_sum($r); } }
function va(R1 $o) { $c = $o->f(...); return $c("z", 1, 2, 3); }
echo json_encode([va(new R1), va(new R2)]), "\n";
class K1 { function id($v) { return [1]; } }
class K2 extends K1 { function id($v) { return $v; } }
function kk(K1 $o, $n) { $c = $o->id(...); return $c(str_repeat("k", $n)); }
echo json_encode([kk(new K1, 3), kk(new K2, 3)]), "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        "[[3,4],[\"u2\",\"u3\"]]\n[[10,10],[\"1-9\",\"1-9\"]]\n[\"z3\",6]\n[[1],\"kkk\"]\n"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies array callbacks bound to a parent-typed receiver run the override, while a callable
/// bound to a private method keeps the declaring class's own method. Expected output is copied
/// from PHP 8.3.
#[test]
fn test_array_callbacks_run_the_runtime_override_and_private_methods_stay_bound() {
    let out = compile_and_run(
        r#"<?php
class A {
    function cmp($a, $b) { return $a - $b; }
    function keep($x) { return $x > 1; }
    function add($c, $x) { return $c + $x; }
    function each($v, $k) { echo "A$k=$v;"; }
    private function own($x) { return "A$x"; }
    function callOwn() { $c = $this->own(...); return $c(1) . ($this->own(...))(2); }
}
class B extends A {
    function cmp($a, $b) { return $b - $a; }
    function keep($x) { return $x < 3; }
    function add($c, $x) { return $c * $x; }
    function each($v, $k) { echo "B$k=$v;"; }
    function own($x) { return "B$x"; }
}
function run(A $o) {
    $v = [3, 1, 2]; usort($v, $o->cmp(...)); echo implode(',', $v), "|";
    $v = [3, 1, 2]; usort($v, [$o, 'cmp']); echo implode(',', $v), "|";
    $v = [3, 1, 2]; $c = $o->cmp(...); uasort($v, $c); echo implode(',', $v), "|";
    $v = [3 => 1, 1 => 1, 2 => 2]; uksort($v, $o->cmp(...)); echo implode(',', array_keys($v)), "|";
    echo implode(',', array_filter([1, 2, 3], $o->keep(...))), "|";
    echo array_reduce([1, 2, 3], $o->add(...), 4), "|";
    $v = [5, 6]; array_walk($v, $o->each(...));
    echo $o->callOwn(), "\n";
}
run(new A);
run(new B);
"#,
    );
    assert_eq!(
        out,
        "1,2,3|1,2,3|1,2,3|1,2,3|2,3|10|A0=5;A1=6;A1A2\n\
         3,2,1|3,2,1|3,2,1|3,2,1|1,2|24|B0=5;B1=6;A1A2\n"
    );
}

/// Verifies late-static and object-receiver calls of an untyped static method read the override's
/// own return type. Expected output is copied from PHP 8.3.
#[test]
fn test_untyped_static_overrides_keep_their_return_type() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class A {
    static function m(int $x) { return $x; }
    static function g() { return static::m(4); }
    static function k() { $c = static::m(...); return $c(5); }
    function i() { return $this->m(6); }
}
class B extends A { static function m(int $x) { return "s$x"; } }
function g(A $o) { return $o->m(7); }
var_dump(A::g(), B::g(), A::k(), B::k(), (new A)->i(), (new B)->i(), g(new A), g(new B), A::m(8), B::m(8));
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        "int(4)\nstring(2) \"s4\"\nint(5)\nstring(2) \"s5\"\nint(6)\nstring(2) \"s6\"\n\
         int(7)\nstring(2) \"s7\"\nint(8)\nstring(2) \"s8\"\n"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies an untyped property that held a scalar takes a `mixed` value with its runtime type.
#[test]
fn test_scalar_property_slot_takes_a_mixed_write() {
    let out = compile_and_run(
        r#"<?php
class H { public $p; public $d = 5; function a() { $this->p = 3; } function b(mixed $m) { $this->p = $m; $this->d = $m; } }
$h = new H; $h->a(); var_dump($h->p, $h->d); $h->b("str"); var_dump($h->p, $h->d);
"#,
    );
    assert_eq!(out, "int(3)\nint(5)\nstring(3) \"str\"\nstring(3) \"str\"\n");
}
