//! Purpose:
//! End-to-end codegen tests for overrides and interface implementations that rename the
//! variadic parameter of the method they replace.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - The caller packs the collector from the static receiver's signature while the callee reads
//!   it under its own name, so each fixture calls through the renamed and the original side.
//! - Every fixture is plain PHP, so `ELEPHC_PHP_CHECK=1` compares it against the interpreter.

use super::*;

/// A renamed collector receives direct, parent-typed and empty calls, spreads with string keys,
/// and named arguments that match either declaration's collector name.
#[test]
fn test_override_renames_variadic_parameter() {
    let out = compile_and_run(
        r#"<?php
class M { function m(int ...$r) { return json_encode($r); } }
class M2 extends M { function m(int ...$q) { return "m2" . json_encode($q); } }
function viaParent(M $x, array $a): string {
    return $x->m(1, 2) . $x->m() . $x->m(...$a) . $x->m(q: 7, r: 9);
}
echo (new M2)->m(1, 2), "\n";
echo viaParent(new M2, ['x' => 1, 'y' => 2]), "\n";
echo viaParent(new M, ['x' => 1, 'y' => 2]), "\n";
$keyed = ['k' => 3];
echo (new M2)->m(...$keyed), (new M2)->m(...[4, 5]);
"#,
    );
    assert_eq!(
        out,
        concat!(
            "m2[1,2]\n",
            "m2[1,2]m2[]m2{\"x\":1,\"y\":2}m2{\"q\":7,\"r\":9}\n",
            "[1,2][]{\"x\":1,\"y\":2}{\"q\":7,\"r\":9}\n",
            "m2{\"k\":3}m2[4,5]",
        )
    );
}

/// Implementations rename the collector of an interface method, also after regular parameters,
/// in an enum, and when two parent interfaces already disagree on the name.
#[test]
fn test_interface_implementation_renames_variadic_parameter() {
    let out = compile_and_run(
        r#"<?php
interface I { function m(string $a, int ...$r); }
interface J { function m(string $a, int ...$s); }
interface K extends I, J {}
class C implements K { function m(string $a, int ...$q) { return $a . count($q) . json_encode($q); } }
enum E implements I { case A; function m(string $a, int ...$q) { return "e" . $a . json_encode($q); } }
function viaI(I $x, array $a): string { return $x->m("a", 1, 2) . $x->m("b") . $x->m("c", ...$a); }
function viaJ(J $x, array $a): string { return $x->m("d", ...$a); }
echo viaI(new C, ['x' => 1]), "\n", viaI(E::A, ['x' => 1]), "\n", viaJ(new C, ['y' => 2]);
"#,
    );
    assert_eq!(
        out,
        "a2[1,2]b0[]c1{\"x\":1}\nea[1,2]eb[]ec{\"x\":1}\nd1{\"y\":2}"
    );
}

/// Renaming combines with static dispatch, by-reference collectors, and a widened element type,
/// including one that names the class being declared.
#[test]
fn test_renamed_variadic_static_by_reference_and_widened() {
    let out = compile_and_run(
        r#"<?php
class M {
    static function s(int ...$r) { return json_encode($r); }
    static function go(array $a) { return static::s(1, 2) . static::s(...$a); }
    function ref(int &...$r) { foreach ($r as &$v) { $v = 0; } }
    function wide(int ...$r) { return json_encode($r); }
    function untyped(...$r) { return json_encode($r); }
    function objects(M2 ...$r) { return "p" . count($r); }
}
class M2 extends M {
    static function s(int ...$q) { return "s2" . json_encode($q); }
    function ref(int &...$q) { foreach ($q as &$v) { $v = $v + 5; } }
    function wide(mixed ...$q) { return "w2" . json_encode($q); }
    function untyped(mixed ...$q) { return "u2" . json_encode($q); }
    function objects(M ...$q) { return "o2" . count($q); }
}
function viaParent(M $x, array $keyed): string {
    $a = 1;
    $b = 2;
    $x->ref($a, $b);
    return $a . "," . $b . $x->wide(1, 2) . $x->wide(...$keyed) . $x->objects(new M2, new M2)
        . $x->untyped(1, 2) . $x->untyped(...$keyed);
}
echo M::go(['x' => 1]), M2::go(['x' => 1]), "\n";
echo viaParent(new M, ['x' => 1]), "\n", viaParent(new M2, ['x' => 1]), (new M2)->wide("s");
"#,
    );
    assert_eq!(
        out,
        concat!(
            "[1,2]{\"x\":1}s2[1,2]s2{\"x\":1}\n",
            "0,0[1,2]{\"x\":1}p2[1,2]{\"x\":1}\n",
            "6,7w2[1,2]w2{\"x\":1}o22u2[1,2]u2{\"x\":1}w2[\"s\"]",
        )
    );
}

