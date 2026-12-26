//! Purpose:
//! End-to-end codegen tests for calls that omit an argument whose default an override changed:
//! the value passed is the default of the method the runtime class selects.
//!
//! Called from:
//! - `cargo test --test codegen_tests_oop dispatched_defaults`.
//!
//! Key details:
//! - Covers instance, nullsafe, interface and `static::` calls, with positional, named and
//!   spread arguments. `runtime_gc/dispatched_default_owners.rs` covers heap defaults.
//! - The runtime fixtures are plain PHP, so `ELEPHC_PHP_CHECK=1` compares them against the
//!   interpreter; the emitter fixture covers the targets that cannot run here.

use super::*;

/// An omitted argument takes the runtime class's default for direct, inheriting and
/// default-restoring overrides, through plain, nullsafe and empty-spread calls.
#[test]
fn test_instance_call_uses_selected_override_default() {
    let out = compile_and_run(
        r#"<?php
class A { function n(int $r = 4): int { return $r; } }
class B extends A { function n(int $r = 7): int { return $r; } }
class C extends B {}
class D extends C { function n(int $r = 4): int { return $r; } }
function v(A $o) { return $o->n(); }
function safe(?A $o) { return $o?->n(); }
function spread(A $o, array $a) { return $o->n(...$a); }
foreach ([new A, new B, new C, new D] as $o) {
    echo v($o), safe($o), spread($o, []), spread($o, [1]), $o->n(2), " ";
}
"#,
    );
    assert_eq!(out, "44412 77712 77712 44412 ");
}

/// An implementation's default replaces the interface's, also when an abstract class and a
/// widening override stand between them, and each omitted parameter is selected on its own.
#[test]
fn test_interface_call_uses_implementation_default() {
    let out = compile_and_run(
        r#"<?php
interface I { function m(string $s = "i", int $k = 1): string; }
interface J extends I { function o(string $z = "j"): string; }
abstract class Base implements J { function o(string $z = "base"): string { return $z; } }
class X extends Base { function m(string $s = "x", int $k = 2): string { return "$s$k"; } }
class Y implements I { function m(string $s = "y", int $k = 3): string { return "$s$k"; } }
class Z extends X {
    function m(string $s = "z" . "z", int $k = 4, bool $b = true): string { return "$s$k" . ($b ? "t" : "f"); }
    function o(string $z = "oz"): string { return $z; }
}
function i(I $o) { return $o->m() . "," . $o->m("q") . "," . $o->m(k: 9) . "," . $o->m(...["k" => 8]); }
function j(J $o) { return $o->m() . $o->o(); }
foreach ([new X, new Y, new Z] as $o) { echo i($o), " "; }
echo j(new X), " ", j(new Z);
"#,
    );
    assert_eq!(out, "x2,q2,x9,x8 y3,q3,y9,y8 zz4t,q4t,zz9t,zz8t x2base zz4toz");
}

/// `static::m()` takes the called class's default from static, instance and generator bodies,
/// for public, protected and private-in-scope methods; `self::m()` keeps its own.
#[test]
fn test_late_static_call_uses_called_class_default() {
    let out = compile_and_run(
        r#"<?php
class A {
    static function n(int $r = 4): int { return $r; }
    protected static function q(int $r = 1): int { return $r; }
    private static function p(int $r = 1): int { return $r; }
    static function go() { return static::n() . self::n() . static::n(3) . static::q(); }
    function inst() { return static::n(); }
    function gen() { yield static::n(); }
    static function spread(array $a) { return static::n(...$a); }
    static function priv() { return static::p(); }
}
class B extends A {
    static function n(int $r = 7): int { return $r; }
    protected static function q(int $r = 2): int { return $r; }
    protected static function p(int $r = 5): int { return $r; }
}
class C extends B {}
class D extends C { static function n(int $r = 9): int { return $r; } }
echo A::go(), " ", B::go(), " ", C::go(), " ", D::go(), "\n";
foreach ([new A, new B, new C, new D] as $o) { echo $o->inst(); foreach ($o->gen() as $v) { echo $v; } }
echo "\n", A::spread([]), B::spread([]), C::spread([]), D::spread([]), D::spread([1]), A::priv(), C::priv();
"#,
    );
    assert_eq!(out, "4431 7432 7432 9432\n44777799\n4779115");
}

