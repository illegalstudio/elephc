//! Purpose:
//! End-to-end codegen tests for overrides whose parameters travel in a different shape than the
//! ones they replace (`string` parent, `mixed` child), called through the parent or `static::`.
//!
//! Called from:
//! - `cargo test --test codegen_tests_oop` through the OOP test module.
//!
//! Key details:
//! - The caller passes the parent's representation, so the override is reached through a retired
//!   instance- or static-vtable slot whose EIR adapter converts the arguments.
//! - Heap-debug counterparts live in `runtime_gc/parameter_representation_owners.rs`.
//! - Expected output is copied from PHP, except where a test states the difference.

use super::*;

/// Verifies `string` and `int` parameters widened to `mixed` or a union keep their values when
/// the override is reached through the parent type and through `static::`.
#[test]
fn test_widened_scalar_parameters_through_parent_and_late_static_calls() {
    let out = compile_and_run(
        r#"<?php
class A { function m(string $x = "a") { return gettype($x) . $x; } function i(int $x = 1) { return gettype($x) . $x; }
  static function s(string $x = "a") { return gettype($x) . $x; } static function late() { return static::s("w"); } }
class B extends A { function m(mixed $x = "b") { return gettype($x) . $x; } function i(int|string $x = 1) { return gettype($x) . $x; }
  static function s(string|int $x = "a") { return gettype($x) . $x; } }
function v(A $o) { echo $o->m("hi"), " ", $o->i(5), "\n"; }
v(new A); v(new B); echo A::late(), B::late();
"#,
    );
    assert_eq!(out, "stringhi integer5\nstringhi integer5\nstringwstringw");
}

/// Verifies every level of a hierarchy that widens repeatedly, appends a parameter, inherits
/// without redeclaring and overrides again, called through each ancestor type.
#[test]
fn test_repeatedly_widened_parameters_in_deep_hierarchy() {
    let out = compile_and_run(
        r#"<?php
class A { function m(int $x) { return "A" . gettype($x) . $x; } static function s(int $x) { return "A" . gettype($x) . $x; }
  static function late($n) { return static::s($n); } }
class B extends A { function m(int|string $x) { return "B" . gettype($x) . $x; } static function s(?int $x) { return "B" . gettype($x) . $x; }
  static function late2($n) { return static::s($n) . static::s(null); } }
class C extends B { function m(mixed $x, $y = "yy") { return "C" . gettype($x) . $x . $y; } static function s(mixed $x) { return "C" . gettype($x) . $x; }
  static function late3($n) { return static::s("z$n"); } }
class D extends C {}
class E extends D { function m(mixed $x, $y = "yy", int $z = 9) { return "E" . gettype($x) . $x . $y . $z; } static function s(mixed $x) { return "E" . gettype($x) . $x; } }
function a(A $o, $n) { return $o->m($n); }
function b(B $o, $n) { return $o->m($n) . $o->m("s$n"); }
function c(C $o, $n) { return $o->m($n) . $o->m(1.5) . $o->m("t", "k"); }
foreach ([new A, new B, new C, new D, new E] as $o) echo a($o, $argc), "\n";
foreach ([new B, new C, new D, new E] as $o) echo b($o, $argc), "\n";
foreach ([new C, new D, new E] as $o) echo c($o, $argc), "\n";
echo A::late($argc), B::late($argc), C::late($argc), D::late($argc), E::late($argc), "\n";
echo B::late2($argc), C::late2($argc), D::late2($argc), E::late2($argc), "\n";
echo C::late3($argc), D::late3($argc), E::late3($argc), "\n";
"#,
    );
    assert_eq!(
        out,
        "Ainteger1\nBinteger1\nCinteger1yy\nCinteger1yy\nEinteger1yy9\n\
         Binteger1Bstrings1\nCinteger1yyCstrings1yy\nCinteger1yyCstrings1yy\nEinteger1yy9Estrings1yy9\n\
         Cinteger1yyCdouble1.5yyCstringtk\nCinteger1yyCdouble1.5yyCstringtk\nEinteger1yy9Edouble1.5yy9Estringtk9\n\
         Ainteger1Binteger1Cinteger1Cinteger1Einteger1\n\
         Binteger1BNULLCinteger1CNULLCinteger1CNULLEinteger1ENULL\n\
         Cstringz1Cstringz1Estringz1\n"
    );
}

