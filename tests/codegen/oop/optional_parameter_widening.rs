//! Purpose:
//! End-to-end codegen tests for overrides and interface implementations that append trailing
//! optional parameters to the method they replace, or make its required parameters optional,
//! called through the narrow and the wide type.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - A call through the narrower ancestor or interface passes fewer arguments than the override
//!   declares; the retired vtable slot's (or interface entry's) EIR adapter supplies the defaults.
//! - `func_num_args()` must count the arguments the caller passed, not the override's arity.
//! - Every fixture is plain PHP, so `ELEPHC_PHP_CHECK=1` compares it against the interpreter.

use super::*;

/// An abstract method and a concrete parent method both gain optional parameters in the child;
/// calls through the abstract parent, through `$this` inside the parent and through the child
/// all reach the child's body, with the defaults applied only when the caller omitted them.
#[test]
fn test_override_appends_optional_parameters_through_parent_type() {
    let out = compile_and_run(
        r#"<?php
abstract class A {
    abstract public function f(): string;
    public function g(): string { return "g"; }
    public function run(): string { return $this->f() . $this->g(); }
}
class B extends A {
    public function f(bool $x = true): string { return $x ? "t" : "f"; }
    public function g(?string $e = null): string { return "G" . ($e ?? ""); }
}
function viaA(A $a): string { return $a->f() . "," . $a->g() . "," . $a->run(); }
function viaB(B $b): string { return $b->f(false) . "," . $b->g("e") . "," . $b->f(); }
echo viaA(new B()), "|", viaB(new B()), "\n";
"#,
    );
    assert_eq!(out, "t,G,tG|f,Ge,t\n");
}

/// Two successive widenings retire two slots; an inheriting grandchild keeps the widest body,
/// named arguments resolve against the static receiver's signature, and defaults may be
/// constants and constant expressions. Calls through the narrowest type get the runtime
/// class's own defaults for every parameter.
#[test]
fn test_override_widening_chains_named_arguments_and_expression_defaults() {
    let out = compile_and_run(
        r#"<?php
const SUFFIX = "!";
class A { public function g(): string { return "A"; } }
class B extends A {
    public function g(?string $e = null, string $s = SUFFIX . "?"): string { return "B" . ($e ?? "-") . $s; }
}
class C extends B {
    public function g(?string $e = "c", string $s = SUFFIX . "?", int $n = 2 * 21): string { return "C" . ($e ?? "-") . $s . $n; }
}
class D extends C {}
function viaA(A $a): string { return $a->g(); }
function viaB(B $b): string { return $b->g("e", "s") . "," . $b->g(null, s: "named"); }
foreach ([new A(), new B(), new C(), new D()] as $o) {
    echo get_class($o), ":", viaA($o), ($o instanceof B ? "," . viaB($o) : ""), "\n";
}
$c = new C();
echo $c->g(n: 7), ",", $c->g("x", "y", 1), "\n";
"#,
    );
    assert_eq!(
        out,
        "A:A\nB:B-!?,Bes,B-named\nC:Cc!?42,Ces42,C-named42\nD:Cc!?42,Ces42,C-named42\nCc!?7,Cxy1\n"
    );
}

/// `func_num_args()` and `func_get_args()` in a widened override count only what the caller
/// passed, both through the narrow parent and through the override's own type.
#[test]
fn test_override_widening_func_num_args_counts_passed_arguments() {
    let out = compile_and_run(
        r#"<?php
class A { public function f(int $a): string { return "A" . func_num_args(); } }
class B extends A {
    public function f(int $a, int $b = 2, int $c = 3): string {
        return "B$a$b$c:" . func_num_args() . json_encode(func_get_args());
    }
}
function viaA(A $x): string { return $x->f(1); }
function viaB(B $x): string { return $x->f(1) . " " . $x->f(1, 5) . " " . $x->f(1, c: 7); }
echo viaA(new A()), " ", viaA(new B()), " ", viaB(new B()), "\n";
"#,
    );
    assert_eq!(out, "A1 B123:1[1] B123:1[1] B153:2[1,5] B127:3[1,2,7]\n");
}

