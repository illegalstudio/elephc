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

/// Verifies that an ancestor caller reads the box of an untyped override that infers `mixed` alone.
///
/// `Circle::tag()` returns an int or a string. The abstract declaration kept its syntactic `int`
/// guess because only a member whose own type changed widened the family, so `viaThis()` read the
/// box as an integer. Static families were never unified, so `static::tag()` read a descendant's
/// result in the ancestor's representation. `Kept` also has a declared override, which keeps its
/// own representation behind a static adapter.
#[test]
fn test_untyped_override_family_with_boxed_member_reaches_every_caller() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
abstract class Shape {
    abstract function tag($n);
    function viaThis($n) { return $this->tag($n); }
}
class Circle extends Shape {
    function tag($n) { if ($n > 1) { return "circle"; } return $n; }
}
class Base {
    static function tag($n) { return "base"; }
    static function viaStatic($n) { return static::tag($n); }
}
class Child extends Base {
    static function tag($n) { if ($n > 1) { return "child"; } return $n; }
}
class Other extends Base {
    static function tag($n) { return 2.5; }
}
class Kept {
    static function tag(int $n) { return 1; }
    static function viaStatic(int $n) { return static::tag($n); }
}
class KeptDeclared extends Kept { static function tag(int $n): int { return 7; } }
class KeptUntyped extends Kept { static function tag(int $n) { return "u"; } }
$c = new Circle();
var_dump($c->viaThis(1), $c->viaThis(2));
var_dump(Base::viaStatic(1), Child::viaStatic(1), Child::viaStatic(2), Other::viaStatic(1));
var_dump(Kept::viaStatic(1), KeptDeclared::viaStatic(1), KeptUntyped::tag(1));
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        r#"int(1)
string(6) "circle"
string(4) "base"
int(1)
string(5) "child"
float(2.5)
int(1)
int(7)
string(1) "u"
"#
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies `static::m()` reads an override whose declared return travels in another shape.
///
/// Static slots had no adapter, so an ancestor whose return is inferred, or declared `mixed` or a
/// union, read the raw result of a `: string`, `: array` or `: int` override in its own shape and
/// printed an unrelated integer or crashed. Covers overrides of overrides, `static` forwarding
/// into the override, first-class callables, abstract and interface declarations.
#[test]
fn test_declared_static_override_return_reaches_late_static_callers() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Plain {
    static function m($n) { return $n + 1; }
    static function run($n) { return static::m($n); }
    function viaObject($n) { return static::m($n); }
}
class Text extends Plain { static function m($n): string { return "t" . static::class . $n; } }
class Deeper extends Text { static function m($n): string { return "d" . parent::m($n); } }
class Rows extends Plain { static function m($n): array { return [$n, static::class]; } }
class Half extends Plain { static function m($n): float { return $n / 2; } }
class Maybe extends Plain { static function m($n): ?string { return $n > 1 ? "yes" : null; } }
class Inherits extends Text {}
var_dump(Plain::run(1), Text::run(1), Deeper::run(1), Rows::run(1)[1], Half::run(1), Maybe::run(1), Maybe::run(2), Inherits::run(1));
var_dump((new Plain)->viaObject(1), (new Deeper)->viaObject(2));

class Boxed {
    static function m(int $n): mixed { return "b$n"; }
    static function u(): int|string { return 5; }
    static function show(int $n) { $f = static::m(...); var_dump(static::m($n), static::u(), $f($n + 1)); }
}
class Ints extends Boxed {
    static function m(int $n): int { return $n * 2; }
    static function u(): string { return "u" . static::class; }
}
class Triple extends Ints { static function m(int $n): int { return $n * 3; } }
Boxed::show(1); Ints::show(2); Triple::show(3);