/// Defaults are evaluated in the overriding class's scope, through a private constant,
/// `self::class` of a trait's consumer and an enum case, and only when they are selected.
#[test]
fn test_selected_default_keeps_override_scope_and_laziness() {
    let out = compile_and_run(
        r#"<?php
enum Suit: string { case Hearts = "h"; case Spades = "s"; }
interface I { function m(string $s = "i", Suit $u = Suit::Hearts): string; }
class X implements I {
    private const P = "priv";
    function m(string $s = self::P . "!", Suit $u = Suit::Spades): string { return $s . $u->value; }
}
class Y extends X { private const P = "other"; }
enum N implements I { case One; function m(string $s = "n", Suit $u = Suit::Hearts): string { return $s . $u->value; } }
class J { function k(string $x = "J"): string { return $x; } }
trait T { function k(string $x = self::class): string { return $x; } }
class K extends J { use T; }
class L extends J { use T; }
class A { function n(int $r = 4): int { return $r; } }
class B extends A { function n(int $r = 1 % 0): int { return $r; } }
function i(I $o) { return $o->m(); }
function k(J $o) { return $o->k(); }
function n(A $o) { try { return $o->n(); } catch (DivisionByZeroError $e) { return "div"; } }
echo i(new X), i(new Y), i(N::One), " ", k(new J), k(new K), k(new L), " ", n(new A), n(new B), (new B)->n(2);
"#,
    );
    assert_eq!(out, "priv!spriv!snh JKL 4div2");
}

/// The argument-count functions report what the caller passed, not the selected defaults,
/// including through an override that appended an optional parameter.
#[test]
fn test_selected_default_keeps_func_num_args() {
    let out = compile_and_run(
        r#"<?php
class A { function n(int $r = 4) { return func_num_args() . ":$r" . json_encode(func_get_args()); } }
class B extends A { function n(int $r = 7) { return func_num_args() . ":$r" . json_encode(func_get_args()); } }
class C extends B { function n(int $r = 8, int $t = 5) { return func_num_args() . ":$r$t" . json_encode(func_get_args()); } }
class D extends C { function n(int $r = 1, int $t = 2) { return func_num_args() . ":$r$t" . json_encode(func_get_args()); } }
function v(A $o) { return $o->n() . " " . $o->n(3) . " " . $o->n(3, 4, 5); }
function w(C $o) { return $o->n() . " " . $o->n(t: 6); }
foreach ([new A, new B, new C, new D] as $o) { echo v($o), "\n"; }
echo w(new C), " ", w(new D);
"#,
    );
    assert_eq!(
        out,
        "0:4[] 1:3[3] 3:3[3,4,5]\n0:7[] 1:3[3] 3:3[3,4,5]\n0:85[] 1:35[3] 3:34[3,4,5]\n\
         0:12[] 1:32[3] 3:34[3,4,5]\n0:85[] 2:86[8,6] 0:12[] 2:16[1,6]"
    );
}

/// Nested and recursive calls select per receiver; a by-value variadic, a float, an untyped
/// parameter whose overrides disagree on the default's type and a generator bind normally.
#[test]
fn test_selected_default_nested_calls_and_parameter_kinds() {
    let out = compile_and_run(
        r#"<?php
class A {
    function n(int $r = 4, int $s = 1): int { return $r * 10 + $s; }
    function sub(A $x, int $d, int $k = 1): int { return $d > 0 ? $x->sub($x, $d - 1) + $k : $k; }
    function vr(int $a = 1, ...$r) { return $a . count($r); }
    function f(float $f = 1) { return $f; }
    function u($a = 1) { return $a; }
    function g(int $k = 1) { for ($i = 0; $i < $k; $i++) yield $i; }
}
class B extends A {
    function n(int $r = 7, int $s = 2): int { return $r * 10 + $s; }
    function sub(A $x, int $d, int $k = 5): int { return $d > 0 ? $x->sub($x, $d - 1) + $k : $k; }
    function vr(int $a = 5, ...$r) { return $a . count($r); }
    function f(float $f = 2.5) { return $f; }
    function u($a = "str") { return $a; }
    function g(int $k = 3) { for ($i = 0; $i < $k; $i++) yield $i; }
}
function v(A $o) {
    echo $o->n($o->n($o->n())), ",", $o->n(s: $o->n()), ",", $o->sub($o, 3), ",", $o->vr(), $o->vr(1, 2, 3), ",";
    var_dump($o->f(), $o->u());
    foreach ($o->g() as $x) { echo $x; }
    echo "\n";
}
v(new A);
v(new B);
"#,
    );
    assert_eq!(
        out,
        "4111,81,4,1012,float(1)\nint(1)\n0\n7222,142,20,5012,float(2.5)\nstring(3) \"str\"\n012\n"
    );
}