/// A parent whose body uses `func_num_args()` carries a surplus collector; surplus arguments
/// passed through it land in the override's appended parameters, as in PHP.
#[test]
fn test_override_widening_forwards_surplus_arguments_of_a_collecting_parent() {
    let out = compile_and_run(
        r#"<?php
class A { public function f($a) { return "A" . $a . func_num_args(); } }
class B extends A {
    public function f($a, $b = 3) { return "B$a|$b|" . func_num_args() . json_encode(func_get_args()); }
}
function viaA(A $x) { return $x->f(1) . " " . $x->f(1, 9); }
echo viaA(new A()), " ", viaA(new B()), "\n";
"#,
    );
    assert_eq!(out, "A11 A12 B1|3|1[1] B1|9|2[1,9]\n");
}

/// When the parent counts its arguments too, its ABI carries the actual count, so a widened
/// counting override behind an optional inherited prefix still sees only what was passed.
#[test]
fn test_override_widening_counts_arguments_behind_a_counting_optional_parent() {
    let out = compile_and_run(
        r#"<?php
class A { public function f(int $a = 1) { return "A" . func_num_args(); } }
class B extends A { public function f(int $a = 1, int $b = 2) { return "B" . func_num_args(); } }
function viaA(A $x) { return $x->f() . $x->f(5) . $x->f(5, 6); }
echo viaA(new A()), " ", viaA(new B()), "\n";
"#,
    );
    assert_eq!(out, "A0A1A2 B0B1B2\n");
}

/// symfony/string's shape: an abstract `static`-returning method overridden with an optional
/// flag and called through the abstract parent type.
#[test]
fn test_override_widening_of_abstract_static_return() {
    let out = compile_and_run(
        r#"<?php
abstract class S {
    public string $v = "S";
    abstract public function folded(): static;
}
class T extends S {
    public function folded(bool $compat = true): static {
        $n = clone $this;
        $n->v .= $compat ? "c" : "n";
        return $n;
    }
}
function fold(S $s): string { return $s->folded()->v; }
echo fold(new T()), " ", (new T())->folded(false)->v, "\n";
"#,
    );
    assert_eq!(out, "Sc Sn\n");
}

/// psr/event-dispatcher against symfony/event-dispatcher-contracts: a child interface
/// redeclares `dispatch()` with an optional name, and the implementation is called through
/// both interfaces, positionally and by name.
#[test]
fn test_interface_redeclaration_widening_dispatches_through_both_interfaces() {
    let out = compile_and_run(
        r#"<?php
interface PsrDispatcher { public function dispatch(object $event); }
interface SfDispatcher extends PsrDispatcher {
    public function dispatch(object $event, ?string $eventName = null): object;
}
final class Ev { public string $n = "ev"; }
final class Dispatcher implements SfDispatcher {
    public function dispatch(object $event, ?string $eventName = null): object {
        echo "[", $eventName ?? "null", "]";
        return $event;
    }
}
function viaPsr(PsrDispatcher $d, object $e) { return $d->dispatch($e); }
function viaSf(SfDispatcher $d, object $e): object { return $d->dispatch($e, "x"); }
function viaSfNamed(SfDispatcher $d, object $e): object { return $d->dispatch(eventName: "nm", event: $e); }
$d = new Dispatcher();
echo viaPsr($d, new Ev())->n, viaSf($d, new Ev())->n, viaSfNamed($d, new Ev())->n, "\n";
"#,
    );
    assert_eq!(out, "[null]ev[x]ev[nm]ev\n");
}

