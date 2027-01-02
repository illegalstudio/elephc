//! Purpose:
//! End-to-end codegen tests for overrides whose return type travels in a different shape than
//! the method they replace (`mixed` parent, `int` or `string` child), called through the parent.
//!
//! Called from:
//! - `cargo test --test codegen_tests_oop` through the OOP test module.
//!
//! Key details:
//! - A call through the parent type reads the parent's return representation, so the override is
//!   reached through a retired vtable slot, instance or static, whose EIR adapter boxes its result.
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
/// result in the ancestor's representation. `Kept` mixes a declared override, reached through the
/// static slot adapter, with an untyped one.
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
var_dump(Kept::viaStatic(1), KeptDeclared::viaStatic(1), KeptUntyped::viaStatic(1));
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

/// Verifies that `static::` in an ancestor reads declared overrides in the type they return.
///
/// The declared overrides sit behind a static slot adapter. It has to forward the called class
/// (`Named`), reach the body of a deeper override (`Deeper`), and convert for untyped, `mixed`,
/// union and nullable ancestors. Expected output is copied from PHP.
#[test]
fn test_static_declared_override_returns_through_ancestor() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class P { static function z(int $n) { return 1; } static function w(int $n) { return static::z($n); } }
class A extends P { static function z(int $n): string { return "decl"; } }
var_dump(P::w(1), A::w(1));
class M { static function z(int $n) { return 1; } static function w(int $n) { return static::z($n); } }
class MInt extends M { static function z(int $n): int { return $n * 7; } }
class MStr extends M { static function z(int $n) { return str_repeat("u", $n); } }
class Inherits extends MInt { }
class Deeper extends MInt { static function z(int $n): int { return $n + 100; } static function v(int $n) { return static::z($n); } }
class Named extends MStr { static function z(int $n): array { return [$n, static::class]; } }
class NamedChild extends Named { }
for ($i = 2; $i < 4; $i++) {
    var_dump(M::w($i), MInt::w($i), MStr::w($i), Inherits::w($i), Deeper::w($i), Deeper::v($i));
    echo json_encode([Named::w($i), NamedChild::w($i)]), "\n";
}
class D {
    static function u(): int|string { return 1; } static function uu() { return static::u(); }
    static function m(): mixed { return null; } static function mm() { return static::m(); }
    static function q(): ?int { return null; } static function qq(): ?int { return static::q(); }
}
class DC extends D {
    static function u(): string { return str_repeat("s", 2); }
    static function m(): float { return 1.5; }
    static function q(): int { return 9; }
}
var_dump(D::uu(), DC::uu(), D::mm(), DC::mm(), D::qq(), DC::qq());
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        r#"int(1)
string(4) "decl"
int(1)
int(14)
string(2) "uu"
int(14)
int(102)
int(102)
[[2,"Named"],[2,"NamedChild"]]
int(1)
int(21)
string(3) "uuu"
int(21)
int(103)
int(103)
[[3,"Named"],[3,"NamedChild"]]
int(1)
string(2) "ss"
NULL
float(1.5)
NULL
int(9)
"#
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies the callable forms of a late static call, and what an adapter must not disturb:
/// argument counts, override defaults, by-reference parameters and backtraces.
#[test]
fn test_static_return_adapter_preserves_calls() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class P {
    static function z(int $n) { return 1; }
    static function map(int $n) { return array_map([static::class, 'z'], [$n, 2]); }
    static function fcc(int $n) { $f = static::z(...); return $f($n); }
    static function cuf(int $n) { return call_user_func([static::class, 'z'], $n); }
    function inst(int $n) { return static::z($n); }
    static function args($x = 0, $y = 5, ...$r) { return func_num_args() + $x; }
    static function callArgs() { return [static::args(), static::args(1), static::args(1, 2, 3)]; }
    static function ref(array &$a, $v) { $a[] = $v; return 1; }
    static function callRef() { $a = [0]; $r = static::ref($a, 7); return [$r, $a]; }
    static function trace() { return 1; }
    static function callTrace() { return static::trace(); }
}
class A extends P {
    static function z(int $n): string { return "decl$n"; }
    static function args($x = 10, $y = 6, ...$r): string { return func_num_args() . "|$x|$y|" . count($r); }
    static function ref(array &$a, $v): string { $a[] = "x$v"; return "ref"; }
    static function trace(): string { $s = ""; foreach (debug_backtrace() as $f) { $s .= $f['function'] . ","; } return $s; }
}
echo json_encode([P::map(1), A::map(1), P::fcc(1), A::fcc(1), P::cuf(1), A::cuf(1)]), "\n";
echo json_encode([(new P)->inst(1), (new A)->inst(1), P::callArgs(), A::callArgs()]), "\n";
echo json_encode([P::callRef(), A::callRef(), P::callTrace(), A::callTrace()]), "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        r#"[[1,1],["decl1","decl2"],1,"decl1",1,"decl1"]
[1,"decl1",[0,2,4],["0|10|6|0","1|1|6|0","3|1|2|1"]]
[[1,[0,7]],["ref",[0,"x7"]],1,"trace,callTrace,"]
"#
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies abstract declarations whose overrides declare return types in several shapes.
///
/// No body corrects an untyped declaration's guessed `int`, and a declared one took the type of
/// its last override, so the adapters converted every other result through the wrong type.
#[test]
fn test_abstract_declaration_with_declared_overrides() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
abstract class P {
    abstract static function s(int $n); static function viaStatic(int $n) { return static::s($n); }
    abstract function i(int $n); function viaThis(int $n) { return $this->i($n); }
    abstract static function d(int $n): mixed; static function viaDeclared(int $n) { return static::d($n); }
}
class A extends P {
    static function s(int $n): string { return str_repeat("s", $n); }
    function i(int $n): string { return str_repeat("i", $n); }
    static function d(int $n): string { return str_repeat("d", $n); }
}
class B extends P {
    static function s(int $n): ?int { return null; }
    function i(int $n): void { }
    static function d(int $n): ?int { return null; }
}
abstract class Mid extends P { abstract static function s(int $n): int|string; }
class C extends Mid {
    static function s(int $n): int { return $n; }
    function i(int $n): int { return $n; }
    static function d(int $n): never { throw new Exception("never"); }
}
var_dump(A::viaStatic(3), B::viaStatic(3), C::viaStatic(3));
var_dump((new A)->viaThis(3), (new B)->viaThis(3), (new C)->viaThis(3));
var_dump(A::viaDeclared(3), B::viaDeclared(3));
try { C::viaDeclared(3); } catch (Exception $e) { echo $e->getMessage(), "\n"; }
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        r#"string(3) "sss"
NULL
int(3)
string(3) "iii"
NULL
int(3)
string(3) "ddd"
NULL
never
"#
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies that an adapter keeps an override's defaults and `func_num_args()` when the caller
/// omits optional arguments but passes unknown names, which a source variadic collects.
///
/// Not run under heap debug: a variadic method that calls `func_num_args()` leaks its argument
/// snapshot with or without an adapter.
#[test]
fn test_return_adapter_keeps_defaults_beside_named_variadic_tail() {
    let out = compile_and_run(
        r#"<?php
class P {
    static function one($x = 0, ...$r): mixed { return func_num_args(); }
    static function two($x = 0, $y = 1, ...$r): mixed { return func_num_args(); }
    static function calls() {
        return [
            static::one(extra: 7), static::one(1, extra: 7), static::one(), static::one(1, 2),
            static::two(5, k: 8, l: 9), static::two(5, 6, k: 8), static::two(1, 2, 3, ...['q' => 4]),
        ];
    }
    function inst($x = 0, ...$r): mixed { return func_num_args(); }
    function instCalls() { return [$this->inst(extra: 7), $this->inst(1, extra: 7), $this->inst()]; }
}
class A extends P {
    const D = "dd";
    static function one($x = 10, ...$r): string { return func_num_args() . "|$x|" . json_encode($r); }
    static function two($x = 10, $y = self::D, ...$r): string { return func_num_args() . "|$x|$y|" . json_encode($r); }
    function inst($x = 10, ...$r): string { return func_num_args() . "|$x|" . json_encode($r); }
}
echo json_encode([P::calls(), (new P)->instCalls()]), "\n";
foreach (A::calls() as $line) { echo $line, "\n"; }
foreach ((new A)->instCalls() as $line) { echo $line, "\n"; }
"#,
    );
    assert_eq!(
        out,
        r#"[[0,1,0,2,1,2,3],[0,1,0]]
0|10|{"extra":7}
1|1|{"extra":7}
0|10|[]
2|1|[2]
1|5|dd|{"k":8,"l":9}
2|5|6|{"k":8}
3|1|2|{"0":3,"q":4}
0|10|{"extra":7}
1|1|{"extra":7}
0|10|[]
"#
    );
}