/// Verifies nullable, array, object, float, bool and iterable parameters, abstract parents,
/// trait-provided implementations and a widened method that calls its parent.
#[test]
fn test_widened_non_scalar_abstract_and_trait_parameters() {
    let out = compile_and_run(
        r#"<?php
class P { public $v = 3; }
abstract class A { abstract function m(?int $x); abstract static function s(float $x): string; static function late($n) { return static::s($n + 0.5); }
  function arr(array $x) { return count($x); } function ob(P $p) { return $p->v; } function b(bool $b) { return $b ? "t" : "f"; } }
class B extends A { function m(int|string|null $x) { return gettype($x) . $x; } static function s(float|string $x): string { return gettype($x) . $x; }
  function arr(mixed $x) { return gettype($x) . count($x); } function ob(?P $p) { return gettype($p) . $p->v; } function b(bool|string $b) { return gettype($b); } }
class C extends B { function arr(mixed $x) { $n = 0; foreach ($x as $v) $n += $v; return $n; } function ob(mixed $p) { return get_class($p) . $p->v; } }
function v(A $o, $n) { echo $o->m($n), "|", $o->m(null), "|", $o->arr([1, 2, $n]), "|", $o->arr(["a" => 1, "b" => $n]), "|", $o->ob(new P), "|", $o->b($n > 0), "\n"; }
v(new B, $argc); v(new C, $argc); echo B::late($argc), C::late($argc), "\n";
trait T { static function s(mixed $x) { return "T" . gettype($x) . static::class; } function m(?string $x) { return "T" . ($x ?? "null") . static::class; } }
abstract class Q { abstract static function s(int $x); abstract function m(string $x); static function late(int $n) { return static::s($n); }
  function go(int $n) { return $this->m("g$n") . static::s($n); } }
class R extends Q { use T; } class S extends R {}
class U extends S { static function s($x) { return "U" . parent::s($x); } function m(null|int|string $x) { return "U" . parent::m("$x"); } }
foreach ([new R, new S, new U] as $o) echo $o->go($argc), "\n";
echo R::late($argc), S::late($argc), U::late($argc), "\n";
"#,
    );
    assert_eq!(
        out,
        "integer1|NULL|array3|array2|object3|boolean\ninteger1|NULL|4|2|P3|boolean\ndouble1.5double1.5\n\
         Tg1RTintegerR\nTg1STintegerS\nUTg1UUTintegerU\nTintegerRTintegerSUTintegerU\n"
    );
}

/// Verifies variadics, `func_num_args()` and untyped parameters: the override sees the caller's
/// argument count, and call sites that infer different types per class still agree on the ABI.
#[test]
fn test_widened_variadic_counted_and_untyped_parameters() {
    let out = compile_and_run(
        r#"<?php
class V { function m(string ...$x) { return count($x) . implode(",", $x); } static function s(int ...$x) { return count($x) . implode(",", $x); }
  static function late($n) { return static::s($n, 2); } }
class W extends V { function m(mixed ...$x) { return count($x) . gettype($x[0]) . $x[1]; } static function s(int|string ...$x) { return count($x) . gettype($x[0]) . $x[1]; } }
function vv(V $o, $n) { echo $o->m("hi" . $n, "yo"), "\n"; }
vv(new V, $argc); vv(new W, $argc); echo V::late($argc), W::late($argc), "\n";
class F { function m(string $x = "d") { return func_num_args() . $x; } static function s(int $x = 3) { return func_num_args() . $x; }
  static function late($n) { return static::s($n) . static::s() . static::s(1, 2, 3); } }
class G extends F { function m(mixed $x = "d") { return func_num_args() . gettype($x) . $x; } static function s(int|string $x = 3) { return func_num_args() . gettype($x) . $x . count(func_get_args()); } }
function ff(F $o, $n) { echo $o->m("hi" . $n), $o->m(), $o->m("a", "b"), "\n"; }
ff(new F, $argc); ff(new G, $argc); echo F::late($argc), G::late($argc), "\n";
class K { function m(string $x) { return $x . "K"; } static function s(int $x) { return $x . "K"; } static function late($n) { return static::s($n); } function c(callable $f) { return "K" . $f(3); } }
class L extends K { function m($x) { return gettype($x) . "L"; } static function s($x) { return gettype($x) . "L"; } function c(mixed $f) { return "L" . call_user_func($f, 3); } }
class M extends L { function m($x) { return gettype($x) . "M"; } static function s(mixed $x) { return gettype($x) . "M"; } }
function kk(K $o, $n) { echo $o->m("hi" . $n), $o->c(fn($x) => $x + $n), "\n"; }
function ll(L $o, $n) { echo $o->m("hi" . $n), $o->m($n), "\n"; }
kk(new K, $argc); kk(new L, $argc); kk(new M, $argc); ll(new L, $argc); ll(new M, $argc);
echo K::late($argc), L::late($argc), M::late($argc), "\n";
"#,
    );
    assert_eq!(
        out,
        "2hi1,yo\n2stringyo\n21,22integer2\n\
         1hi10d2a\n1stringhi10stringd2stringa\n1103311integer110integer303integer13\n\
         hi1KK4\nstringLL4\nstringML4\nstringLintegerL\nstringMintegerM\n1KintegerLintegerM\n"
    );
}