/// psr/container against symfony/dependency-injection: an implementation adds an optional
/// behaviour flag, and a subclass overrides it with a different default, which a call through
/// the interface (which omits the flag) must use.
#[test]
fn test_interface_implementation_widening_with_overridden_default() {
    let out = compile_and_run(
        r#"<?php
interface PsrContainer { public function get(string $id); }
class Container implements PsrContainer {
    public function get(string $id, int $invalidBehavior = 1) { return $id . ":" . $invalidBehavior; }
}
class Sub extends Container {
    public function get(string $id, int $invalidBehavior = 2) { return "sub " . parent::get($id, $invalidBehavior); }
}
function viaPsr(PsrContainer $c): string { return $c->get("svc"); }
function viaContainer(Container $c): string { return $c->get("svc", 3); }
echo viaPsr(new Container()), ",", viaPsr(new Sub()), ",", viaContainer(new Sub()), "\n";
"#,
    );
    assert_eq!(out, "svc:1,sub svc:2,sub svc:3\n");
}

/// A by-reference parameter inherited unchanged keeps writing back through the narrow parent
/// when the override appends an optional by-value parameter.
#[test]
fn test_override_widening_keeps_by_reference_parameters() {
    let out = compile_and_run(
        r#"<?php
class R { public function bump(int &$x): void { $x++; } }
class R2 extends R { public function bump(int &$x, int $by = 10): void { $x += $by; } }
function viaR(R $r, int &$x): void { $r->bump($x); }
$x = 1;
viaR(new R(), $x);
viaR(new R2(), $x);
$y = 1;
(new R2())->bump($y, 5);
echo $x, " ", $y, "\n";
"#,
    );
    assert_eq!(out, "12 6\n");
}

/// A protected method widened by the child is still reached from the parent's own body, and a
/// class that both extends the parent and implements an interface dispatches through each.
#[test]
fn test_override_widening_protected_method_and_interface_family() {
    let out = compile_and_run(
        r#"<?php
interface I { public function g(); }
class A {
    public function g() { return "A"; }
    protected function p(int $x) { return "p$x"; }
    public function callP() { return $this->p(1); }
}
class B extends A implements I {
    public function g($e = "d") { return "B$e"; }
    protected function p(int $x, int $y = 5) { return "q$x$y"; }
}
function viaI(I $i) { return $i->g(); }
function viaA(A $a) { return $a->g() . $a->callP(); }
echo viaA(new A()), " ", viaA(new B()), " ", viaI(new B()), "\n";
"#,
    );
    assert_eq!(out, "Ap1 Bdq15 Bd\n");
}

/// A child interface that widens an inherited method combines with the narrower ancestor
/// again, directly and through a diamond (`K extends J, I`, `M extends J, L` with `L extends I`):
/// the wider declaration wins and every interface in the family still dispatches.
#[test]
fn test_combined_interface_parents_keep_the_widened_declaration() {
    let out = compile_and_run(
        r#"<?php
interface I { public function f(); }
interface J extends I { public function f($x = 1); }
interface L extends I {}
interface K extends J, I {}
interface M extends J, L {}
class C implements K { public function f($x = 1) { return "c$x"; } }
class D implements M { public function f($x = 2) { return "d$x"; } }
function viaI(I $i) { return $i->f(); }
function viaJ(J $j) { return $j->f(3); }
function viaK(K $k) { return $k->f() . $k->f(x: 4); }
function viaL(L $l) { return $l->f(); }
function viaM(M $m) { return $m->f(5); }
echo viaI(new C()), viaJ(new C()), viaK(new C()), " ";
echo viaI(new D()), viaJ(new D()), viaL(new D()), viaM(new D()), "\n";
"#,
    );
    assert_eq!(out, "c1c3c1c4 d2d3d2d5\n");
}

/// The widened declaration also survives a later parent whose method returns `static`, so a
/// call through the combined interface may still pass the appended argument.
#[test]
fn test_combined_interface_parents_keep_the_widened_late_static_declaration() {
    let out = compile_and_run(
        r#"<?php
interface I { public function f(): static; }
interface J extends I { public function f($x = 1): static; }
interface K extends J, I {}
class C implements K { public int $v = 0; public function f($x = 1): static { $this->v += $x; return $this; } }
function viaI(I $i): void { $i->f(); }
function viaK(K $k): K { return $k->f(4); }
$c = new C();
viaI($c);
echo viaK($c)->v, "\n";
"#,
    );
    assert_eq!(out, "5\n");
}

