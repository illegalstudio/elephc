//! Purpose:
//! End-to-end codegen tests for functions that read the result of a method whose return type is
//! undeclared and only known once the method body has been inferred.
//!
//! Called from:
//! - `cargo test --test codegen_tests_oop` through the OOP test module.
//!
//! Key details:
//! - `return $value;` has no syntactic type, so callers inferred before the method pass used to
//!   keep an `int` placeholder and coerce the real result through it.
//! - Every type involved is left undeclared on purpose: a declared return hides the regression.
//! - Expected output is copied from PHP.

use super::*;

/// Verifies a direct return and a return through a local keep the method's string result, with
/// the EIR passes on and off.
#[test]
fn test_function_returns_undeclared_method_result() {
    let source = r#"<?php
class L { public function show(string $value) { return $value; } }
function direct(L $label) { return $label->show("ok"); }
function local(L $label) { $r = $label->show("ok"); return $r; }
function overwritten(L $label) {
    $x = "";
    for ($i = 0; $i < 3; $i++) { $x = $label->show($x . "k" . $i); }
    return $x;
}
echo direct(new L()), "|", local(new L()), "|", overwritten(new L());
"#;
    assert_eq!(compile_and_run(source), "ok|ok|k0k1k2");
    assert_eq!(without_ir_opt(|| compile_and_run(source)), "ok|ok|k0k1k2");
}

/// Verifies every parameter representation survives the undeclared method and function returns.
#[test]
fn test_function_returns_undeclared_method_result_of_each_type() {
    let out = compile_and_run(
        r#"<?php
class A {
    public function f(float $v) { return $v; }
    public function b(bool $v) { return $v; }
    public function n(?string $v) { return $v; }
    public function a(array $v) { return $v; }
    public function o(A $v) { return $v; }
}
function f(A $a) { return $a->f(1.5); }
function b(A $a) { return $a->b(true); }
function n(A $a) { return $a->n(null); }
function s(A $a) { return $a->n("s"); }
function l(A $a) { return $a->a(["k" => "v"]); }
function o(A $a) { return $a->o($a); }
$a = new A();
var_dump(f($a), b($a), n($a), s($a), o($a) === $a);
echo l($a)["k"];
"#,
    );
    assert_eq!(out, "float(1.5)\nbool(true)\nNULL\nstring(1) \"s\"\nbool(true)\nv");
}

/// Verifies static, late static, inherited, `parent::` and interface calls.
#[test]
fn test_function_returns_undeclared_static_and_inherited_method_results() {
    let out = compile_and_run(
        r#"<?php
class P {
    public static function show(string $v) { return $v; }
    public static function late(float $v) { return static::pass($v); }
    public static function pass(float $v) { return $v; }
    public function s(string $v) { return $v; }
}
class Q extends P { public function up(string $v) { return parent::s($v); } }
interface I { public function w(string $v); }
class J implements I { public function w(string $v) { return $v; } }
function st() { return P::show("static"); }
function lt() { $x = Q::late(1.5); return $x; }
function inh(Q $q) { return $q->s("inherited"); }
function up(Q $q) { return $q->up("parent"); }
function iface(I $i) { return $i->w("interface"); }
echo st(), "|", lt(), "|", inh(new Q()), "|", up(new Q()), "|", iface(new J());
"#,
    );
    assert_eq!(out, "static|1.5|inherited|parent|interface");
}

/// Verifies function chains in both name orders, method chains, and chains that alternate
/// between functions and methods, which need one settling round per boundary.
#[test]
fn test_undeclared_method_result_through_call_chains() {
    let out = compile_and_run(
        r#"<?php
class A {
    public function m1(string $v) { return $v; }
    public function m2(A $a) { return g1($a); }
    public function m3(A $a) { return g2($a); }
    public function me(A $a) { return $a; }
}
function g1(A $a) { return $a->m1("deep"); }
function g2(A $a) { return $a->m2($a); }
function g3(A $a) { return $a->m3($a); }
function a(A $l) { return b($l); }
function b(A $l) { return c($l); }
function c(A $l) { return $l->m1("up"); }
function z(A $l) { return $l->m1("down"); }
function y(A $l) { $t = z($l); return $t; }
function x(A $l) { return y($l); }
function fluent(A $a) { return $a->me($a)->me($a)->m1("fluent"); }
function rec(A $a, int $n) { if ($n <= 0) { return $a->m1("rec"); } return rec($a, $n - 1); }
$a = new A();
echo g3($a), "|", $a->m3($a), "|", a($a), "|", x($a), "|", fluent($a), "|", rec($a, 3);
"#,
    );
    assert_eq!(out, "deep|deep|up|down|fluent|rec");
}