/// An override that widens the parameter receives its own default unconverted: `7`, not the
/// `"7"` the parent's `string` parameter would make of it.
#[test]
fn test_selected_default_keeps_its_type_through_a_narrower_parent_parameter() {
    let out = compile_and_run(
        r#"<?php
class T {}
class A { function m(string $x = "a"){ return gettype($x); }
 function i(int $x = 1){ return gettype($x); }
 function f(float $x = 1.5){ return gettype($x); }
 function ns(?string $x = "q"){ return gettype($x); }
 function o(?T $x = null){ return gettype($x); }
 function ar(array $x = [1]){ return gettype($x); }
 static function s(string $x = "a"){ return gettype($x); }
 static function late(){ return static::s(); } }
class B extends A { function m(mixed $x = 7){ return gettype($x); }
 function i(int|string|null $x = "zz"){ return gettype($x).$x; }
 function f(int|float $x = 3){ return gettype($x); }
 function ns(string|int|null $x = 5){ return gettype($x); }
 function o(T|int|null $x = 5){ return gettype($x); }
 function ar(array|string $x = "s"){ return gettype($x); }
 static function s(string|int $x = 9){ return gettype($x); } }
class C extends A { function m(?string $x = null){ return gettype($x); } function i(?int $x = null){ return gettype($x);} function f(?float $x=null){ return gettype($x);} function ar(?array $x=null){ return gettype($x);} }
function v(A $o){ foreach([$o->m(),$o->i(),$o->f(),$o->ns(),$o->o(),$o->ar(),$o::class] as $x) echo $x," "; echo "\n"; }
v(new A); v(new B); v(new C); echo A::late(), B::late(), "\n";
"#,
    );
    assert_eq!(out, "string integer double string NULL array A \ninteger stringzz integer integer integer string B \nNULL NULL NULL string NULL NULL C \nstringinteger\n");
}

/// The same holds behind an interface, for class, inheriting, plain and enum implementations,
/// with by-reference results of a selected default and nullsafe or empty-spread calls.
#[test]
fn test_selected_default_keeps_its_type_through_an_interface_parameter() {
    let out = compile_and_run(
        r#"<?php
class T { function __construct(public string $n) {} function __destruct(){ echo "~",$this->n," "; } }
interface I { function m(string $x = "a"); function r(int &$x = 1): mixed; }
class B implements I { function m(mixed $x = 7){ return gettype($x); } function r(int &$x = 2): int { $x++; return $x; } }
class C extends B { function m(mixed $x = 2.5){ return "C".gettype($x); } function r(int &$x = 5): int { $x += 10; return $x; } }
class D implements I { function m(string $x = "a"){ return "D".$x; } function r(int &$x = 1): string { return "D$x"; } }
enum E implements I { case One; function m(string|int $x = 3){ return "E".gettype($x); } function r(int &$x = 40): int { return $x; } }
function make(int $i): I { echo "mk "; return match($i) { 0 => new B, 1 => new C, 2 => new D, default => E::One }; }
function v(I $o, ?I $n) { echo $o->m(), " ", $o->r(), " ", $n?->m() ?? "null", " ", $o->m(...[]), "\n"; $z = 3; echo $o->r($z), $z, "\n"; }
for ($i = 0; $i < 4; $i++) { v(make($i), $i % 2 ? null : make($i)); echo make($i)->m(), "\n"; }
"#,
    );
    assert_eq!(out, "mk mk integer 3 integer integer\n44\nmk integer\nmk Cdouble 15 null Cdouble\n1313\nmk Cdouble\nmk mk Da D1 Da Da\nD33\nmk Da\nmk Einteger 40 null Einteger\n33\nmk Einteger\n");
}