/// Verifies by-reference parameters whose cell the override reads in another representation: the
/// new value reaches the caller, also when the override throws.
#[test]
fn test_widened_by_reference_parameters_write_back() {
    let out = compile_and_run(
        r#"<?php
class A { function m(string &$x) { $x .= "A"; } function n(int &$x) { $x = 8; } function p(array &$x) { $x[] = 1; } function f(float &$x) { $x = $x * 2.0; }
  function two(int &$a, string &$b) { $a = 1; $b = "one"; } static function s(string &$x) { $x .= "A"; }
  static function late(int $n) { $q = "w$n"; static::s($q); return $q; } }
class B extends A { function m(mixed &$x) { $x = $x . "B"; if ($x === "boomB") throw new Exception("ex"); } function n(?int &$x) { $x = $x === null ? 1 : 77; }
  function p(mixed &$x) { $x[] = "s"; } function f(mixed &$x) { $x = $x + 0.5; } function two(mixed &$a, string|int &$b) { $a = 2; $b = "two" . gettype($b); }
  static function s(mixed &$x) { $x = $x . "B"; } }
function v(A $o, int $n) { $s = "hi" . $n; $o->m($s); echo $s; $i = 4; $o->n($i); echo $i; $a = [1, 2]; $o->p($a); echo count($a), $a[2];
  $f = 1.25; $o->f($f); echo $f; $k = 5; $z = "zz"; $o->two($k, $z); echo $k, $z, "\n"; }
v(new A, $argc); v(new B, $argc); echo A::late($argc), B::late($argc), "\n";
function t(A $o) { $s = "boom"; try { $o->m($s); } catch (Exception $e) { echo $e->getMessage(); } echo $s, "\n"; }
t(new B);
"#,
    );
    assert_eq!(out, "hi1A8312.51one\nhi1B773s1.752twostring\nw1Aw1B\nexboomB\n");
}

/// Verifies the documented difference from PHP: a value of another type written through a widened
/// by-reference parameter raises a `TypeError` instead of retyping the caller's variable.
#[test]
fn test_widened_by_reference_parameter_rejects_unrepresentable_value() {
    let out = compile_and_run(
        r#"<?php
class A { function n(int &$x) { $x = 5; } }
class B extends A { function n(int|string &$x) { $x = "str"; } }
function v(A $o) { $i = 3; try { $o->n($i); } catch (TypeError $e) { echo $e->getMessage(), " "; } var_dump($i); }
v(new A); v(new B);
"#,
    );
    assert_eq!(
        out,
        "int(5)\nB::n(): value assigned to by-reference parameter $x does not fit the caller's int variable int(3)\n"
    );
}

/// Verifies static overrides whose return travels in another shape, declared or inferred, since
/// the static vtable retires its slots under the same rules as the instance vtable.
#[test]
fn test_static_return_representation_through_late_static_call() {
    let out = compile_and_run(
        r#"<?php
class A { static function s(int $x): mixed { return "A$x"; } static function t(): int|string { return "A"; } static function u(int $x) { return $x; }
  static function w(): ?int { return null; } static function late(int $n) { var_dump(static::s($n), static::t(), static::u($n), static::w()); } }
class B extends A { static function s(int $x): string { return "B$x"; } static function t(): int { return 5; } static function u(int $x) { return "B$x"; } static function w(): int { return 5; } }
class C extends B { static function s(int|string $x): string { return "C$x"; } static function u(mixed $x) { return 1.5; } }
A::late($argc); B::late($argc); C::late($argc);
"#,
    );
    assert_eq!(
        out,
        "string(2) \"A1\"\nstring(1) \"A\"\nint(1)\nNULL\n\
         string(2) \"B1\"\nint(5)\nstring(2) \"B1\"\nint(5)\n\
         string(2) \"C1\"\nint(5)\nfloat(1.5)\nint(5)\n"
    );
}

