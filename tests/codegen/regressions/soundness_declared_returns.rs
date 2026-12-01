//! Purpose:
//! Integration tests for a declared child return type that differs from its parent's
//! representation. A call through the parent reads the parent's signature, but the object's own
//! body returns in the representation of ITS declaration, so a child declaring `int` under a
//! parent declaring `int|string` (or `?int`, `mixed`, an untyped parent, an abstract or interface
//! declaration) was read back as a box and crashed or printed garbage.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Expected values are real `php` 8.5 output for the same fixtures.
//! - Runtime values come from `$_SERVER['argc']`, so constant folding cannot hollow a probe.
//! - The last tests pin the other direction: declarations of one representation (two classes,
//!   two `int`s) keep their declared, unboxed return types.

use crate::support::*;

/// Emits the optimized EIR module text of `source`.
fn emitted_ir(source: &str) -> String {
    let dir = make_cli_test_dir("elephc_soundness_declared_returns_ir");
    let path = dir.join("main.php");
    std::fs::write(&path, source).unwrap();
    let output = elephc_cli_command(&dir).arg("--emit-ir").arg(&path).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    std::fs::remove_dir_all(dir).unwrap();
    String::from_utf8(output.stdout).unwrap()
}

/// Returns the EIR header line of the function whose header starts with `header`.
fn function_header(ir: &str, header: &str) -> String {
    ir.lines()
        .find(|line| line.contains(header))
        .unwrap_or_else(|| panic!("missing {header} in:\n{ir}"))
        .trim()
        .to_string()
}

/// A child declaring `int` under a parent declaring `int|string`.
#[test]
fn test_child_int_under_parent_int_or_string() {
    let out = compile_and_run(
        r#"<?php
class A { function m(): int|string { return $_SERVER['argc'] > 5 ? "s" : 1; } }
class B extends A { function m(): int { return 2; } }
function f(A $a) { var_dump($a->m()); }
f(new B); f(new A);
"#,
    );
    assert_eq!(out, "int(2)\nint(1)\n");
}

/// `?T` beside `T`, a narrower union and a `mixed` parent.
#[test]
fn test_nullable_union_and_mixed_parents_with_narrower_children() {
    let out = compile_and_run(
        r#"<?php
class A { function m(): ?int { return $_SERVER['argc'] > 5 ? null : 1; } }
class B extends A { function m(): int { return 2; } }
function f(A $a) { var_dump($a->m()); }
f(new B); f(new A);
class A2 { function m(): int|string { return $_SERVER['argc'] > 5 ? "s" : 1; } }
class B2 extends A2 { function m(): string { return "two"; } }
function f2(A2 $a) { var_dump($a->m()); }
f2(new B2); f2(new A2);
class A3 { function m(): mixed { return $_SERVER['argc'] > 5 ? "s" : 1; } }
class B3 extends A3 { function m(): float { return 2.5; } }
function f3(A3 $a) { var_dump($a->m()); }
f3(new B3); f3(new A3);
"#,
    );
    assert_eq!(
        out,
        "int(2)\nint(1)\nstring(3) \"two\"\nint(1)\nfloat(2.5)\nint(1)\n"
    );
}

/// An untyped parent with differently typed children, an interface and an abstract parent.
#[test]
fn test_untyped_interface_and_abstract_parents_with_typed_children() {
    let out = compile_and_run(
        r#"<?php
class A { function m() { return $_SERVER['argc'] > 5 ? "s" : 1; } }
class B extends A { function m(): float { return 2.5; } }
class C extends A { function m(): string { return "c"; } }
class D extends A { function m(): int { return 7; } }
function f(A $a) { var_dump($a->m()); }
f(new B); f(new A); f(new C); f(new D);
interface I { function m(): int|string; }
class X implements I { function m(): int { return 4; } }
class Y implements I { function m(): string { return "y"; } }
function g(I $i) { var_dump($i->m()); }
g(new X); g(new Y);
abstract class P { abstract function m(): int|float; }
class P1 extends P { function m(): float { return 1.5; } }
function h(P $p) { var_dump($p->m()); }
h(new P1);
abstract class Q { abstract function m(): int|float; }
class Q1 extends Q { function m(): int { return 3; } }
function hq(Q $q) { var_dump($q->m()); }
hq(new Q1);
"#,
    );
    assert_eq!(
        out,
        "float(2.5)\nint(1)\nstring(1) \"c\"\nint(7)\nint(4)\nstring(1) \"y\"\nfloat(1.5)\nint(3)\n"
    );
}