abstract class Root {
    abstract static function k($a, $b = 4);
    static function go() { return static::k(1); }
}
class Joined extends Root { static function k($a, $b = 4): string { return "$a-$b"; } }
class Product extends Root { static function k($a, $b = 4) { return $a * 5 + $b; } }
interface Reads { static function z(int $q): mixed; }
abstract class Reader implements Reads { static function t() { return static::z(3); } }
class IntReader extends Reader { static function z(int $q): int { return $q; } }
class TextReader extends Reader { static function z(int $q): string { return "z$q"; } }
var_dump(Joined::go(), Product::go(), IntReader::t(), TextReader::t());
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        r#"int(2)
string(6) "tText1"
string(9) "dtDeeper1"
string(4) "Rows"
float(0.5)
NULL
string(3) "yes"
string(10) "tInherits1"
int(2)
string(9) "dtDeeper2"
string(2) "b1"
int(5)
string(2) "b2"
int(4)
string(5) "uInts"
int(6)
int(9)
string(7) "uTriple"
int(12)
string(3) "1-4"
int(9)
int(3)
string(2) "z3"
"#
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies the static adapter forwards variadics, actual argument counts, by-reference
/// arguments and exceptions to the override.
#[test]
fn test_static_override_adapter_forwards_arguments_and_throws() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class A {
    static function v(...$xs) { return count($xs); }
    static function fa($a) { return func_num_args(); }
    static function r(&$x) { $x .= "!"; return 1; }
    static function t(): mixed { return 1; }
    static function go() {
        $s = "q";
        var_dump(static::v(1, 2, 3), static::v(), static::v(...[4, 5]), static::fa(1, 2, 3), static::r($s), $s);
        try { var_dump(static::t()); } catch (Exception $e) { echo $e->getMessage(), "\n"; }
    }
}
class B extends A {
    static function v(...$xs): string { return implode(",", $xs); }
    static function fa($a): string { return "n" . func_num_args(); }
    static function r(&$x): string { $x .= "?"; return "r$x"; }
    static function t(): string { throw new Exception("thrown by " . static::class); }
}
class C extends B {}
A::go();
C::go();
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        r#"int(3)
int(0)
int(2)
int(3)
int(1)
string(2) "q!"
int(1)
string(5) "1,2,3"
string(0) ""
string(3) "4,5"
string(2) "n3"
string(3) "rq?"
string(2) "q?"
thrown by C
"#
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies an untyped abstract declaration whose overrides all declare their return is read as
/// `mixed` when they differ, instead of through a single override's type, for instance and
/// static methods; that a declared `mixed` is not narrowed to one override either; and that a
/// lone override still gives its type to the callers written in the abstract class.
#[test]
fn test_untyped_abstract_declaration_with_only_declared_overrides() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
abstract class Shape {
    abstract function name($n);
    abstract static function kind($n, $m = 4);
    function viaThis($n) { return $this->name($n); }
    static function viaStatic($n) { return static::kind($n); }
}
class Circle extends Shape {
    function name($n): string { return "circle$n"; }
    static function kind($n, $m = 4): array { return [$n, $m]; }
}
class Square extends Shape {
    function name($n): float { return $n / 2; }
    static function kind($n, $m = 4): string { return "$n-$m"; }
}
abstract class Hinted {
    abstract function any(): mixed;
    function get() { return $this->any(); }
}
class AsInt extends Hinted { function any(): int { return 3; } }
class AsMixed extends Hinted { function any(): mixed { return "m"; } }
class AsText extends Hinted { function any(): string { return "t"; } }
abstract class Alone {
    abstract function label($n);
    function show($n) { return $this->label($n) . "!"; }
    function raw($n) { return $this->label($n); }
}
class Only extends Alone { function label($n): string { return "only$n"; } }
var_dump((new Circle)->viaThis(1), (new Square)->viaThis(1), Circle::viaStatic(2)[1], Square::viaStatic(2));
var_dump((new AsInt)->get(), (new AsMixed)->get(), (new AsText)->get(), (new Only)->show(1), (new Only)->raw(2));
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        r#"string(7) "circle1"
float(0.5)
int(4)
string(3) "2-4"
int(3)
string(1) "m"
string(1) "t"
string(6) "only1!"
string(5) "only2"
"#
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies the adapter behind a retired slot stays out of backtraces and keeps the call's line.
#[test]
fn test_return_adapter_is_hidden_from_backtraces() {
    let out = compile_and_run(
        r#"<?php
class A {
    static function s(): mixed { return 1; }
    function m(): mixed { return 1; }
    static function goStatic() {
        return static::s();
    }
    function go() {
        return $this->m();
    }
}
function show($trace) {
    $lines = [];
    foreach ($trace as $f) { $lines[] = $f["class"] . $f["type"] . $f["function"] . ":" . $f["line"]; }
    return implode(" ", $lines);
}
class B extends A {
    static function s(): string { return show(debug_backtrace()); }
    function m(): string { return show(debug_backtrace()); }
}
echo B::goStatic(), "\n", (new B)->go(), "\n";
"#,
    );
    assert_eq!(out, "B::s:6 A::goStatic:21\nB->m:9 A->go:21\n");
}