/// Verifies the other surfaces that read the vtables: late-static callables, dynamic method names,
/// named and unpacked arguments, magic methods, generators and interface-typed abstract parents.
#[test]
fn test_widened_parameters_through_callables_magic_methods_and_generators() {
    let out = compile_and_run(
        r#"<?php
class A { function m(string $x) { return "A" . $x; } static function s(string $x) { return "A" . $x; }
  static function late($n) { $f = static::s(...); $g = [static::class, 's']; return $f("c$n") . $g("d$n") . implode(",", array_map(static::s(...), ["p", "q"])); }
  function __get(string $n) { return "A$n"; } function __call(string $n, array $a) { return "A$n" . count($a); } function __invoke(int $x) { return "A$x"; }
  function g(int $x) { yield $x; } }
class B extends A { function m(mixed $x) { return "B" . gettype($x) . $x; } static function s(mixed $x) { return "B" . gettype($x) . $x; }
  function __get(mixed $n) { return "B" . gettype($n) . $n; } function __call(mixed $n, mixed $a) { return "B$n" . count($a); } function __invoke(int|string $x) { return "B" . gettype($x) . $x; }
  function g(int|string $x) { yield gettype($x); yield $x; } }
function v(A $o, int $n) { $k = 'm'; echo $o->$k("e"), $o?->m("nn"), $o->m(x: "nam"), $o->m(...["sp"]), $o->foo, $o->bar(1, 2), $o($n); foreach ($o->g($n) as $y) echo $y; echo "\n"; }
v(new A, $argc); v(new B, $argc); echo A::late($argc), B::late($argc), "\n";
interface I { static function s(int $x); function m(int $x); }
abstract class J implements I { static function late(int $n) { return static::s($n); } function go(int $n) { return $this->m($n); } }
class K extends J { static function s(int|string $x) { return "K" . gettype($x); } function m(mixed $x) { return "K" . gettype($x); } }
function i(I $i, int $n) { return $i->m($n); }
echo (new K)->go($argc), K::late($argc), i(new K, $argc), "\n";
"#,
    );
    assert_eq!(
        out,
        "AeAnnAnamAspAfooAbar2A11\n\
         BstringeBstringnnBstringnamBstringspBstringfooBbar2Binteger1integer1\n\
         Ac1Ad1Ap,AqBstringc1Bstringd1Bstringp,Bstringq\nKintegerKintegerKinteger\n"
    );
}

/// Verifies instantiated generic classes number their slots alike when a type argument decides
/// whether the override's parameter keeps the parent's representation.
#[test]
fn test_widened_parameters_in_generic_instantiations() {
    let out = compile_and_run(
        r#"<?php
class Base { function m(int $x) { return "base" . $x; } function z() { return "z"; } static function s(int $x) { return "s" . $x; } static function late(int $n) { return static::s($n); } }
class Box<T> extends Base { public T $v; function __construct(T $v) { $this->v = $v; } function m(int|T $x) { return "box" . gettype($x); } function get(): T { return $this->v; } }
function b(Base $b, int $n) { return $b->m($n) . $b->z(); }
echo b(new Base, $argc), b(new Box<int>(3), $argc), b(new Box<string>("q"), $argc), (new Box<string>("q"))->get(), Base::late($argc), "\n";
"#,
    );
    assert_eq!(out, "base1zboxintegerzboxintegerzqs1\n");
}

/// A widened override may keep a required parameter before an optional one. The adapter tells the
/// supplied argument counts apart and must not build a call with fewer than the required ones.
#[test]
fn test_widened_override_with_required_and_optional_parameters() {
    let out = compile_and_run(
        r#"<?php
class A { public function f(string $s, int $k = 0): string { return "a$s$k" . func_num_args(); } }
class B extends A { public function f(mixed $s, int $k = 7): string { return "b$s$k" . func_num_args(); } }
class F { public function g(string $s, int $n = 0, $c = null): string { return "p" . func_num_args(); } }
class G extends F { public function g(string $s, int $n = 0, mixed $c = null): string { return "o" . func_num_args(); } }
function v(A $a, F $f): void { echo $a->f("x"), $a->f("y", 2), $f->g("x"), $f->g("x", 2), $f->g("x", 2, "c"), "\n"; }
v(new A, new F); v(new B, new G);
"#,
    );
    assert_eq!(out, "ax01ay22p1p2p3\nbx71by22o1o2o3\n");
}

/// Generated adapters, for overrides and interfaces alike, are not PHP functions.
#[test]
fn test_generated_adapters_are_not_listed_as_user_functions() {
    let out = compile_and_run(
        r#"<?php
class A { public function f(string $s): string { return "a$s"; } }
class B extends A { public function f(mixed $s): string { return "b$s"; } }
interface I { function g(): int; }
class J implements I { function g(int $z = 1): int { return $z; } }
function q(I $i, A $a): string { return $i->g() . $a->f("s"); }
echo q(new J, new B), ":", implode(",", get_defined_functions()["user"]);
"#,
    );
    assert_eq!(out, "1bs:q");
}

/// Returning a reflection call whose argument forwarding is unsupported compiles to a run-time
/// fatal instead of crashing the compiler, also in the adapter `ReflectionObject` needs.
#[test]
fn test_returning_unsupported_reflection_forwarding_compiles() {
    let out = compile_and_run(
        r#"<?php
class P { public function __construct(public int $a = 1) {} }
function mk(ReflectionClass $r, array $x): object { return $r->newInstance(...$x); }
echo "go"; if ($argc > 5) { mk(new ReflectionClass("P"), [1]); }
"#,
    );
    assert_eq!(out, "go");
}