/// An implementation may give a default to a parameter the interface requires.
#[test]
fn test_interface_implementation_makes_required_parameter_optional() {
    let out = compile_and_run(
        r#"<?php
interface I { function f(int $a): int; }
class K implements I { function f(int $a = 3): int { return $a; } }
function g(I $i) { return $i->f(4); }
echo g(new K), (new K)->f(), "\n";
"#,
    );
    assert_eq!(out, "43\n");
}

/// Successive overrides make more parameters optional, the last one also appending one; calls
/// through every ancestor type, an inheriting class and named arguments reach the right body.
#[test]
fn test_override_makes_required_parameters_optional_through_a_chain() {
    let out = compile_and_run(
        r#"<?php
abstract class A { abstract public function f(string $a): string; public function g(int $a, int $b): string { return "A$a$b"; } public function run(): string { return $this->f("r") . $this->g(1, 2); } }
class B extends A { public function f(string $a = "d"): string { return "B$a"; } public function g(int $a, int $b = 7): string { return "B$a$b"; } }
class C extends B { public function g(int $a = 5, int $b = 8, int $c = 9): string { return "C$a$b$c"; } }
class D extends C {}
function viaA(A $a): string { return $a->f("x") . $a->g(3, 4) . $a->run(); }
function viaB(B $b): string { return $b->f() . $b->g(3) . $b->g(b: 6, a: 5); }
echo viaA(new B), "|", viaA(new C), "|", viaA(new D), "|", viaB(new B), "|", (new C)->g(), (new D)->g(c: 1), "\n";
"#,
    );
    assert_eq!(out, "BxB34BrB12|BxC349BrC129|BxC349BrC129|BdB37B56|C589C581\n");
}

/// An untyped parameter's storage follows its default, so callers through the parent and the
/// interface, which pass other types, are bridged by an adapter.
#[test]
fn test_untyped_required_parameter_made_optional() {
    let out = compile_and_run(
        r#"<?php
interface I { public function f($a); }
class P { public function f($a) { return "P" . $a; } }
class C extends P implements I { public function f($a = 3) { return "C" . $a; } }
class S extends P { public function f($a = "s") { return "S" . $a; } }
function viaP(P $p) { return $p->f("str") . $p->f(1.5) . $p->f(7); }
function viaI(I $p) { return $p->f("str") . $p->f(8); }
echo viaP(new P), viaP(new C), viaP(new S), viaI(new C), (new C)->f(), (new S)->f(), (new S)->f(4), "\n";
"#,
    );
    assert_eq!(out, "PstrP1.5P7CstrC1.5C7SstrS1.5S7CstrC8C3SsS4\n");
}

/// The common `int $a` to `?int $a = null` widening also changes the parameter's storage, both
/// behind an inherited vtable slot and behind an interface entry.
#[test]
fn test_required_parameter_made_nullable_optional() {
    let out = compile_and_run(
        r#"<?php
interface I { public function f(int $a): string; public function s(string $a): string; }
class P { public function f(int $a): string { return "P" . $a; } public function s(string $a): string { return "P" . $a; } }
class C extends P implements I { public function f(?int $a = null): string { return "C" . ($a ?? "null"); } public function s(?string $a = null): string { return "C" . ($a ?? "null"); } }
class M extends P implements I { public function f(int|string $a = "m"): string { return "M" . $a; } public function s(mixed $a = null): string { return "M" . ($a ?? "null"); } }
function viaP(P $p) { return $p->f(4) . $p->s("x"); }
function viaI(I $p) { return $p->f(5) . $p->s("y"); }
echo viaP(new P), viaP(new C), viaP(new M), viaI(new C), viaI(new M), (new C)->f(), (new C)->s(), (new M)->f(), (new M)->s(), "\n";
"#,
    );
    assert_eq!(out, "P4PxC4CxM4MxC5CyM5MyCnullCnullMmMnull\n");
}

