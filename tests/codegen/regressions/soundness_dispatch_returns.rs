//! Purpose:
//! Integration tests for the return type of a method that a subclass overrides. A call through
//! the parent type was typed by the parent's inferred return, but it enters whichever body the
//! object's class selects, so a child returning another type had its value read back as the
//! parent's (a float's bits printed as an integer, a string pointer printed as `int(0)`).
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Expected values are real `php` 8.5 output for the same fixtures.
//! - Runtime values come from `$argc`, so constant folding cannot hollow a probe.
//! - The last tests pin the other direction: overrides that agree keep the typed method call,
//!   and the ones that disagree degrade to a boxed `mixed` result in every body.

use crate::support::*;

/// Emits the optimized EIR module text of `source`.
fn emitted_ir(source: &str) -> String {
    let dir = make_cli_test_dir("elephc_soundness_dispatch_returns_ir");
    let path = dir.join("main.php");
    std::fs::write(&path, source).unwrap();
    let output = elephc_cli_command(&dir).arg("--emit-ir").arg(&path).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    std::fs::remove_dir_all(dir).unwrap();
    String::from_utf8(output.stdout).unwrap()
}

/// Returns the printed EIR line of the first `method_call` inside the function whose header
/// starts with `header` (for example `function total(`).
fn method_call_line(ir: &str, header: &str) -> String {
    ir.split(header)
        .nth(1)
        .unwrap_or_else(|| panic!("missing {header} in:\n{ir}"))
        .split("\n  function ")
        .next()
        .unwrap()
        .lines()
        .find(|line| line.contains("= method_call "))
        .unwrap_or_else(|| panic!("no method call in {header}:\n{ir}"))
        .trim()
        .to_string()
}

/// Returns the return type the EIR header of the function `header` declares.
fn declared_return(ir: &str, header: &str) -> String {
    let line = ir
        .lines()
        .find(|line| line.contains(header))
        .unwrap_or_else(|| panic!("missing {header} in:\n{ir}"));
    line.split("->").nth(1).unwrap_or("").split_whitespace().next().unwrap_or("").to_string()
}

/// A call through the parent type reads the value of the body that really answers, not the parent's inferred type.
#[test]
fn test_overridden_method_returns_each_bodys_own_type() {
    let out = compile_and_run(
        r#"<?php
class B2 { function m() { return 1; } }
class C2 extends B2 { function m() { return 2.5; } }
function c2(B2 $b) { return $b->m(); }
var_dump(c2($argc > 5 ? new B2 : new C2));
var_dump(c2($argc > 5 ? new C2 : new B2));
"#,
    );
    assert_eq!(
        out,
        r#"float(2.5)
int(1)
"#
    );
}

/// An abstract parent, a child concatenating its argument and a parent returning another type agree on one return representation.
#[test]
fn test_abstract_and_concat_overrides_return_their_own_values() {
    let out = compile_and_run(
        r#"<?php
abstract class A3 { abstract function m($x); function go($x) { return $this->m($x); } }
class D3 extends A3 { function m($x) { return $x . "y"; } }
var_dump((new D3)->go("a"));
class A4 { function go() { return $this->m(); } function m() { return 0; } }
class D4 extends A4 { function m() { return 1.5; } }
class E4 extends A4 { function m() { return "s"; } }
var_dump((new D4)->go(), (new E4)->go(), (new A4)->go());
class P6 { function m($x) { return 5; } }
class Q6 extends P6 { function m($x) { return $x . "c"; } }
function f6(P6 $p) { return $p->m("s"); }
var_dump(f6(new Q6), f6(new P6));
"#,
    );
    assert_eq!(
        out,
        r#"string(2) "ay"
float(1.5)
string(1) "s"
int(0)
string(2) "sc"
int(5)
"#
    );
}

/// A late-static call into a static method a child overrides with another return type.
#[test]
fn test_late_static_call_reaches_the_overriding_static_method() {
    let out = compile_and_run(
        r#"<?php
class S5 { static function make() { return 1; } static function go() { return static::make(); } }
class T5 extends S5 { static function make() { return "str"; } }
var_dump(T5::go(), S5::go());
"#,
    );
    assert_eq!(
        out,
        r#"string(3) "str"
int(1)
"#
    );
}

