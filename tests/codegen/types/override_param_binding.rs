//! Purpose:
//! End-to-end coverage for binding a method call's arguments with the signature of the override
//! the receiver's runtime class selects (#2467), not the signature of its static class.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every expected value is verbatim `php` 8.5 stdout; values reach the calls through a `mixed`
//!   helper so the checker cannot decide the binding.

use super::*;

/// Issue #2467: `Child::m(mixed)` reached through a `Base` receiver gets the value unchanged
/// (it used to see `NULL` after an `Array to string conversion`); `Base` itself still refuses.
#[test]
fn test_parent_typed_call_binds_the_argument_for_a_mixed_override() {
    let out = compile_and_run(
        r#"<?php
class Base { public function m(string $s): string { return "base[$s]"; } }
class Child extends Base { public function m(mixed $s): string { return "child[" . gettype($s) . "]"; } }
function box(mixed $v): mixed { return $v; }
function run(Base $o, mixed $v): void {
    try { echo $o->m($v), "\n"; } catch (TypeError $e) { echo "TE ", explode(', called', $e->getMessage())[0], "\n"; }
}
foreach ([new Child, new Base] as $o) { foreach (["x", null, [1], 5] as $v) { run($o, box($v)); } }
"#,
    );
    assert_eq!(out, r#"child[string]
child[NULL]
child[array]
child[integer]
base[x]
TE Base::m(): Argument #1 ($s) must be of type string, null given
TE Base::m(): Argument #1 ($s) must be of type string, array given
base[5]
"#);
}

/// A `?string` override passes one boxed register where `string` passes two: the call used to
/// read the array from the wrong register and crash.
#[test]
fn test_nullable_override_with_a_second_parameter_receives_its_arguments() {
    let out = compile_and_run(
        r#"<?php
class A { function m(string $s, array $a): string { return "A"; } }
class C extends A { function m(?string $s, array $a): string { return "C[" . var_export($s, true) . "," . count($a) . "]"; } }
function run(A $o, mixed $v) { echo $o->m($v, [1, 2]), "\n"; }
run(new C, "s"); run(new C, json_decode("null")); run(new A, "s");
function typed(A $o) { echo $o->m("t", []), "\n"; } typed(new C);
"#,
    );
    assert_eq!(out, r#"C['s',2]
C[NULL,2]
A
C['t',0]
"#);
}

/// An omitted argument takes the default of the method that runs, not the parent's.
#[test]
fn test_omitted_argument_takes_the_selected_override_default() {
    let out = compile_and_run(
        r#"<?php
class Base { function m($x = 1) { return "base:$x"; } }
class Child extends Base { function m($x = 2) { return "child:$x"; } }
function run(Base $o) { echo $o->m(), "\n"; }
run(new Child); run(new Base);
"#,
    );
    assert_eq!(out, r#"child:2
base:1
"#);
}

/// `int|string` and `?string` parameters box their value like `mixed`, but the parent-typed
/// binding used to convert it (an array to `"Array"`, a float to an int) or refuse it first.
#[test]
fn test_same_representation_wider_override_receives_the_unconverted_value() {
    let out = compile_and_run(
        r#"<?php
class Base { function m(int|string $v) { return "base"; } }
class Child extends Base { function m(mixed $v) { return "child:" . gettype($v); } }
class N { function m(?string $v) { return "n"; } }
class NC extends N { function m(mixed $v) { return "nc:" . var_export($v, true); } }
function box(mixed $v): mixed { return $v; }
function r1(Base $o, mixed $v) { echo $o->m($v), "\n"; }
function r2(N $o, mixed $v) { echo $o->m($v), "\n"; }
r1(new Child, box([1])); r1(new Child, box(1.5)); r2(new NC, box(null)); r2(new NC, box(7));
"#,
    );
    assert_eq!(out, r#"child:array
child:double
nc:NULL
nc:7
"#);
}

/// Three levels with inheriting siblings, named arguments with per-override defaults, an
/// interface with a class and an enum implementation, `?->` skipping argument evaluation for
/// `null`, `$this->m()` reaching a trait method, and variadics.
#[test]
fn test_override_binding_follows_hierarchy_names_interfaces_traits_and_variadics() {
    let out = compile_and_run(
        r#"<?php
function box(mixed $v): mixed { return $v; }
// three levels + inheriting sibling
class L0 { function m(string $s) { return "L0:" . $s; } }
class L1 extends L0 { function m(?string $s) { return "L1:" . var_export($s, true); } }
class L2 extends L1 { function m(mixed $s) { return "L2:" . gettype($s); } }
class L1b extends L1 {}
class L0b extends L0 {}
function t(L0 $o, mixed $v) { try { return $o->m($v); } catch (TypeError $e) { return "TE " . explode(', called', $e->getMessage())[0]; } }
foreach ([new L0, new L1, new L2, new L1b, new L0b] as $o) { echo get_class($o), " ", t($o, box(null)), " | ", t($o, box([1])), " | ", t($o, box("s")), "\n"; }
// named args
class N0 { function m(string $a, int $b = 1) { return "N0 $a $b"; } }
class N1 extends N0 { function m(mixed $a, int $b = 5) { return "N1 " . gettype($a) . " $b"; } }
function nn(N0 $o, mixed $v) { return $o->m(a: $v) . " / " . $o->m(b: 7, a: $v); }
echo nn(new N1, box([1])), "\n", nn(new N0, box("x")), "\n";
// interface + enum implementer
interface I { function m(string $s): string; }
class IC implements I { function m(mixed $s): string { return "IC:" . gettype($s); } }
enum IE: string implements I { case A = 'a'; function m(string $s): string { return "IE:$s"; } }
class ID implements I { function m(string $s): string { return "ID:$s"; } }
function ii(I $o, mixed $v) { try { return $o->m($v); } catch (TypeError $e) { return "TE " . explode(', called', $e->getMessage())[0]; } }
foreach ([new IC, IE::A, new ID] as $o) { echo ii($o, box(null)), " ", ii($o, box("z")), "\n"; }
// nullsafe: arguments not evaluated for null
function side($v) { echo "[side]"; return $v; }
function ns(?L0 $o) { return var_export($o?->m(side(box([2]))), true); }
echo ns(null), " ", ns(new L2), "\n";
// $this-> inside base, trait
trait T { function m(mixed $s) { return "T:" . gettype($s); } }
class B0 { function m(string $s) { return "B0:$s"; } function run(mixed $v) { return $this->m($v); } }
class B1 extends B0 { use T; }
echo (new B1)->run(box([1])), " ", (new B0)->run(box("q")), "\n";
// variadics
class V0 { function m(string ...$xs) { return "V0 " . implode(",", $xs); } }
class V1 extends V0 { function m(mixed ...$xs) { return "V1 " . json_encode($xs); } }
function vv(V0 $o, mixed $a, mixed $b) { return $o->m($a, $b); }
echo vv(new V1, box([1]), box(null)), " ", vv(new V0, box("a"), box("b")), "\n";
"#,
    );
    assert_eq!(out, r#"L0 TE L0::m(): Argument #1 ($s) must be of type string, null given | TE L0::m(): Argument #1 ($s) must be of type string, array given | L0:s
L1 L1:NULL | TE L1::m(): Argument #1 ($s) must be of type ?string, array given | L1:'s'
L2 L2:NULL | L2:array | L2:string
L1b L1:NULL | TE L1::m(): Argument #1 ($s) must be of type ?string, array given | L1:'s'
L0b TE L0::m(): Argument #1 ($s) must be of type string, null given | TE L0::m(): Argument #1 ($s) must be of type string, array given | L0:s
N1 array 5 / N1 array 7
N0 x 1 / N0 x 7
IC:NULL IC:string
TE IE::m(): Argument #1 ($s) must be of type string, null given IE:z
TE ID::m(): Argument #1 ($s) must be of type string, null given ID:z
NULL [side]'L2:array'
T:array B0:q
V1 [[1],null] V0 a,b
"#);
}

/// `static::s()` binds its arguments for the redeclaration the called class runs, with its
/// default.
#[test]
fn test_late_static_call_binds_for_the_redeclaration_it_runs() {
    let out = compile_and_run(
        r#"<?php
function box(mixed $v): mixed { return $v; }
abstract class P { static function s(string $v, int $n = 1) { return "P:$v:$n"; } static function go(mixed $v) { return static::s($v); } function inst(mixed $v) { return static::s($v); } }
class Q extends P { static function s(mixed $v, int $n = 2) { return "Q:" . gettype($v) . ":$n"; } }
class R extends P {}
class Q2 extends Q {}
function t(callable $f) { try { return $f(); } catch (TypeError $e) { return "TE " . explode(', called', $e->getMessage())[0]; } }
echo Q::go(box([1])), " ", R::go(box("x")), " ", t(fn() => R::go(box(null))), " ", (new Q)->inst(box(null)), " ", Q2::go(box(1.5)), "\n";
"#,
    );
    assert_eq!(out, r#"Q:array:2 P:x:1 TE P::s(): Argument #1 ($v) must be of type string, null given Q:NULL:2 Q:double:2
"#);
}

/// Under the caller's `strict_types=1`, the selected `int|string` override accepts an `int` the
/// named `string` method refuses, and still refuses a float.
#[test]
fn test_override_binding_uses_the_caller_strict_types() {
    let out = compile_and_run_files(
        &[("main.php", r#"<?php
declare(strict_types=1);
require 'inc.php';
function box(mixed $v): mixed { return $v; }
function s(SB $o, mixed $v) { try { return $o->m($v); } catch (TypeError $e) { return "TE " . explode(', called', $e->getMessage())[0]; } }
echo s(new SC, box(5)), " ", s(new SB, box(5)), " ", s(new SC, box(1.5)), " ", s(new SC, box("x")), "\n";
"#), ("inc.php", r#"<?php
class SB { function m(string $s) { return "SB:$s"; } }
class SC extends SB { function m(int|string $s) { return "SC:" . gettype($s); } }
"#)],
        "main.php",
    );
    assert_eq!(out, r#"SC:integer TE SB::m(): Argument #1 ($s) must be of type string, int given TE SC::m(): Argument #1 ($s) must be of type string|int, float given SC:string
"#);
}

/// Owned arguments and refusals through every arm, with a temporary receiver, are released.
#[test]
fn test_override_arms_release_their_arguments_under_heap_debug() {
    let output = compile_and_run_with_heap_debug(
        r#"<?php
function box(mixed $v): mixed { return $v; }
class A { function m(string $s, array $a): string { return "A:" . strlen($s) . ":" . count($a); } }
class C extends A { function m(?string $s, array $a): string { return "C:" . var_export($s, true) . ":" . count($a); } }
class D extends A { function m(mixed $s, array $a): string { return "D:" . gettype($s) . ":" . count($a); } }
function make(int $i): A { return [new A, new C, new D][$i % 3]; }
$n = 0;
for ($i = 0; $i < 9; $i++) {
    foreach ([box(null), box(str_repeat("s", 40)), box([1, 2]), box(new stdClass)] as $v) {
        try { $r = make($i)->m($v, [str_repeat("x", 40 + $i), new stdClass]); $n += strlen($r); }
        catch (TypeError $e) { $n += 1000; }
    }
}
echo $n, "\n";
"#,
    );
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, r#"15291
"#);
    assert!(output.stderr.contains("leak summary: clean"), "{}", output.stderr);
}

/// A `-0.0` default is not the parent's `0.0`: the override's own default binds.
#[test]
fn test_negative_zero_default_of_an_override_binds() {
    let out = compile_and_run(
        r#"<?php
class A { function z(float $f = 0.0) { return "A:" . var_export($f, true); } }
class B extends A { function z(float $f = -0.0) { return "B:" . var_export($f, true); } }
class C extends A { function z(float $f = 0.0) { return "C:" . var_export($f, true); } }
function callz(A $o) { return $o->z(); }
echo callz(new B), " ", callz(new C), " ", callz(new A), "\n";
"#,
    );
    assert_eq!(out, r#"B:-0.0 C:0.0 A:0.0
"#);
}

/// An argument evaluated before the override arms is released when the call returns, as in
/// PHP: its destructor runs before the caller's next statement, not at the caller's exit.
#[test]
fn test_override_arguments_are_released_when_the_call_returns() {
    let out = compile_and_run(
        r#"<?php
class D { function __construct(public string $n) {} function __destruct() { echo "~", $this->n, "\n"; } }
class A { function m(string $s, ?D $d = null) { return "A"; } }
class B extends A { function m(?string $s, ?D $d = null) { return "B"; } }
function f(A $o) { echo $o->m("x", new D("1")), "\n"; echo "after\n"; }
f(new B); f(new A);
"#,
    );
    assert_eq!(out, r#"~1
B
after
~1
A
after
"#);
}

/// An `eval()` that declares no class keeps the late-static arms: `Q::s(mixed)` still receives
/// the array (an eval-declared redeclaration keeps the ordinary late-bound call).
#[test]
fn test_late_static_override_binding_survives_an_unrelated_eval() {
    let out = compile_and_run(
        r#"<?php
abstract class P { static function s(string $v) { return "P:$v"; } static function go(mixed $v) { return static::s($v); } }
class Q extends P { static function s(mixed $v) { return "Q:" . gettype($v); } }
eval('echo "e\n";');
echo Q::go([1]), " ", Q::go(null), "\n";
"#,
    );
    assert_eq!(out, r#"e
Q:array Q:NULL
"#);
}

/// A literal string-key unpack is bound by the override the runtime class selects, as the same
/// named arguments are, for an instance call and a late-static one.
#[test]
fn test_static_named_spread_binds_the_selected_override() {
    let out = compile_and_run(
        r#"<?php
class A {
    function m(string $x, array $a = []): string { return "A:$x:" . count($a); }
    static function s(string $x, array $a = []): string { return "A:$x:" . count($a); }
    static function go() { return static::s(...['x' => 's']); }
}
class B extends A {
    function m(?string $x, array $a = []): string { return "B:" . var_export($x, true) . ":" . count($a); }
    static function s(?string $x, array $a = []): string { return "B:" . var_export($x, true) . ":" . count($a); }
}
function f(A $o) { return $o->m(...['x' => 's']); }
function g(A $o) { return $o->m('p', ...['a' => [1, 2]]); }
echo f(new A), " ", f(new B), " ", g(new A), " ", g(new B), " ", A::go(), " ", B::go(), "\n";
"#,
    );
    assert_eq!(out, "A:s:0 B:'s':0 A:p:2 B:'p':2 A:s:0 B:'s':0\n");
}

/// A `static::` call nested in the arguments of another one still selects its own override when
/// the outer call takes its fallback arm.
#[test]
fn test_nested_late_static_call_selects_its_own_override() {
    let out = compile_and_run(
        r#"<?php
class A {
    static function outer(mixed $x, int $d = 1): string { return "o" . var_export($x, true) . $d; }
    static function inner(string $v): string { return "Ai$v"; }
    static function go(mixed $v) { return static::outer(x: static::inner($v)); }
}
class B extends A { static function outer(mixed $x, int $d = 2): string { return "O" . var_export($x, true) . $d; } }
class C extends A { static function inner(mixed $v): string { return "Ci" . gettype($v); } }
echo A::go("q"), " ", B::go("q"), " ", C::go(5), " ", C::go(null), "\n";
"#,
    );
    assert_eq!(out, "o'Aiq'1 O'Aiq'2 o'Ciinteger'1 o'CiNULL'1\n");
}

/// An argument of a call that throws is released while unwinding, before the caller's `catch`
/// runs, for an instance call and a late-static one, and whichever argument or callee throws.
#[test]
fn test_caught_override_call_releases_its_arguments_before_the_catch() {
    let output = compile_and_run_with_heap_debug(
        r#"<?php
class D { function __construct(public string $n) {} function __destruct() { echo "~{$this->n} "; } }
function boom(): string { throw new Exception("boom"); }
class A {
    function m(string $x, object $d): void { throw new Exception("a"); }
    function k(object $d, string $x): void {}
    static function s(string $x, object $d): void { throw new Exception("sa"); }
    static function go(mixed $v) { try { static::s($v, new D("s")); } catch (Exception) { echo "caught "; } echo "after\n"; }
}
class B extends A {
    function m(mixed $x, object $d): void { throw new Exception("b"); }
    function k(object $d, mixed $x): void {}
    static function s(mixed $x, object $d): void { throw new Exception("sb"); }
}
function f(A $o, mixed $v) {
    for ($i = 0; $i < 2; $i++) { try { $o->m($v, new D("t$i")); } catch (Exception) { echo "caught "; } }
    try { $o->k(new D("k"), boom()); } catch (Exception) { echo "caught "; }
    $o->k(new D("n"), "x");
    echo "after\n";
}
f(new A, "x"); f(new B, "x"); f(new B, null); A::go("x"); B::go(null);
"#,
    );
    assert!(output.success, "{}", output.stderr);
    let instance = "~t0 caught ~t1 caught ~k caught ~n after\n";
    let late_static = "~s caught after\n";
    assert_eq!(output.stdout, format!("{instance}{instance}{instance}{late_static}{late_static}"));
    assert!(output.stderr.contains("leak summary: clean"), "{}", output.stderr);
}

/// Arguments are released first to last, as PHP does: after the call, while unwinding, and when
/// the destructor of an earlier one throws, in which case the others still die before the catch.
#[test]
fn test_override_call_releases_its_arguments_in_order() {
    let output = compile_and_run_with_heap_debug(
        r#"<?php
class D {
    function __construct(public string $n, public bool $t = false) {}
    function __destruct() { echo "~{$this->n} "; if ($this->t) throw new Exception("d{$this->n}"); }
}
class A {
    function m(string $x, $a, $b, $c): void {}
    function x(string $x, $a, $b): void { throw new Exception("x"); }
    static function s(string $x, $a, $b, $c): void {}
    static function go(mixed $v, bool $t) {
        try { static::s($v, new D("A", $t), new D("B"), new D("C")); } catch (Exception $e) { echo $e->getMessage(), " "; }
        echo "after\n";
    }
}
class B extends A {
    function m(mixed $x, $a, $b, $c): void {}
    function x(mixed $x, $a, $b): void { throw new Exception("x"); }
    static function s(mixed $x, $a, $b, $c): void {}
}
function f(A $o, bool $t) {
    try { $o->m("x", new D("A", $t), new D("B"), new D("C")); } catch (Exception $e) { echo $e->getMessage(), " "; }
    echo "after\n";
}
function g(A $o) { try { $o->x("x", new D("A"), new D("B")); } catch (Exception) { echo "x "; } echo "after\n"; }
f(new A, false); f(new B, false); f(new A, true); f(new B, true);
B::go("x", false); B::go("x", true); g(new A); g(new B);
"#,
    );
    assert!(output.success, "{}", output.stderr);
    let (plain, throwing, callee) = ("~A ~B ~C after\n", "~A ~B ~C dA after\n", "~A ~B x after\n");
    assert_eq!(output.stdout, [plain, plain, throwing, throwing, plain, throwing, callee, callee].concat());
    assert!(output.stderr.contains("leak summary: clean"), "{}", output.stderr);
}