/// Widened `protected`, `static::` and static-through-object calls keep the default's type, the
/// called class and the method each class runs.
#[test]
fn test_selected_default_type_in_protected_and_late_static_calls() {
    let out = compile_and_run(
        r#"<?php
class A {
    protected function p(string $x = "a", string $y = "y") { return "A" . $x . $y; }
    function go(string $s) { return $this->p() . $this->p(y: $s); }
    static function s(string $x = "a", int $n = 1) { return static::class . $x . $n; }
    static function late() { return static::s() . static::s(n: 4); }
    function object() { return $this->s(); }
}
class B extends A {
    protected function p(mixed $x = 7, string $y = "z") { return "B" . gettype($x) . $y; }
    static function s(string|int $x = 9, int $n = 2) { return static::class . gettype($x) . $n; }
}
class C extends B {}
class D extends B {
    protected function p(mixed $x = null, string $y = "w") { return "D" . gettype($x) . $y; }
    static function s(string|int $x = 9, int $n = 2) { return "!" . static::class . gettype($x) . $n; }
}
function v(A $o) { echo $o->go("s"), " ", $o->object(), "\n"; }
v(new A); v(new B); v(new C); v(new D);
echo A::late(), " ", B::late(), " ", C::late(), " ", D::late(), "\n";
"#,
    );
    assert_eq!(out, "AayAas Aa1\nBintegerzBintegers Binteger2\nBintegerzBintegers Cinteger2\nDNULLwDNULLs !Dinteger2\nAa1Aa4 Binteger2Binteger4 Cinteger2Cinteger4 !Dinteger2!Dinteger4\n");
}

/// Every supported target emits the override's default in the calls that omit the argument,
/// and leaves a call that passes it alone.
#[test]
fn test_selected_default_supported_target_assembly() {
    let dir = make_cli_test_dir("elephc_dispatched_defaults");
    let source = dir.join("main.php");
    fs::write(&source, r#"<?php
class A {
    public function n(int $r = 4): int { return $r; }
    public static function s(int $r = 4): int { return $r; }
    public static function late(): int { return static::s(); }
}
class B extends A {
    public function n(int $r = 1234): int { return $r; }
    public static function s(int $r = 1234): int { return $r; }
}
interface I { public function n(int $r = 4): int; }
class C implements I { public function n(int $r = 1234): int { return $r; } }
function via_class(A $o): int { return $o->n(); }
function via_interface(I $o): int { return $o->n(); }
function supplied(A $o): int { return $o->n(5); }
echo via_class(new A), via_class(new B), via_interface(new C), supplied(new B), A::late(), B::late();
"#).unwrap();
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let output = elephc_cli_command(&dir)
            .args(["--ir-opt=off", "--emit-asm", "--emit", "staticlib", "--target", target])
            .arg(&source).output().unwrap();
        assert!(output.status.success(), "{target}: {}", String::from_utf8_lossy(&output.stderr));
        let assembly = fs::read_to_string(dir.join("main.s")).unwrap();
        let body = |symbol: String, end: String| {
            assembly.split_once(&format!("{symbol}:\n")).unwrap_or_else(|| panic!("{target}: missing {symbol}"))
                .1.split_once(&format!("{end}:")).unwrap_or_else(|| panic!("{target}: missing {end}")).0
        };
        let function = |name: &str| body(
            elephc::names::function_symbol(name), elephc::names::function_epilogue_symbol(name),
        );
        let default = if target == "linux-x86_64" { "mov rax, 1234" } else { "mov x0, #1234" };
        assert!(function("via_class").contains(default), "{target}: {}", function("via_class"));
        assert!(function("via_interface").contains(default), "{target}: {}", function("via_interface"));
        assert!(!function("supplied").contains(default), "{target}: {}", function("supplied"));
        let late = assembly.split_once("_static_A_late:\n")
            .unwrap_or_else(|| panic!("{target}: missing late")).1;
        let late = late.split_once("@fn name=").map_or(late, |(body, _)| body);
        assert!(late.contains(default), "{target}: {late}");
    }
}