/// Implicitly nullable, union-typed and enum implementations of one interface method.
#[test]
fn test_implicitly_nullable_and_enum_implementations_make_parameters_optional() {
    let out = compile_and_run(
        r#"<?php
interface I { public function f(int $a, string $b): string; }
class C implements I { public function f(int $a = null, string $b = null): string { return ($a ?? "n") . ($b ?? "n"); } }
class F implements I { public function f(int|float $a = 1.5, ?string $b = "q"): string { return $a . $b; } }
enum E implements I { case A; public function f(?int $a = null, string $b = "e"): string { return ($a ?? "n") . $b; } }
function v(I $i): string { return $i->f(4, "x"); }
echo v(new C), v(new F), v(E::A), (new C)->f(), (new F)->f(), E::A->f(), "\n";
"#,
    );
    assert_eq!(out, "4x4x4xnn1.5qne\n");
}

/// `func_num_args()` in an override whose parameter became optional counts what each caller
/// passed, whether or not the parent method counts too.
#[test]
fn test_counting_override_of_a_required_parameter() {
    let out = compile_and_run(
        r#"<?php
interface I { public function f(int $a); }
class P { public function f(int $a) { return "P" . $a; } }
class C extends P implements I { public function f(int $a = 3) { return "C" . $a . func_num_args() . json_encode(func_get_args()); } }
class Q { public function f(int $a) { return "Q" . $a . func_num_args(); } }
class R extends Q { public function f(int $a = 3) { return "R" . $a . func_num_args() . json_encode(func_get_args()); } }
function viaP(P $p) { return $p->f(4); }
function viaI(I $p) { return $p->f(5); }
function viaQ(Q $p) { return $p->f(4) . $p->f(4, 9); }
echo viaP(new C), viaI(new C), (new C)->f(), (new C)->f(6), " ", viaQ(new Q), viaQ(new R), (new R)->f(), (new R)->f(1, 2), "\n";
"#,
    );
    assert_eq!(out, "C41[4]C51[5]C30[]C61[6] Q41Q42R41[4]R42[4,9]R30[]R12[1,2]\n");
}

/// An `eval()` makes every frame collect surplus arguments, and only the override's collector
/// starts with the actual count, so the two frames differ although the source types agree.
#[test]
fn test_required_parameter_made_optional_with_eval_frame_capture() {
    let out = compile_and_run(
        r#"<?php
interface I { public function f(int $a); }
class P { public function f(int $a) { return "P" . $a . func_num_args(); } }
class C extends P implements I { public function f(int $a = 3) { return "C" . $a . func_num_args(); } }
function viaI(I $p) { return $p->f(5) . $p->f(6, 7); }
function viaP(P $p) { return $p->f(5) . $p->f(6, 7); }
echo viaI(new C), viaP(new P), viaP(new C), (new C)->f(), eval('return 1;'), "\n";
"#,
    );
    assert_eq!(out, "C51C62P51P62C51C62C301\n");
}

/// Static methods keep the inherited slot, so late static binding and direct calls agree.
#[test]
fn test_static_method_makes_required_parameter_optional() {
    let out = compile_and_run(
        r#"<?php
interface I { public static function f(int $a): string; }
class P { public static function g(string $a): string { return "P$a"; } public static function run(): string { return static::g("r"); } }
class C extends P implements I { public static function g(string $a = "d"): string { return "C$a"; } public static function f(int $a = 3): string { return "f$a"; } }
echo P::run(), C::run(), C::g(), C::g("x"), C::f(), C::f(4), "\n";
"#,
    );
    assert_eq!(out, "PrCrCdCxf3f4\n");
}

/// A constructor implementing an interface contract, and `__invoke()`, may add defaults.
#[test]
fn test_constructor_and_invoke_make_required_parameter_optional() {
    let out = compile_and_run(
        r#"<?php
interface I { public function __construct(int $a); }
class C implements I { public int $v; public function __construct(int $a = 3) { $this->v = $a; } public function __invoke(int $a = 5): int { return $a + $this->v; } }
function viaI(C $i): int { return $i(10); }
$c = new C; echo viaI($c), $c(), (new C(1))->v, "\n";
"#,
    );
    assert_eq!(out, "1381\n");
}