/// Verifies the same defaults behind a required parameter, which the adapter never leaves out.
#[test]
fn test_return_adapter_keeps_defaults_after_a_required_parameter() {
    let out = compile_and_run(
        r#"<?php
class P {
    static function one(int $a, $x = 0, ...$r): mixed { return func_num_args(); }
    static function calls() { return [static::one(1), static::one(1, extra: 7), static::one(1, 2, extra: 7), static::one(1, 2, 3)]; }
    function inst(int $a, $x = 0, ...$r): mixed { return func_num_args(); }
    function instCalls() { return [$this->inst(1), $this->inst(1, extra: 7), $this->inst(1, 2, 3)]; }
}
class A extends P {
    static function one($a, $x = 10, ...$r): string { return func_num_args() . "|$a|$x|" . json_encode($r); }
    function inst($a, $x = 10, ...$r): string { return func_num_args() . "|$a|$x|" . json_encode($r); }
}
echo json_encode([P::calls(), (new P)->instCalls()]), "\n";
foreach (A::calls() as $line) { echo $line, "\n"; }
foreach ((new A)->instCalls() as $line) { echo $line, "\n"; }
"#,
    );
    assert_eq!(
        out,
        r#"[[1,1,2,3],[1,1,3]]
1|1|10|[]
1|1|10|{"extra":7}
2|1|2|{"extra":7}
3|1|2|[3]
1|1|10|[]
1|1|10|{"extra":7}
3|1|2|[3]
"#
    );
}

