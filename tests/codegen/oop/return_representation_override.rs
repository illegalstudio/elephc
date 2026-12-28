//! Purpose:
//! End-to-end codegen tests for overrides whose return type travels in a different shape than
//! the method they replace (`mixed` parent, `int` or `string` child), called through the parent.
//!
//! Called from:
//! - `cargo test --test codegen_tests_oop` through the OOP test module.
//!
//! Key details:
//! - A call through the parent type reads the parent's return representation, so the override is
//!   reached through a retired vtable slot whose EIR adapter boxes its result. `static::m()` and
//!   `static::m(...)` do the same through the static vtable and its source-ABI table.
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

/// Verifies declared and untyped static overrides that all return strings reach a `static::`
/// caller of an untyped abstract or concrete ancestor.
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

/// Verifies declared static overrides that return in another shape than a `mixed`, untyped or
/// abstract ancestor keep their values and called class through `static::m()`. Expected output is
/// copied from PHP.
#[test]
fn test_declared_static_return_override_through_late_static_call() {
    let out = compile_and_run(
        r#"<?php
class A { static function s(string $x): mixed { return 1; } static function late() { return static::s("w"); } }
class B extends A { static function s(string $x): string { return $x; } }
var_dump(A::late(), B::late());
class U { static function s(string $x) { return 1; } static function late() { return static::s("w"); } }
class V extends U { static function s(string $x): string { return $x; } }
class W extends V { static function s(string $x): string { return $x . static::class; } }
class X extends W {}
var_dump(U::late(), V::late(), W::late(), X::late());
abstract class G { abstract static function s(string $x); static function late() { return static::s("w"); } }
class G1 extends G { static function s(string $x): string { return $x; } }
class G2 extends G { static function s(string $x): int { return 5; } }
class G3 extends G { static function s(string $x): void { } }
class G4 extends G { static function s(string $x) { return 1.5; } }
class G5 extends G { static function &s(string $x): string { $q = "r" . $x; return $q; } }
var_dump(G1::late(), G2::late(), G3::late(), G4::late(), G5::late());
class M1 { static function v(): mixed { return 1; } static function a() { return static::v(); } }
class M2 extends M1 { static function v(): int|string { return "u"; } static function b() { return static::v(); } }
class M3 extends M2 { static function v(): string { return "s"; } static function c() { return static::v(); } }
class M4 extends M3 { static function v(): string { return "4"; } }
echo json_encode([M1::a(), M2::a(), M2::b(), M3::a(), M3::b(), M3::c(), M4::a(), M4::b(), M4::c()]), "\n";
"#,
    );
    assert_eq!(
        out,
        "int(1)\nstring(1) \"w\"\n\
         int(1)\nstring(1) \"w\"\nstring(2) \"wW\"\nstring(2) \"wX\"\n\
         string(1) \"w\"\nint(5)\nNULL\nfloat(1.5)\nstring(2) \"rw\"\n\
         [1,\"u\",\"u\",\"s\",\"s\",\"s\",\"4\",\"4\",\"4\"]\n"
    );
}

/// Verifies the static adapters forward every argument shape: `func_num_args()` collectors and
/// variadics (the physical table), by-reference, stack-passed and first-class callable calls (the
/// source-ABI table), generators, interface declarations and `static::` from an instance method.
/// Expected output is copied from PHP.
#[test]
fn test_static_return_override_adapters_forward_every_argument_shape() {
    let out = compile_and_run(
        r#"<?php
class A {
  static function s(string $x): mixed { return 1; }
  static function n(int ...$x): mixed { return func_num_args(); }
  static function g($a = 1): mixed { return func_num_args(); }
  static function r(array &$a): mixed { $a[] = 1; return 0; }
  static function i(): iterable { return [1]; }
  static function many(int $a, float $b, string $c, string $d, string $e, int $f, int $g): mixed { return 1; }
  static function fcc() { return static::s(...); }
  static function all() { $q = [9]; $z = static::r($q); $l = []; foreach (static::i() as $v) $l[] = $v;
    return [static::n(1, 2, 3), static::g(), static::g(1, 2, 3), $z, $q, $l, static::many(1, 2.5, "c", "d", "e", 6, 7)]; }
  function inst() { return [static::s("i"), $this->s("j")]; }
}
class B extends A {
  static function s(string $x): string { return static::class . $x; }
  static function n(int ...$x): int { return 10 + func_num_args(); }
  static function g($a = 1): string { return "g" . func_num_args() . $a; }
  static function r(array &$a): float { $a[] = 2; return 2.5; }
  static function i(): Generator { yield 7; yield 8; }
  static function many(int $a, float $b, string $c, string $d, string $e, int $f, int $g): string { return "$a$b$c$d$e$f$g"; }
}
class C extends B {}
echo json_encode([A::fcc()("f"), A::all(), (new A)->inst()]), "\n";
echo json_encode([B::fcc()("f"), B::all(), (new B)->inst()]), "\n";
echo json_encode([array_map(C::fcc(), ["m", "n"]), C::all()]), "\n";
interface I { static function mk(string $x): mixed; }
abstract class M implements I { static function go() { return static::mk("m"); } static function gc() { return static::mk(...); } }
class M1 extends M { static function mk(string $x): string { return $x; } }
class M2 extends M { static function mk(string $x): ?int { return null; } }
class M3 extends M { static function mk(string $x): bool { return true; } }
echo json_encode([M1::go(), M2::go(), M3::go(), M1::gc()("x"), M3::gc()("x")]), "\n";
"#,
    );
    assert_eq!(
        out,
        r#"[1,[3,0,3,0,[9,1],[1],1],[1,1]]
["Bf",[13,"g01","g31",2.5,[9,2],[7,8],"12.5cde67"],["Bi","Bj"]]
[["Cm","Cn"],[13,"g01","g31",2.5,[9,2],[7,8],"12.5cde67"]]
["m",null,true,"x",true]
"#
    );
}