/// Three-level hierarchies and a trait method overridden below the caller's type.
#[test]
fn test_overrides_in_a_deeper_hierarchy_and_through_a_trait() {
    let out = compile_and_run(
        r#"<?php
class L1 { function m() { return 1; } }
class L2 extends L1 { }
class L3 extends L2 { function m() { return "three"; } }
function f7(L1 $a) { return $a->m(); }
function f8(L2 $a) { return $a->m(); }
var_dump(f7(new L3), f8(new L3), f7(new L1), f8(new L2));
trait Hello { function greet() { return "hi"; } }
class T1 { use Hello; }
class T3 extends T1 { function greet() { return 3.5; } }
function g(T1 $t) { return $t->greet(); }
var_dump(g(new T3), g(new T1));
"#,
    );
    assert_eq!(
        out,
        r#"string(5) "three"
string(5) "three"
int(1)
int(1)
float(3.5)
string(2) "hi"
"#
    );
}

/// A body that always throws takes no part in the agreement; void, empty-array and final methods behave.
#[test]
fn test_overrides_with_throwing_void_and_array_bodies() {
    let out = compile_and_run(
        r#"<?php
class Th { function m() { throw new LogicException("abstract"); } }
class Th2 extends Th { function m() { return "ok"; } }
function t(Th $x) { return $x->m(); }
var_dump(t(new Th2));
class Vd { function run() { } }
class Vd2 extends Vd { function run() { return 7; } }
function r(Vd $v) { return $v->run(); }
var_dump(r(new Vd2), r(new Vd));
class Ar { function items() { return []; } }
class Ar2 extends Ar { function items() { return [1, 2]; } }
function it(Ar $a) { return $a->items(); }
var_dump(it(new Ar2), it(new Ar));
class Fin { final function m() { return 1; } }
var_dump((new Fin)->m() + 1);
"#,
    );
    assert_eq!(
        out,
        r#"string(2) "ok"
int(7)
NULL
array(2) {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
array(0) {
}
int(2)
"#
    );
}

/// Overrides that agree on the return type keep answering correctly.
#[test]
fn test_overrides_that_agree_keep_returning_correct_values() {
    let out = compile_and_run(
        r#"<?php
class Base { function size() { return 1; } function name() { return "base"; } }
class Kid extends Base { function size() { return 2; } function name() { return "kid"; } }
function total(Base $b) { return $b->size() + 1; }
function label(Base $b) { return $b->name() . "!"; }
var_dump(total(new Kid), total(new Base), label(new Kid), label(new Base));
"#,
    );
    assert_eq!(
        out,
        r#"int(3)
int(2)
string(4) "kid!"
string(5) "base!"
"#
    );
}

/// An interface plus abstract template method, __toString, parent:: with ??, new static and callable returns.
#[test]
fn test_interface_abstract_magic_and_late_static_overrides() {
    let out = compile_and_run(
        r#"<?php
interface Shape { function area(); }
abstract class Base implements Shape {
    function describe() { return "area=" . $this->area(); }
    function twice() { return $this->area() * 2; }
}
class Sq extends Base { function area() { return 4; } }
class Ci extends Base { function area() { return 1.5; } }
class Nm extends Base { function area() { return "none"; } }
echo (new Sq)->describe(), " ", (new Ci)->describe(), " ", (new Nm)->describe(), "\n";
var_dump((new Sq)->twice(), (new Ci)->twice());
function viaIface(Shape $s) { return $s->area(); }
var_dump(viaIface(new Sq), viaIface(new Ci), viaIface(new Nm));
class Str1 { function __toString() { return "s1"; } }
class Str2 extends Str1 { function __toString() { return "s2"; } }
echo new Str1, new Str2, "\n";
class Reg { protected $d = ["a" => 7]; function get($k) { return $this->d[$k] ?? null; } }
class Reg2 extends Reg { function get($k) { return parent::get($k) ?? 0; } }
$r = new Reg2;
var_dump($r->get("a"), $r->get("zz"), (new Reg)->get("q"));
class Fac { static function make() { return new static; } function name() { return "fac"; } }
class Fac2 extends Fac { function name() { return 2; } }
var_dump(Fac::make()->name(), Fac2::make()->name());
class Cb { function run(callable $f) { return $f(1); } }
class Cb2 extends Cb { function run(callable $f) { return (string)$f(1); } }
var_dump((new Cb)->run(fn($x) => $x + 1), (new Cb2)->run(fn($x) => $x + 1));
class Cnt { private $n = 0; function inc() { $this->n++; return $this; } function n() { return $this->n; } }
class Cnt2 extends Cnt { function n() { return parent::n() . "!"; } }
var_dump((new Cnt)->inc()->n(), (new Cnt2)->inc()->n());
"#,
    );
    assert_eq!(
        out,
        r#"area=4 area=1.5 area=none
int(8)
float(3)
int(4)
float(1.5)
string(4) "none"
s1s2
int(7)
int(0)
NULL
string(3) "fac"
int(2)
int(2)
string(1) "2"
int(1)
string(2) "1!"
"#
    );
}

/// parent:: calls, generator and nullable overrides, an abstract template method and a three-level chain.
#[test]
fn test_overrides_through_parent_calls_generators_and_nullable_returns() {
    let out = compile_and_run(
        r#"<?php
class Pa { function m() { return 1; } function who() { return "pa"; } }
class Ch extends Pa {
    function m() { return parent::m() + 0.5; }
    function who() { return parent::who() . "/ch"; }
}
function viaParent(Pa $p) { return $p->m(); }
var_dump(viaParent(new Ch), viaParent(new Pa));
var_dump((new Ch)->who(), (new Pa)->who());
class Gp { function items() { yield 1; yield 2; } }
class Gc extends Gp { function items() { yield "a"; } }
function firstOf(Gp $g) { foreach ($g->items() as $v) { return $v; } }
var_dump(firstOf(new Gc), firstOf(new Gp));
class Np { function find($k) { return $k > 0 ? "found" : null; } }
class Nc extends Np { function find($k) { return $k > 0 ? 7 : null; } }
function look(Np $n, $k) { return $n->find($k); }
var_dump(look(new Nc, $argc), look(new Np, $argc), look(new Nc, 0));
abstract class Shape { abstract function area(); function describe() { return "area=" . $this->area(); } }
class Sq extends Shape { function area() { return 4; } }
class Ci extends Shape { function area() { return 3.14; } }
echo (new Sq)->describe(), " ", (new Ci)->describe(), "\n";
class Cnt { function n() { return 0; } }
class Cnt2 extends Cnt { function n() { return 1; } }
class Cnt3 extends Cnt2 { function n() { return 2; } }
function cn(Cnt $c) { return $c->n() + 1; }
var_dump(cn(new Cnt3), cn(new Cnt2), cn(new Cnt));
"#,
    );
    assert_eq!(
        out,
        r#"float(1.5)
int(1)
string(5) "pa/ch"
string(2) "pa"
string(1) "a"
int(1)
int(7)
string(5) "found"
NULL
area=4 area=3.14
int(3)
int(2)
int(1)
"#
    );
}

/// Overrides that agree keep the typed method call: the result is an unboxed int or string.
#[test]
fn test_overrides_that_agree_keep_the_typed_method_call() {
    let ir = emitted_ir(
        r#"<?php
class Base { function size() { return 1; } function name() { return "base"; } }
class Kid extends Base { function size() { return 2; } function name() { return "kid"; } }
function total(Base $b) { return $b->size() + 1; }
function label(Base $b) { return $b->name() . "!"; }
echo total(new Kid), label(new Base), "\n";
"#,
    );
    let size = method_call_line(&ir, "function total(");
    assert!(size.contains(": I64 php=int = method_call "), "{size}");
    let name = method_call_line(&ir, "function label(");
    assert!(name.contains(": Str php=string"), "{name}");
    assert_eq!(declared_return(&ir, "function Kid::size("), "I64");
    assert_eq!(declared_return(&ir, "function Base::size("), "I64");
}

/// Overrides that disagree answer boxed in every body, so the vtable slot has one contract.
#[test]
fn test_overrides_that_disagree_return_a_boxed_value_from_every_body() {
    let ir = emitted_ir(
        r#"<?php
class B2 { function m() { return 1; } }
class C2 extends B2 { function m() { return 2.5; } }
function c2(B2 $b) { return $b->m(); }
echo c2($argc > 5 ? new B2 : new C2), "\n";
"#,
    );
    let call = method_call_line(&ir, "function c2(");
    assert!(call.contains("php=mixed"), "{call}");
    assert_eq!(declared_return(&ir, "function B2::m("), "Heap(Mixed)");
    assert_eq!(declared_return(&ir, "function C2::m("), "Heap(Mixed)");
}

/// A method nothing overrides keeps the type its body infers, whatever else the program has.
#[test]
fn test_a_method_without_an_override_keeps_its_inferred_type() {
    let ir = emitted_ir(
        r#"<?php
class Solo { function half() { return 2.5; } }
class B2 { function m() { return 1; } }
class C2 extends B2 { function m() { return "s"; } }
function use_solo(Solo $s) { return $s->half() * 2; }
echo use_solo(new Solo), (new C2)->m(), "\n";
"#,
    );
    let call = method_call_line(&ir, "function use_solo(");
    assert!(call.contains(": F64 php=float = method_call "), "{call}");
}