/// Verifies that an untyped abstract by-reference declaration takes its override's return type.
///
/// Both sides return a reference cell, so nothing converts between them: a caller reading the
/// declaration's guessed `int` would read the string cell as an integer.
#[test]
fn test_abstract_by_reference_declaration_takes_override_type() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
abstract class P {
    abstract function &f();
    abstract static function &s();
    static function viaStatic() { var_dump(static::s()); }
}
class A extends P {
    public string $v = "str";
    function &f(): string { return $this->v; }
    static function &s(): string { $a = str_repeat("a", 3); return $a; }
}
function viaParent(P $p) { var_dump($p->f()); }
viaParent(new A); A::viaStatic();
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        r#"string(3) "str"
string(3) "aaa"
"#
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies a `#[ReturnTypeWillChange]` override of a builtin static method whose return type
/// has no conversion to the builtin's: calls through the override's class return its value, and
/// a `static::` call compiled against the builtin's `array` throws instead of misreading it.
#[test]
fn test_tentative_static_override_without_conversion_throws_through_ancestor() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Mid extends DateTimeZone {
    public static function via(): int { return count(static::listIdentifiers()); }
}
class Leaf extends Mid {
    #[ReturnTypeWillChange]
    public static function listIdentifiers(int $timezoneGroup = DateTimeZone::ALL, ?string $countryCode = null): string {
        return str_repeat("x", 3);
    }
}
echo Leaf::listIdentifiers(), "\n";
echo Mid::via() > 10 ? "list" : "bad", "\n";
try { echo Leaf::via(); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        "xxx\nlist\nLeaf::listIdentifiers(): Return value must be of type array, string returned\n"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies that a static date/time method inherited by a user class is emitted when only that
/// class names it: through `static::`, `self::`, or the class itself.
#[test]
fn test_inherited_builtin_static_methods_are_emitted_for_subclass_calls() {
    let out = compile_and_run(
        r#"<?php
class Zone extends DateTimeZone {
    public static function late(): int { return count(static::listIdentifiers()); }
}
class Day extends DateTime {
    public static function own(): string { return self::createFromFormat("Y-m-d", "2020-01-02")->format("Y/m/d"); }
}
class Fixed extends DateTimeImmutable {}
echo Zone::late() > 10 ? "list" : "bad", "\n", Day::own(), "\n";
echo Fixed::createFromFormat("Y-m-d", "2021-03-04")->format("Y/m/d"), "\n";
"#,
    );
    assert_eq!(out, "list\n2020/01/02\n2021/03/04\n");
}