/// Verifies the static return adapters release every value they box, also when the override
/// throws and when the call goes through a first-class callable.
#[test]
fn test_static_return_override_adapters_are_heap_clean() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class A {
    static function s(string $x): mixed { return [$x]; }
    static function late(string $v) { return static::s($v); }
    static function made() { return static::s(...); }
}
class B extends A { static function s(string $x): string { return $x . "b"; } }
class C extends A { static function s(string $x): array { return [$x, "c"]; } }
class D extends A { static function s(string $x): int { throw new Exception($x); } }
abstract class G { abstract static function s(string $x); static function late(string $v) { return static::s($v); } }
class G1 extends G { static function s(string $x): string { return str_repeat($x, 2); } }
class G2 extends G { static function s(string $x): int { return strlen($x); } }
function size($v): int { return is_array($v) ? count($v) : (is_int($v) ? $v : strlen($v)); }
$n = 0;
for ($i = 0; $i < 100; $i++) {
    $v = "v" . ($i % 10);
    $n += size(A::late($v)) + size(B::late($v)) + size(C::late($v));
    $n += size(B::made()($v)) + size(C::made()($v));
    $n += size(G1::late($v)) + size(G2::late($v));
    try { $n += size(D::late($v)); } catch (Exception $e) { $n += strlen($e->getMessage()); }
}
echo $n, "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "1900\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies declared overrides of one abstract declaration that return in different shapes each
/// keep their value, for instance methods as well: neither an untyped declaration's guess nor one
/// override's type may stand for the whole family. Expected output is copied from PHP.
#[test]
fn test_abstract_declaration_keeps_a_return_shape_every_override_can_reach() {
    let out = compile_and_run(
        r#"<?php
abstract class A { abstract function s(string $x); function late() { return $this->s("w"); } }
class B extends A { function s(string $x): string { return $x; } }
class C extends A { function s(string $x): int { return 5; } }
var_dump((new B)->late(), (new C)->late());
abstract class F { abstract function f(); function late() { return $this->f(); } }
class F1 extends F { function f(): float { return 1.5; } }
var_dump((new F1)->late());
abstract class T { abstract function m(): mixed; function late() { return $this->m(); } abstract static function t(): mixed; static function lt() { return static::t(); } }
class T1 extends T { function m(): string { return "m"; } static function t(): string { return "t"; } }
class T2 extends T { function m(): int { return 6; } static function t(): int { return 7; } }
var_dump((new T1)->late(), (new T2)->late(), T1::lt(), T2::lt());
"#,
    );
    assert_eq!(
        out,
        "string(1) \"w\"\nint(5)\nfloat(1.5)\n\
         string(1) \"m\"\nint(6)\nstring(1) \"t\"\nint(7)\n"
    );
}

/// Verifies every supported target publishes the static adapters in both static tables, and a
/// source-ABI adapter for the method that counts its arguments.
#[test]
fn test_static_return_override_adapters_reach_both_static_tables_on_all_targets() {
    let dir = make_cli_test_dir("elephc_static_return_override_targets");
    std::fs::write(
        dir.join("main.php"),
        r#"<?php
class A {
    static function s(string $x): mixed { return 1; }
    static function g($a = 1): mixed { return func_num_args(); }
    static function late() { return [static::s("w"), static::g(1, 2)]; }
    static function made() { return static::s(...); }
}
class B extends A {
    static function s(string $x): string { return $x; }
    static function g($a = 1): string { return "g" . func_num_args(); }
}
echo json_encode([A::late(), B::late(), B::made()("m")]);
"#,
    )
    .expect("write fixture");
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let mut command = elephc_cli_command(&dir);
        command.args(["--emit-asm", "--target", target]);
        if target.starts_with("ios") {
            command.args(["--emit", "staticlib"]);
        }
        let output = command.arg("main.php").output().expect("failed to run elephc CLI");
        assert!(output.status.success(), "{target}: {}", String::from_utf8_lossy(&output.stderr));
        let assembly = std::fs::read_to_string(dir.join("main.s")).expect("emitted assembly");
        let entries: Vec<&str> = assembly
            .lines()
            .filter_map(|line| line.trim().strip_prefix(".quad "))
            .filter(|entry| entry.contains("vtnarrow"))
            .collect();
        // `s` has one adapter in both tables; `g` has a physical one and a source-ABI one.
        assert_eq!(entries.len(), 4, "{target}: {entries:?}");
        assert_eq!(entries[0], entries[2], "{target}: {entries:?}");
        assert_ne!(entries[1], entries[3], "{target}: {entries:?}");
        for entry in entries {
            let definition = format!("{entry}:");
            assert!(
                assembly.lines().any(|line| line.trim_start().starts_with(&definition)),
                "{target}: {entry} is not defined"
            );
        }
    }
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