/// A regular parameter in front of an unchanged variadic may become optional.
#[test]
fn test_variadic_method_makes_required_parameter_optional() {
    let out = compile_and_run(
        r#"<?php
interface I { public function f(int $a, int ...$r): string; }
class P { public function f(int $a, int ...$r): string { return "P" . $a . json_encode($r); } }
class C extends P implements I { public function f(int $a = 3, int ...$r): string { return "C" . $a . json_encode($r); } }
class W { public function f($a, ...$r) { return "W" . $a . json_encode($r); } }
class X extends W { public function f($a = 3, ...$r) { return "X" . $a . json_encode($r); } }
function viaP(P $p) { return $p->f(4) . $p->f(4, 5, 6); }
function viaI(I $p) { return $p->f(4) . $p->f(4, 5, 6); }
function viaW(W $p) { return $p->f("q") . $p->f(4, "5", 6); }
echo viaP(new C), viaI(new C), (new C)->f(), (new C)->f(1, 2), viaW(new W), viaW(new X), (new X)->f(), "\n";
"#,
    );
    assert_eq!(out, "C4[]C4[5,6]C4[]C4[5,6]C3[]C1[2]Wq[]W4[\"5\",6]Xq[]X4[\"5\",6]X3[]\n");
}

/// By-reference parameters keep writing back when a later parameter becomes optional.
#[test]
fn test_parameter_made_optional_beside_by_reference_parameter() {
    let out = compile_and_run(
        r#"<?php
class P { public function f(int &$x, array $a): void { $x += count($a); } }
class C extends P { public function f(int &$x, array $a = [1, 2, 3]): void { $x += 10 * count($a); } }
class U { public function f(&$x, $a) { $x .= $a; } }
class V extends U { public function f(&$x, $a = "zz") { $x .= "V" . $a; } }
function viaP(P $p, int &$x): void { $p->f($x, [1]); }
function viaU(U $u, &$x) { $u->f($x, "k"); }
$x = 1; viaP(new P, $x); viaP(new C, $x); (new C)->f($x);
$s = "s"; viaU(new U, $s); viaU(new V, $s); (new V)->f($s);
echo $x, $s, "\n";
"#,
    );
    assert_eq!(out, "42skVkVzz\n");
}

/// A redeclaring interface keeps its optional parameter when combined with the narrower one,
/// for instance and static methods returning `static`.
#[test]
fn test_interface_redeclaration_makes_required_parameter_optional() {
    let out = compile_and_run(
        r#"<?php
interface I { public function f(int $a): static; public static function s(int $a): static; }
interface J extends I { public function f(int $a = 1): static; public static function s(int $a = 6): static; }
interface K extends J, I {}
class C implements K { public int $v = 0; public function f(int $a = 1): static { $this->v += $a; return $this; } public static function s(int $a = 6): static { $c = new static; $c->v = $a; return $c; } }
function viaI(I $i): void { $i->f(10); }
function viaK(K $k): void { $k->f(); }
$c = new C; viaI($c); viaK($c); echo $c->v, C::s()->v, "\n";
"#,
    );
    assert_eq!(out, "116\n");
}