/// `static`/`self`, `void`, nullable objects, traits, a body that never returns and static methods.
#[test]
fn test_object_void_trait_never_and_static_declarations() {
    let out = compile_and_run(
        r#"<?php
class A { function me(): static { return $this; } function self_(): self { return $this; } function v(): void { echo "A\n"; } }
class B extends A { function me(): static { return $this; } function self_(): B { return $this; } function v(): void { echo "B\n"; } }
function f(A $a) { var_dump(get_class($a->me()), get_class($a->self_())); $a->v(); }
f(new B); f(new A);
class O1 { function m(): ?A { return null; } }
class O2 extends O1 { function m(): B { return new B; } }
function g(O1 $o) { var_dump($o->m() === null); }
g(new O1); g(new O2);
trait T { function m(): int|string { return 5; } }
class U1 { function m(): int|string|null { return null; } }
class U2 extends U1 { use T; }
function h(U1 $u) { var_dump($u->m()); }
h(new U1); h(new U2);
class N1 { function m(): int|string { throw new Exception("x"); } }
class N2 extends N1 { function m(): int { return 9; } }
function k(N1 $n) { try { var_dump($n->m()); } catch (Exception $e) { echo "caught\n"; } }
k(new N1); k(new N2);
class S1 { static function m(): int|string { return 1; } }
class S2 extends S1 { static function m(): int { return 2; } }
function s(string $c) { var_dump($c::m()); }
s('S1'); s('S2');
"#,
    );
    assert_eq!(
        out,
        "string(1) \"B\"\nstring(1) \"B\"\nB\nstring(1) \"A\"\nstring(1) \"A\"\nA\n\
         bool(true)\nbool(false)\nNULL\nint(5)\ncaught\nint(9)\nint(1)\nint(2)\n"
    );
}

/// An interface method with a nullable or wider declaration and a narrower implementation.
#[test]
fn test_interface_with_narrower_implementations() {
    let out = compile_and_run(
        r#"<?php
interface I { function m(): int|string; }
class X implements I { function m(): int { return 4; } }
class Y implements I { function m(): string { return "y"; } }
class Z implements I { function m(): int|string { return $_SERVER['argc'] > 5 ? "z" : 9; } }
function g(I $i) { var_dump($i->m()); }
g(new X); g(new Y); g(new Z);
interface J { function n(): ?int; }
class J1 implements J { function n(): int { return 3; } }
class J2 implements J { function n(): ?int { return null; } }
function h(J $j) { var_dump($j->n()); }
h(new J1); h(new J2);
interface K { function f(): float|int; }
class K1 implements K { function f(): float { return 1.5; } }
function k(K $x) { var_dump($x->f()); }
k(new K1);
"#,
    );
    assert_eq!(
        out,
        "int(4)\nstring(1) \"y\"\nint(9)\nint(3)\nNULL\nfloat(1.5)\n"
    );
}

/// Declarations of one representation keep their declared, unboxed return types.
#[test]
fn test_declarations_of_one_representation_stay_typed() {
    let source = r#"<?php
class Base { function id(): int { return 1; } function make(): Base { return new Base; } }
class Kid extends Base { function id(): int { return 2; } function make(): Kid { return new Kid; } }
function f(Base $b) { echo $b->id(), get_class($b->make()), "\n"; }
f(new Base); f(new Kid);
"#;
    assert_eq!(compile_and_run(source), "1Base\n2Kid\n");
    let ir = emitted_ir(source);
    assert!(function_header(&ir, "function Base::id(").contains("-> I64"));
    assert!(function_header(&ir, "function Kid::id(").contains("-> I64"));
    assert!(function_header(&ir, "function Kid::make(").contains("-> Heap(Object)"));
}