/// Verifies closures and first-class callables handed out by methods and functions.
#[test]
fn test_functions_returning_functions_from_undeclared_methods() {
    let out = compile_and_run(
        r#"<?php
class A {
    public function give(callable $c) { return $c; }
    public function name(string $s) { return $s; }
    public function mk(string $p) { return function (string $s) use ($p) { return $p . $s; }; }
}
function give(A $a) { return $a->give(fn(string $s) => $s . "!"); }
function invoked(A $a) { return $a->give(fn() => 5)(); }
function wrap(A $a) { return function () use ($a) { return $a->name("inner"); }; }
function mk(A $a) { return $a->mk("pre-"); }
function named(A $a) { return $a->name("fcc"); }
function fcc() { return named(...); }
$a = new A();
$k = fcc();
echo give($a)("x"), "|", invoked($a), "|", wrap($a)(), "|", mk($a)("y"), "|", $k($a), "|";
echo call_user_func('named', $a), "|", array_map('named', [$a])[0];
"#,
    );
    assert_eq!(out, "x!|5|inner|pre-y|fcc|fcc|fcc");
}

/// Verifies the result also reaches untyped parameters, by-reference outputs and properties the
/// method pass infers.
#[test]
fn test_undeclared_method_result_as_argument_and_property() {
    let out = compile_and_run(
        r#"<?php
class A { public $p; public function s(string $v) { return $v; } public function set(string $v) { $this->p = $v; } }
function pass($v) { return $v; }
function arg(A $a) { pass($a->s("first")); $z = pass($a->s("second")); return $z; }
function hinted(A $a): string { return pass($a->s("hinted")); }
function fill(A $a, &$out) { $out = $a->s("filled"); return $out; }
function prop(A $a) { $a->set("prop"); return $a->p; }
$a = new A();
$o = null;
echo arg($a), "|", hinted($a), "|", fill($a, $o), "|", $o, "|", prop($a);
"#,
    );
    assert_eq!(out, "second|hinted|filled|filled|prop");
}

/// Verifies valid bodies are no longer refused over the placeholder: `strict_types` bindings and
/// returns, and functions only reached through a dynamic call.
#[test]
fn test_undeclared_method_result_is_not_refused_as_int() {
    let out = compile_and_run(
        r#"<?php
declare(strict_types=1);
class L { public function show(string $v) { return $v; } public function arr(array $v) { return $v; } }
function ret(L $l): string { return $l->show("ret"); }
function take(string $s) { return $s; }
function arg(L $l) { return take($l->show("arg")); }
function idx(L $l) { return $l->arr(["x" => 7])["x"]; }
$l = new L();
echo ret($l), "|", arg($l);
foreach (['idx'] as $f) { echo "|", $f($l); }
"#,
    );
    assert_eq!(out, "ret|arg|7");
}

/// Verifies an undeclared `__get()` that serves properties of different types keeps each value's
/// own type, in a function and at top level. `ZipArchive::$numFiles` is read this way: folding the
/// integers into the string returns refused `--$i` and turned the count into text.
#[test]
fn test_undeclared_magic_get_keeps_each_property_type() {
    let out = compile_and_run(
        r#"<?php
class Z {
    private int $n = 2;
    private string $s = "s";
    public function __get(string $name) {
        if ($name === "num") { return $this->n; }
        if ($name === "none") { return null; }
        return $this->s;
    }
}
function countdown(Z $z) { $steps = 0; for ($i = $z->num; $i;) { --$i; $steps++; } return $steps; }
function read(Z $z) { return $z->num; }
$z = new Z();
var_dump(countdown($z), read($z), $z->num, $z->none, $z->text);
for ($i = $z->num; $i;) { --$i; }
var_dump($i);
"#,
    );
    assert_eq!(out, "int(2)\nint(2)\nint(2)\nNULL\nstring(1) \"s\"\nint(0)\n");
}

/// Verifies a function reading a property is typed again when another function, or top-level code,
/// stores an undeclared method result in it. The reader is walked first and saw `$p = 0` only.
#[test]
fn test_property_retyped_by_method_result_reaches_other_readers() {
    let out = compile_and_run(
        r#"<?php
class A { public $p = 0; public $q = 0; public function show($value) { return $value; } }
function read(A $a) { return $a->p; }
function outer(A $a) { return read($a); }
function write(A $a) { $a->p = $a->show("ok"); }
function readTop(A $a) { return $a->q; }
$a = new A();
write($a);
$a->q = $a->show("top");
var_dump(read($a), outer($a), readTop($a));
"#,
    );
    assert_eq!(out, "string(2) \"ok\"\nstring(2) \"ok\"\nstring(3) \"top\"\n");
}

/// Verifies a caller is walked again when only the signature of the callable its callee returns
/// moves: `make_label()` stays `callable`, and `labels()` needs to know that it returns a string.
#[test]
fn test_returned_callable_signature_reaches_callers() {
    let out = compile_and_run(
        r#"<?php
class A { public function make() { return fn() => "ok"; } }
function make_label(A $a) { return $a->make(); }
function labels(A $a): array<string> { $cb = make_label($a); return [$cb()]; }
echo labels(new A())[0];
"#,
    );
    assert_eq!(out, "ok");
}