/// The adapter that boxes the caller's string and array into wider nullable parameters
/// releases every temporary it creates.
#[test]
fn test_parameter_made_nullable_optional_releases_adapter_temporaries() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class P { public function f(string $s, array $a) { return $s . count($a); } }
class C extends P { public function f(?string $s = null, ?array $a = null) { return ($s ?? "n") . ($a === null ? "n" : implode(",", $a)); } }
function v(P $p, string $s) { return $p->f($s . "!", [$s, $s]); }
$t = 0; $c = new C; $x = "ab" . $argc;
for ($i = 0; $i < 3; $i++) { echo v($c, $x); } echo $x, $c->f(), "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "ab1!ab1,ab1ab1!ab1,ab1ab1!ab1,ab1ab1nn\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A parameter widened to `?int` or `mixed` in front of an unchanged variadic goes through the
/// adapter behind both the interface entry and the inherited vtable slot.
#[test]
fn test_nullable_or_mixed_parameter_made_optional_before_a_variadic() {
    let out = compile_and_run(
        r#"<?php
interface I { public function f(int $a, int ...$r): string; public function g(int $a, int ...$r): string; }
class P { public function f(int $a, int ...$r): string { return "P"; } }
class C extends P implements I {
    public function f(?int $a = null, int ...$r): string { return "C" . ($a ?? "n") . json_encode($r); }
    public function g(mixed $a = null, int ...$r): string { return "G" . ($a ?? "n") . json_encode($r); }
}
function viaI(I $i): string { return $i->f(4) . $i->f(4, 5, 6) . $i->g(1) . $i->g(1, 2); }
function viaP(P $p): string { return $p->f(7, 8); }
echo viaI(new C), viaP(new C), (new C)->f(), (new C)->g(), "\n";
"#,
    );
    assert_eq!(out, "C4[]C4[5,6]G1[]G1[2]C7[8]Cn[]Gn[]\n");
}

/// The parent's own default, filled in by its caller, is not counted by a variadic override.
#[test]
fn test_variadic_override_counts_only_passed_arguments_behind_a_default() {
    let out = compile_and_run(
        r#"<?php
class P { public function f($a, $b = 1, ...$r) { return "P" . func_num_args(); } }
class C extends P { public function f($a = "x", $b = 1, ...$r) { return "C" . func_num_args(); } }
function viaP(P $p) { return $p->f(7) . $p->f(7, 8) . $p->f(7, 8, 9); }
echo viaP(new P), viaP(new C), (new C)->f(), "\n";
"#,
    );
    assert_eq!(out, "P1P2P3C1C2C3C0\n");
}

/// Implicit nullability, wider unions, a parent class, `iterable` and `bool` over `false` all
/// accept what the inherited parameter accepts.
#[test]
fn test_newly_optional_parameter_accepts_wider_declared_types() {
    let out = compile_and_run(
        r#"<?php
class A {} class B extends A {}
class P { public function a(?int $a) { return "P"; } public function b(int|string $a) { return "P"; } public function c(B $a) { return "P"; } public function d(array $a) { return "P"; } public function e(false $a) { return "P"; } }
class C extends P {
 public function a(int $a = null) { return $a ?? "n"; } public function b(int|string|float|null $a = null) { return $a ?? "n"; } public function c(?A $a = null) { return $a === null ? "n" : get_class($a); }
 public function d(iterable $a = []) { return "it"; } public function e(bool|int $a = 2) { return json_encode($a); } }
function v(P $p) { return $p->a(5) . $p->a(null) . $p->b("s") . $p->c(new B) . $p->d([1]) . $p->e(false); }
echo v(new C), (new C)->a(), (new C)->b(), (new C)->c(), (new C)->d(), (new C)->e(), "\n";
"#,
    );
    assert_eq!(out, "5nsBitfalsennnit2\n");
}

/// Unknown named arguments land in the override's variadic without being counted, even when
/// the parent's caller left out an optional parameter.
#[test]
fn test_counting_variadic_override_keeps_unknown_named_arguments() {
    let out = compile_and_run(
        r#"<?php
class P { public function f(int $a, int $b = 1, int ...$r) { return "P" . func_num_args() . json_encode($r); } }
class C extends P { public function f(?int $a = null, int $b = 20, int ...$r) { return "C$a,$b:" . func_num_args() . json_encode($r); } }
function v(P $p) { return $p->f(7) . $p->f(7, extra: 9) . $p->f(7, 8, extra: 9, more: 10) . $p->f(7, 8, 9) . $p->f(7, b: 3) . $p->f(7, 8, 9, 10); }
echo v(new P), "\n", v(new C), "\n", (new C)->f(7, extra: 9), "\n";
"#,
    );
    assert_eq!(out, "P1[]P1{\"extra\":9}P2{\"extra\":9,\"more\":10}P3[9]P2[]P4[9,10]\nC7,20:1[]C7,20:1{\"extra\":9}C7,8:2{\"extra\":9,\"more\":10}C7,8:3[9]C7,3:2[]C7,8:4[9,10]\nC7,20:1{\"extra\":9}\n");
}