/// PHP 8.5 makes `Closure` a subtype of `callable`, so a `callable` collector widens a `Closure`
/// one. Earlier versions reject the declaration.
#[test]
fn test_renamed_variadic_widens_closure_to_callable() {
    let out = compile_and_run(
        r#"<?php
class P {
    function m(Closure ...$a) { return "P" . count($a); }
    function n(?Closure ...$a) { return "P"; }
}
class C extends P {
    function m(callable ...$z) { return "C" . count($z) . $z[0]("abc"); }
    function n(?callable ...$z) { return "n" . count($z); }
}
interface I { function k(Closure ...$a); }
class K implements I { function k(callable ...$a) { return "K" . count($a); } }
function viaP(P $p) { return $p->m(fn($s) => $s . "!", fn($s) => 1) . $p->n(null, fn() => 1); }
function viaI(I $i, array $f) { return $i->k(fn() => 1, fn() => 2) . $i->k(...$f); }
echo viaP(new P), viaP(new C), (new C)->m('strlen'), viaI(new K, [fn() => 3]);
"#,
    );
    assert_eq!(out, "P2PC2abc!n2C13K2K1");
}

/// Every `Closure` is an object, so an `object` collector widens a `Closure` one, under the same
/// name or another, in instance, static and interface methods.
#[test]
fn test_variadic_widens_closure_to_object() {
    let out = compile_and_run(
        r#"<?php
class P { function f(Closure ...$xs) { return "p" . count($xs); } static function s(Closure ...$xs) { return "p"; } }
class C extends P {
    function f(object ...$xs) { $o = "c" . count($xs); foreach ($xs as $x) { $o .= get_class($x) . (is_object($x) ? "y" : "n") . ($x instanceof Closure ? "y" : "n"); } return $o; }
    static function s(object ...$xs) { return "s" . count($xs); }
}
class D extends P { function f(?object ...$items) { return "d" . count($items); } }
interface I { function k(Closure ...$c); }
class K implements I { function k(object ...$c) { return "k" . count($c); } }
function viaP(P $p, array $f) { return $p->f(fn() => 1, fn() => 2) . $p->f(...$f); }
function viaI(I $i) { return $i->k(fn() => 1, fn() => 2); }
$f = [fn() => 3];
echo viaP(new P, $f), "|", viaP(new C, $f), "|", viaP(new D, $f), "|", viaI(new K), "|", (new C)->f(new P), "|", (new D)->f(null, new P), "|", C::s(new P);
"#,
    );
    assert_eq!(out, "p2p1|c2ClosureyyClosureyyc1Closureyy|d2d1|k2|c1Pyn|d2|s1");
}

/// A `Closure` and an `object` are stored differently, so these collectors share one storage:
/// late static, constructor, by-reference and retained elements keep their class.
#[test]
fn test_variadic_object_override_reads_closure_elements() {
    let out = compile_and_run(
        r#"<?php
interface I { function __construct(Closure ...$c); }
class K implements I { function __construct(object ...$c) { echo get_class($c[0]), count($c); } }
class Z { static function s(Closure ...$c) { return "z"; } static function t() { return static::s(fn() => 1); } }
class Y extends Z { static function s(object ...$c) { return get_class($c[0]); } }
class P { function f(Closure ...$c) { return "p"; } function r(Closure &...$c) { return "p"; } }
class Q extends P {
    public array $kept = [];
    function f(object ...$c) { usort($c, fn($a, $b) => 0); $this->kept = $c; return get_class($c[0]); }
    function r(object &...$c) { $o = get_class($c[0]); $c[0] = new Z; return $o; }
}
function viaP(P $p, int $n) { return $p->f(function () use ($n) { return $n; }, fn() => 2); }
function viaR(P $p) { $a = fn() => 1; return $p->r($a) . get_class($a); }
echo Z::t(), Y::t();
new K(new Z);
new K(fn() => 1, new Z);
$q = new Q;
for ($i = 0; $i < 20; $i++) { $last = viaP($q, $i); }
echo $last, count($q->kept), get_class($q->kept[1]), viaP(new P, 1), viaR(new P), viaR($q);
"#,
    );
    assert_eq!(out, "zClosureZ1Closure2Closure2ClosureppClosureClosureZ");
}

/// An interface call with positional arguments only reaches a `callable` collector too. PHP 8.5
/// accepts the declaration; earlier versions reject it.
#[test]
fn test_interface_closure_variadic_calls_callable_implementation() {
    let out = compile_and_run(
        r#"<?php
interface I { function k(Closure ...$c); }
class K implements I { function k(callable ...$c) { return count($c) . $c[1](); } }
function viaI(I $i) { return $i->k(fn() => 1, fn() => "b"); }
echo viaI(new K), (new K)->k('trim', fn() => "c");
"#,
    );
    assert_eq!(out, "2b2c");
}
