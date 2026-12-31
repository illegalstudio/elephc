//! Purpose:
//! Regressions for callables that must select a method from the receiver's runtime class.
//!
//! Called from:
//! - The OOP codegen integration test module.
//!
//! Key details:
//! - Every program runs normally and under heap debug, and must release all storage.
//! - Expected output is what PHP prints for the same source.
//! - The emitter test covers all five supported targets.

use crate::support::*;
use std::fs;

/// Checks one program's output in an ordinary run and in a leak-checked heap-debug run.
fn assert_runtime_class_output(source: &str, expected: &str) {
    assert_eq!(compile_and_run(source), expected);
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout: {}\nstderr: {}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected, "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `$o->n(...)` runs the override of the object it was taken from, not the declared type's body.
#[test]
fn test_first_class_method_callable_runs_runtime_class_override() {
    assert_runtime_class_output(
        r#"<?php
class A { public function n(int $r): string { return "a$r"; } }
class B extends A { public function n(int $r): string { return "b$r"; } }
class C extends B {}
function stored(A $o): string { $f = $o->n(...); return $f(1); }
function immediate(A $o): string { return ($o->n(...))(2); }
function forwarded(A $o): string { return call_user_func($o->n(...), 3); }
function invoke(callable $f): string { return $f(4); }
foreach ([new A(), new B(), new C()] as $o) {
    echo stored($o), immediate($o), forwarded($o), invoke($o->n(...)), "|";
}
"#,
        "a1a2a3a4|b1b2b3b4|b1b2b3b4|",
    );
}

/// Dispatch of first-class method callables does not depend on EIR optimization.
#[test]
fn test_first_class_method_callable_runs_runtime_class_override_no_ir_opt() {
    without_ir_opt(test_first_class_method_callable_runs_runtime_class_override);
}

/// An override binds its own defaults, extra optional parameters and variadic tail.
#[test]
fn test_first_class_method_callable_binds_override_signature() {
    assert_runtime_class_output(
        r#"<?php
class A {
    public function n(int $r = 1): string { return "a$r"; }
    public function v(string ...$x): string { return "a" . json_encode($x); }
}
class B extends A {
    public function n(int $r = 2, string $z = "z"): string { return "b$r$z"; }
    public function v(string ...$x): string { return "b" . json_encode($x); }
}
function via(A $o): void {
    $f = $o->n(...);
    $v = $o->v(...);
    echo $f(), $f(r: 7), $v("p", "q"), $v("p", k: "q"), "|";
}
via(new A());
via(new B());
"#,
        concat!(
            r#"a1a7a["p","q"]a{"0":"p","k":"q"}|"#,
            r#"b2zb7zb["p","q"]b{"0":"p","k":"q"}|"#,
        ),
    );
}

/// A covariant generic receiver holding a sibling instantiation collects unknown named arguments.
#[test]
fn test_method_callable_generic_sibling_collects_named_variadics() {
    assert_runtime_class_output(
        r#"<?php
class Animal {}
class Dog extends Animal {}
class Box<+T> {
    public function __construct(private T $value) {}
    public function v(string ...$x): string { return self::class . json_encode($x); }
}
function bound(Box<Animal> $b): string { $f = $b->v(...); return $f("p", k: "q") . $f("r"); }
function pair(Box<Animal> $b): string { $c = [$b, 'v']; return $c("p", k: "q"); }
echo bound(new Box<Animal>(new Animal())), "|", bound(new Box<Dog>(new Dog())), "|";
echo pair(new Box<Dog>(new Dog()));
"#,
        concat!(
            r#"Box<Animal>{"0":"p","k":"q"}Box<Animal>["r"]|"#,
            r#"Box<Dog>{"0":"p","k":"q"}Box<Dog>["r"]|Box<Dog>{"0":"p","k":"q"}"#,
        ),
    );
}

/// A by-reference callable on a sibling instantiation takes that sibling's own default.
#[test]
fn test_reference_method_callable_generic_sibling_default() {
    assert_runtime_class_output(
        r#"<?php
class Animal {}
class Dog extends Animal {}
class Pup extends Dog {}
class Box<+T> {
    public function __construct(private T $value) {}
    public function n(int &$i, string $s = self::class): string { $i++; return self::class . "/" . $s; }
}
function via(Box<Animal> $b): string { $i = 0; $f = $b->n(...); return $f($i) . "," . $f($i, "x") . $i; }
echo via(new Box<Animal>(new Animal())), "|", via(new Box<Dog>(new Dog())), "|", via(new Box<Pup>(new Pup()));
"#,
        concat!(
            "Box<Animal>/Box<Animal>,Box<Animal>/x2|",
            "Box<Dog>/Box<Dog>,Box<Dog>/x2|",
            "Box<Pup>/Box<Pup>,Box<Pup>/x2",
        ),
    );
}

/// Overrides with covariant returns keep each result's representation and ownership.
#[test]
fn test_first_class_method_callable_returns_override_result() {
    assert_runtime_class_output(
        r#"<?php
class A {
    public string $s = "prop";
    public function n(int $r): mixed { return $r; }
    public function o(): ?A { return null; }
    public function id(array $x): array { return [count($x)]; }
}
class B extends A {
    public function n(int $r): string { return $this->s . $r; }
    public function o(): B { return $this; }
    public function id(array $x): array { return $x; }
}
function via(A $o): void {
    for ($i = 0; $i < 3; $i++) {
        $n = $o->n(...);
        $self = $o->o(...);
        $id = $o->id(...);
        $x = $self();
        echo json_encode($n($i)), $x === null ? "null" : $x::class, json_encode($id([$i, "x$i"])), ";";
    }
}
via(new A());
via(new B());
"#,
        concat!(
            "0null[2];1null[2];2null[2];",
            r#""prop0"B[0,"x0"];"prop1"B[1,"x1"];"prop2"B[2,"x2"];"#,
        ),
    );
}

/// By-reference parameters of an override write through to the caller's variables.
#[test]
fn test_first_class_method_callable_override_writes_references() {
    assert_runtime_class_output(
        r#"<?php
class A {
    public function r(array &$a, int $n): string { $a[] = $n; return "a" . count($a); }
    public function i(int &$i): void { $i++; }
}
class B extends A {
    public function r(array &$a, int $n): string { $a[] = $n; $a[] = "t"; return "b" . count($a); }
    public function i(int &$i): void { $i += 10; }
}
function arrays(A $o): void {
    $a = [1];
    $f = $o->r(...);
    echo $f($a, 3), $f(n: 9, a: $a), json_encode($a);
}
function ints(A $o): void {
    $n = 1;
    $f = $o->i(...);
    $f($n);
    $f(i: $n);
    echo $n, "|";
}
foreach ([new A(), new B()] as $o) { arrays($o); ints($o); }
"#,
        r#"a2a3[1,3,9]3|b3b5[1,3,"t",9,"t"]21|"#,
    );
}

/// An omitted optional argument takes the override's default, in the override's class scope,
/// while by-reference parameters stay bound to the caller's variables.
#[test]
fn test_method_callable_override_defaults_with_references() {
    assert_runtime_class_output(
        r#"<?php
class A {
    const D = 3;
    public function n(int &$i, int $r = 1): string { $i += $r; return "a$r"; }
    public function o(int $r = 4, int &$i = 5): string { $i += $r; return "ao$r,$i"; }
}
class B extends A {
    const D = 9;
    public function n(int &$i, int $r = self::D * 2, string $z = "z"): string { $i += $r; return "b$r$z"; }
    public function o(int $r = 7, int &$i = 8): string { $i += $r; return "bo$r,$i"; }
}
class C extends B {}
class E extends B {
    const D = 100;
    public function n(int &$i, int $r = 11, string $z = "y"): string { $i += $r; return "e$r$z"; }
}
function supplied(A $o): string { $x = 1; $f = $o->n(...); return $f($x) . $f(i: $x) . $f($x, 5) . "=$x"; }
function omitted(A $o): string { $x = 1; $f = $o->o(...); return $f() . $f(1) . $f(2, $x) . $f(i: $x) . "=$x"; }
foreach ([new A(), new B(), new C(), new E()] as $o) { echo supplied($o), " ", omitted($o), "|"; }
"#,
        concat!(
            "a1a1a5=8 ao4,9ao1,6ao2,3ao4,7=7|",
            "b18zb18zb5z=42 bo7,15bo1,9bo2,3bo7,10=10|",
            "b18zb18zb5z=42 bo7,15bo1,9bo2,3bo7,10=10|",
            "e11ye11ye5y=28 bo7,15bo1,9bo2,3bo7,10=10|",
        ),
    );
}

/// Selecting an override's default does not depend on EIR optimization.
#[test]
fn test_method_callable_override_defaults_with_references_no_ir_opt() {
    without_ir_opt(test_method_callable_override_defaults_with_references);
}

/// Object, array and widened defaults of an override are built for the call and released.
#[test]
fn test_method_callable_override_heap_defaults_with_references() {
    assert_runtime_class_output(
        r#"<?php
class T {
    public function __construct(public string $n) {}
    public function __destruct() { echo "~", $this->n; }
}
class A {
    public function t(int &$i, ?T $t = null): string { $i++; return $t === null ? "null" : $t->n; }
    public function w(array &$a, int $k = 1, string $s = "p"): ?array { $a[] = $s . $k; return null; }
    public function u(int &$i, int $r = 1): string { $i += $r; return "a$r"; }
    public function e(int &$i, string $m = "am"): string { $i++; throw new Exception($m); }
}
class B extends A {
    public function t(int &$i, ?T $t = new T("def")): string { $i += 2; return $t === null ? "null" : $t->n; }
    public function w(array &$a, int $k = 2, string $s = "q", array $z = ["d", 1]): ?array { $a[] = $s . $k; return $z; }
    public function u(int &$i, int|string $r = "two", int &$x = 9): string { $i++; $x++; return "b$r$x"; }
    public function e(int &$i, string $m = "bm"): string { $i++; throw new Exception(str_repeat($m, 2)); }
}
function via(A $o): void {
    $x = 0;
    $t = $o->t(...);
    echo $t($x), ",", $t($x, null), ",", $t(t: new T("arg"), i: $x), ";";
    $a = [];
    $w = $o->w(...);
    echo json_encode([$w($a), $w($a, s: "n")]), json_encode($a);
    $u = $o->u(...);
    echo $u($x), $u($x, 4), ";";
    $e = $o->e(...);
    try { echo $e($x); } catch (Exception $caught) { echo $caught->getMessage(); }
    echo "=$x|";
}
via(new A());
via(new B());
"#,
        concat!(
            r#"null,null,~argarg;[null,null]["p1","n1"]a1a4;am=9|"#,
            r#"~defdef,null,~argarg;[["d",1],["d",1]]["q2","n2"]btwo10b410;bmbm=9|"#,
        ),
    );
}

/// A callable keeps the class of the object it was taken from, and can be called after a branch.
#[test]
fn test_reference_method_callable_keeps_receiver_across_control_flow() {
    assert_runtime_class_output(
        r#"<?php
class Other { public function n(int &$i, int $r = 50): string { $i -= $r; return "other$r"; } }
class A {
    public function n(int &$i, int $r = 1): string { $i += $r; return "a$r"; }
    private function p(int &$i, int $r = 5): string { $i += $r; return "ap$r"; }
    public function own(A $o): string { $x = 0; $f = $o->p(...); return $f($x) . $x; }
}
class B extends A {
    public function n(int &$i, int $r = 2): string { $i += $r; return "b$r"; }
    public function p(int &$i, int $r = 6): string { return "bp"; }
}
function reassigned(A $o): string {
    $x = 1;
    $f = $o->n(...);
    $o = new Other();
    return $f($x) . $f($x, 4) . "=$x";
}
function branched(A $o, Other $p, bool $c): string {
    $x = 1;
    $f = $o->n(...);
    $g = $p->n(...);
    if ($c) { $s = $f($x); } else { $s = $f($x, 8); }
    return $s . $g($x) . $f($x) . "=$x";
}
foreach ([new A(), new B()] as $o) {
    echo reassigned($o), " ", branched($o, new Other(), true), " ", branched($o, new Other(), false),
        " ", (new A())->own($o), "|";
}
"#,
        concat!(
            "a1a4=6 a1other50a1=-47 a8other50a1=-40 ap55|",
            "b2b4=7 b2other50b2=-45 b8other50b2=-39 ap55|",
        ),
    );
}

/// An override's own parameter names and types bind the arguments of a by-reference callable.
#[test]
fn test_reference_method_callable_checks_override_arguments() {
    assert_runtime_class_output(
        r#"<?php
class A { public function n(int &$i, int $r = 1): string { $i += $r; return "a$r"; } }
class B extends A { public function n(int &$i, int $k = 2): string { $i += $k; return "b$k"; } }
function renamed(A $o): void {
    $x = 1;
    $f = $o->n(...);
    try { echo $f($x, r: 5), $x; } catch (Error $e) { echo $e->getMessage(), $x; }
}
function typed(A $o, mixed $m): void {
    $x = 1;
    $f = $o->n(...);
    try { echo $f($x, $m), $x; } catch (TypeError $e) { echo substr($e->getMessage(), 0, 58); }
}
renamed(new B());
echo "|";
typed(new A(), "zz");
echo "|";
typed(new B(), "zz");
echo "|";
typed(new B(), "12");
"#,
        concat!(
            "Unknown named parameter $r1|",
            "A::n(): Argument #2 ($r) must be of type int, string given|",
            "B::n(): Argument #2 ($k) must be of type int, string given|b1213",
        ),
    );
}

/// Native callback helpers and fibers call the override selected by the bound object.
#[test]
fn test_first_class_method_callable_override_in_native_callbacks() {
    assert_runtime_class_output(
        r#"<?php
class A {
    public function c(int $a, int $b): int { return $a <=> $b; }
    public function m(int $x): int { return $x + 1; }
    public function k(int $x): bool { return $x > 1; }
    public function s(string $x): string { Fiber::suspend("sa"); return "a$x"; }
}
class B extends A {
    public function c(int $a, int $b): int { return $b <=> $a; }
    public function m(int $x): int { return $x * 10; }
    public function k(int $x): bool { return $x < 2; }
    public function s(string $x): string { Fiber::suspend("sb"); return "b$x"; }
}
function via(A $o): void {
    $a = [2, 3, 1];
    usort($a, $o->c(...));
    echo implode(",", $a), " ", implode(",", array_map($o->m(...), $a)), " ",
        implode(",", array_filter($a, $o->k(...))), " ";
    $fiber = new Fiber($o->s(...));
    echo $fiber->start("x");
    $fiber->resume();
    echo $fiber->getReturn(), "|";
}
via(new A());
via(new B());
"#,
        "1,2,3 2,3,4 2,3 saax|3,2,1 30,20,10 1 sbbx|",
    );
}

/// Abstract methods bind the concrete body, and private methods stay with their own class.
#[test]
fn test_first_class_method_callable_abstract_and_private_targets() {
    assert_runtime_class_output(
        r#"<?php
abstract class A {
    abstract public function m(string $s): string;
    private function p(): string { return "ap"; }
    protected function q(): string { return "aq"; }
    public function go(A $o): string {
        $m = $this->m(...);
        $p = $o->p(...);
        $q = $o->q(...);
        return $m("x") . $p() . $q();
    }
}
class B extends A {
    public function m(string $s): string { return "bm$s"; }
    public function p(): string { return "bp"; }
    protected function q(): string { return "bq"; }
}
class C extends A { public function m(string $s): string { return "cm$s"; } }
function via(A $o): string { $f = $o->m(...); return $f("y"); }
echo (new B())->go(new C()), "|", (new C())->go(new B()), "|", via(new B()), via(new C());
"#,
        "bmxapaq|cmxapbq|bmycmy",
    );
}

/// An invokable object converted to a callable runs its runtime class's `__invoke`.
#[test]
fn test_invokable_object_callable_runs_runtime_class_override() {
    assert_runtime_class_output(
        r#"<?php
class A { public function __invoke(int $r): string { return "a$r"; } }
class B extends A { public function __invoke(int $r): string { return "b$r"; } }
function via(A $o): string { $f = $o(...); return $o(1) . $f(2) . call_user_func($o, 3); }
echo via(new A()), "|", via(new B());
"#,
        "a1a2a3|b1b2b3",
    );
}

/// `$o::n()` and `call_user_func([$o, 'n'])` select the static method of the object's class.
#[test]
fn test_static_call_through_object_uses_runtime_class() {
    assert_runtime_class_output(
        r#"<?php
class S { public static function n(int $x = 4): string { return "s" . static::class . $x; } }
class T extends S { public static function n(int $x = 5): string { return "t" . static::class . $x; } }
class U extends T {}
class V extends S {}
class Only { public static function n(): string { return "only"; } }
function via(S $o): string { return $o::n() . $o::n(9) . call_user_func([$o, 'n']); }
function only(Only $o): string { return $o::n(); }
function make(int $i): S { return $i > 0 ? new U() : new S(); }
foreach ([new S(), new T(), new U(), new V()] as $o) { echo via($o), "|"; }
echo only(new Only()), "|", make(1)::n(2), make(0)::n();
"#,
        "sS4sS9sS4|tT5tT9tT5|tU5tU9tU5|sV4sV9sV4|only|tU2sS4",
    );
}

/// Static dispatch through an object does not depend on EIR optimization.
#[test]
fn test_static_call_through_object_uses_runtime_class_no_ir_opt() {
    without_ir_opt(test_static_call_through_object_uses_runtime_class);
}

/// Static calls through an object honor the calling scope for private and protected methods.
#[test]
fn test_static_call_through_object_scoped_visibility() {
    assert_runtime_class_output(
        r#"<?php
class S {
    private static function p(): string { return "Sp"; }
    protected static function q(): string { return "Sq" . static::class; }
    public function u(S $o): string { return $o::p() . $o::q(); }
}
class T extends S { protected static function q(): string { return "Tq" . static::class; } }
echo (new S())->u(new T()), "|", (new S())->u(new S());
"#,
        "SpTqT|SpSqS",
    );
}

/// Every supported target emits both override templates and both runtime class comparisons.
#[test]
fn test_receiver_class_callables_supported_target_assembly() {
    let dir = make_cli_test_dir("elephc_receiver_class_callables");
    let source = dir.join("main.php");
    fs::write(&source, r#"<?php
class A {
    public function n(int $r): string { return "a$r"; }
    public function w(int &$r): void { $r++; }
}
class B extends A {
    public function n(int $r): string { return "b$r"; }
    public function w(int &$r): void { $r += 2; }
}
class S { public static function n(): string { return "s"; } }
class T extends S { public static function n(): string { return "t"; } }
function bound(A $o): string { $f = $o->n(...); return $f(1); }
function written(A $o, int $r): int { $f = $o->w(...); $f($r); return $r; }
function mapped(A $o): array { return array_map($o->n(...), [1, 2]); }
function called(S $o): string { return $o::n(); }
echo bound(new B()), written(new B(), $argc), mapped(new B())[0], called(new T());
"#).unwrap();
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let output = elephc_cli_command(&dir)
            .args(["--ir-opt=off", "--emit-asm", "--emit", "staticlib", "--target", target])
            .arg(&source).output().unwrap();
        assert!(output.status.success(), "{target}: {}", String::from_utf8_lossy(&output.stderr));
        let assembly = fs::read_to_string(dir.join("main.s")).unwrap();
        assert!(assembly.contains("callable_override"),
            "{target}: the callable must compare the receiver's class");
        for symbol in [
            elephc::names::method_symbol("A", "n"),
            elephc::names::method_symbol("B", "n"),
            elephc::names::static_method_symbol("S", "n"),
            elephc::names::static_method_symbol("T", "n"),
        ] {
            let calls = assembly.lines().map(str::trim_start).filter(|line| {
                (line.starts_with("bl ") || line.starts_with("call ")) && line.contains(&symbol)
            }).count();
            assert!(calls > 0, "{target}: no emitted call reaches {symbol}");
        }
    }
}