/// An override may widen its variadic to `mixed`; the caller's collector is then boxed in a
/// copy of its own, with its keys, and nothing leaks.
#[test]
fn test_variadic_override_boxing_its_elements_keeps_named_arguments() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
interface I { public function f(int $a, string ...$r); }
class C implements I { public function f(?int $a = null, mixed ...$r) { $r["z"] = 1; return "C$a" . json_encode($r); } }
class P { public function g(int $a, float ...$r) { return "P"; } }
class D extends P { public function g(int|string $a = "q", mixed ...$r) { return "D$a" . json_encode($r); } }
function v(I $i, P $p, string $s) { return $i->f(7, x: $s . "1") . $i->f(7, $s . "2", y: $s) . $i->f(1) . $p->g(2, k: 1.5) . $p->g(2, 1.5, 2.5) . $p->g(3); }
$x = "ab" . $argc; for ($i = 0; $i < 3; $i++) echo v(new C, new D, $x), "\n";
"#,
    );
    assert_eq!(out.stdout, "C7{\"x\":\"ab11\",\"z\":1}C7{\"0\":\"ab12\",\"y\":\"ab1\",\"z\":1}C1{\"z\":1}D2{\"k\":1.5}D2[1.5,2.5]D3[]\nC7{\"x\":\"ab11\",\"z\":1}C7{\"0\":\"ab12\",\"y\":\"ab1\",\"z\":1}C1{\"z\":1}D2{\"k\":1.5}D2[1.5,2.5]D3[]\nC7{\"x\":\"ab11\",\"z\":1}C7{\"0\":\"ab12\",\"y\":\"ab1\",\"z\":1}C1{\"z\":1}D2{\"k\":1.5}D2[1.5,2.5]D3[]\n");
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// The adapter that boxes a covariant return forwards the variadic's string keys too.
#[test]
fn test_covariant_return_adapter_keeps_named_variadic_arguments() {
    let out = compile_and_run(
        r#"<?php
class P { public function f(int $a, int ...$r): mixed { return "P"; } }
class C extends P { public function f(int $a, int ...$r): string { return "C$a" . json_encode($r); } }
function v(P $p) { return $p->f(7, extra: 9); }
echo v(new C), "\n";
"#,
    );
    assert_eq!(out, "C7{\"extra\":9}\n");
}

/// An override may drop the type of a parameter its interface, abstract parent or concrete parent
/// declares. Calls through the parent type, through the child and up to the parent body must all
/// agree on how that argument travels: a string used to be read as an integer, and crashed.
#[test]
fn test_override_may_drop_parameter_types() {
    let out = compile_and_run(
        r#"<?php
interface Formats { function f(string $a, array $b = []); }
class Formatter implements Formats {
    function f($a, $b = []) { return "[$a]" . strlen($a) . count($b); }
}
abstract class Base {
    abstract function g(string $x);
    function h(string $y, int $z) { return $y . $z; }
}
class Child extends Base {
    function g($x) { return parent::h($x, 3); }
    function h($y, $z) { return strtoupper($y) . $z; }
}
class Grandchild extends Child { function h($y, $z, $more = 'm') { return parent::h($y, $z) . $more; } }
function viaFormats(Formats $i): string { return $i->f("abc", ["x" => 1]) . $i->f("d"); }
function viaBase(Base $p): string { return $p->g("foo") . $p->h("bar", 4); }
echo viaFormats(new Formatter), " ", viaBase(new Child), " ", viaBase(new Grandchild), " ";
echo (new Child)->h("direct", 5), " ", (new Formatter)->f(12), "\n";
"#,
    );
    assert_eq!(out, "[abc]31[d]10 foo3BAR4 foo3BAR4m DIRECT5 [12]20\n");
}
