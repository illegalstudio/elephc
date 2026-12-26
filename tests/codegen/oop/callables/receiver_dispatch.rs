//! Purpose:
//! Regression tests for bound method callables (`$x->m(...)`) that must run the method of the
//! receiver's runtime class rather than the one its static type names.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every fixture reaches the receiver through a wider static type than its runtime class.
//! - Expected strings are the output of the PHP interpreter for the same source.

use super::*;

/// Verifies a callable created from a parent-typed receiver runs the child's override, both
/// when called through a variable and when called immediately.
#[test]
fn test_method_callable_runs_override_of_parent_typed_receiver() {
    let out = compile_and_run(
        r#"<?php
class M { function m(int $r) { return "m"; } }
class M2 extends M { function m(int $r) { return "m2"; } }
class M3 extends M2 {}
function f(M $x) { $g = $x->m(...); return $g(1); }
function direct(M $x) { return ($x->m(...))(1); }
echo f(new M), f(new M2), f(new M3), "|", direct(new M), direct(new M2), direct(new M3);
"#,
    );
    assert_eq!(out, "mm2m2|mm2m2");
}

/// Verifies interface-typed receivers select the implementing class, through an inherited
/// interface and a body inherited from a parent.
#[test]
fn test_method_callable_dispatches_through_interface_receiver() {
    let out = compile_and_run(
        r#"<?php
interface Named { function name(int $n): string; }
interface Titled extends Named {}
class A implements Named { function name(int $n): string { return "a$n"; } }
class B extends A implements Titled {}
class C implements Titled { function name(int $n, string $suffix = "!"): string { return "c$n$suffix"; } }
function f(Named $x) { $g = $x->name(...); return $g(1); }
function mapped(Named $x) { return implode(",", array_map($x->name(...), [1, 2])); }
foreach ([new A, new B, new C] as $o) { echo f($o), " ", mapped($o), "|"; }
"#,
    );
    assert_eq!(out, "a1 a1,a2|a1 a1,a2|c1! c1!,c2!|");
}

/// Verifies an abstract parent's method, which has no body of its own, resolves to the
/// concrete child, from outside the class and from the parent's own `$this`.
#[test]
fn test_method_callable_dispatches_through_abstract_parent() {
    let out = compile_and_run(
        r#"<?php
abstract class Shape {
    abstract public function area(int $k): int;
    abstract protected function label(): string;
    public function describe(): string { $l = $this->label(...); $a = $this->area(...); return $l() . $a(2); }
}
class Square extends Shape {
    public function area(int $k): int { return 4 * $k; }
    protected function label(): string { return "sq"; }
}
class Circle extends Shape {
    public function area(int $k): int { return 3 * $k; }
    protected function label(): string { return "ci"; }
}
function f(Shape $s) { $g = $s->area(...); return $g(1); }
foreach ([new Square, new Circle] as $s) {
    echo f($s), " ", $s->describe(), " ", implode(",", array_map($s->area(...), [1, 2])), "|";
}
"#,
    );
    assert_eq!(out, "4 sq8 4,8|3 ci6 3,6|");
}

/// Verifies same-named private methods in a parent and a child each resolve in their own
/// declaring scope, even when the child redeclares the name as public.
#[test]
fn test_method_callable_keeps_private_method_of_calling_scope() {
    let out = compile_and_run(
        r#"<?php
class P {
    private function id(): string { return "parent"; }
    public function fromParent(): string { $f = $this->id(...); return $f(); }
    public static function of(P $p): string { $f = $p->id(...); return $f(); }
}
class PrivateChild extends P {
    private function id(): string { return "child"; }
    public function fromChild(): string { $f = $this->id(...); return $f(); }
}
class PublicChild extends P { public function id(): string { return "public"; } }
class PublicGrandchild extends PublicChild { public function id(): string { return "grand"; } }
function outside(PublicChild $c): string { $f = $c->id(...); return $f(); }
$c = new PrivateChild;
echo (new P)->fromParent(), " ", $c->fromParent(), " ", $c->fromChild(), " ", P::of($c), "|";
echo (new PublicChild)->fromParent(), " ", P::of(new PublicGrandchild), " ";
echo outside(new PublicChild), " ", outside(new PublicGrandchild);
"#,
    );
    assert_eq!(out, "parent parent child parent|parent parent public grand");
}

/// Verifies every array callback builtin runs the override for `$x->m(...)`, whether written
/// inline or stored first, and that `[$x, 'm']` agrees with it.
#[test]
fn test_method_callable_override_in_array_callbacks() {
    let out = compile_and_run(
        r#"<?php
class S {
    function twice(int $v): int { return $v; }
    function cmp($a, $b): int { return $a <=> $b; }
    function keep(int $v): bool { return $v > 1; }
    function add(int $c, int $i): int { return $c + $i; }
    function show(int $v): void { echo "s$v "; }
}
class R extends S {
    function twice(int $v): int { return $v * 2; }
    function cmp($a, $b): int { return $b <=> $a; }
    function keep(int $v): bool { return $v < 2; }
    function add(int $c, int $i): int { return $c + $i * 10; }
    function show(int $v, int $k = 9): void { echo "r$k=$v "; }
}
function run(S $s) {
    $twice = $s->twice(...);
    echo implode(",", array_map($s->twice(...), [1, 2, 3])), " ", implode(",", array_map($twice, [1, 2])), " ";
    echo implode(",", array_map([$s, 'twice'], [1, 2])), "|";
    $cmp = $s->cmp(...);
    $a = [2, 3, 1]; usort($a, $s->cmp(...)); echo implode(",", $a), " ";
    $a = [2, 3, 1]; usort($a, $cmp); echo implode(",", $a), " ";
    $a = [2, 3, 1]; usort($a, [$s, 'cmp']); echo implode(",", $a), "|";
    echo implode(",", array_filter([1, 2, 3], $s->keep(...))), " ", array_reduce([1, 2], $s->add(...), 0), "|";
    $a = [5, 6]; array_walk($a, $s->show(...)); array_walk($a, [$s, 'show']);
    echo "\n";
}
run(new S);
run(new R);
"#,
    );
    assert_eq!(
        out,
        "1,2,3 1,2 1,2|1,2,3 1,2,3 1,2,3|2,3 3|s5 s6 s5 s6 \n\
         2,4,6 2,4 2,4|3,2,1 3,2,1 3,2,1|1 30|r0=5 r1=6 r0=5 r1=6 \n"
    );
}

/// Verifies `call_user_func()` and `call_user_func_array()` run the override and hand back its
/// result when the override returns another type than the parent's inferred one.
#[test]
fn test_method_callable_override_through_call_user_func() {
    let out = compile_and_run(
        r#"<?php
class M { function i(int $a) { return $a; } }
class M2 extends M { function i(int $a, $z = "z") { return "x$a$z"; } }
function f(M $x) {
    $g = $x->i(...);
    echo $g(1), " ", call_user_func($x->i(...), 2), " ", call_user_func_array($x->i(...), [3]), " ";
    echo call_user_func_array($g, ['a' => 4]), " ", implode(",", array_map($x->i(...), [5, 6])), "|";
}
f(new M);
f(new M2);
"#,
    );
    assert_eq!(out, "1 2 3 4 5,6|x1z x2z x3z x4z x5z,x6z|");
}

/// Verifies the override's own defaults, extra optional parameters, variadic tail, renamed
/// parameters, and by-reference parameter apply to the call.
#[test]
fn test_method_callable_uses_override_signature() {
    let out = compile_and_run(
        r#"<?php
class M {
    function v(int $r, ...$x) { return "m" . count($x); }
    function d($a, $b = 2) { return "$a-$b"; }
    function ref(int &$a) { $a++; }
}
class M2 extends M {
    function v(int $r, ...$x) { return "n" . implode(".", $x); }
    function d($a, $b = 5, $c = 7) { return "$a-$b-$c"; }
    function ref(int &$a) { $a += 10; }
}
function f(M $x) {
    $v = $x->v(...); $d = $x->d(...); $r = $x->ref(...);
    $n = 1; $r($n);
    echo $v(1, 2, 3), " ", $d(1), " ", $d(b: 1, a: 9), " ", $n, "|";
}
f(new M);
f(new M2);
"#,
    );
    assert_eq!(out, "m2 1-2 9-1 2|n2.3 1-5-7 9-1-7 11|");
}

/// Verifies the target is chosen when the callable is created: reassigning the variable the
/// receiver came from changes neither the bound object nor its method.
#[test]
fn test_method_callable_target_is_fixed_at_creation() {
    let out = compile_and_run(
        r#"<?php
class S { function __construct(public int $n = 1) {} function add(int $i): int { return $this->n + $i; } }
class R extends S { function add(int $i): int { return $this->n * 100 + $i; } }
function here(S $s) { $f = $s->add(...); $s = new S(7); return $f(1); }
function escaped(S $s): Closure { $f = $s->add(...); $s = new S(7); return $f; }
function loop(S $a, S $b) { foreach ([$a, $b] as $o) { $f = $o->add(...); echo $f(1), " "; } }
$l = escaped(new R(3));
echo here(new R(2)), " ", $l(1), " ";
loop(new S(4), new R(5));
"#,
    );
    assert_eq!(out, "201 301 5 501 ");
}

/// Verifies a runtime-selected callable owns exactly one reference to its receiver: the heap is
/// clean and the destructor runs once the callable is gone, not earlier.
#[test]
fn test_method_callable_override_releases_receiver() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class S { function cmp($a, $b): int { return $a <=> $b; } function __destruct() { echo "~"; } }
class R extends S { function cmp($a, $b): int { return $b <=> $a; } }
function make(S $s): Closure { return $s->cmp(...); }
function sorted(S $s) {
    $a = [2, 3, 1];
    usort($a, $s->cmp(...));
    $b = [2, 3, 1];
    usort($b, [$s, 'cmp']);
    return implode(",", $a) . implode(",", $b);
}
for ($i = 0; $i < 3; $i++) {
    $f = make(new R);
    echo $f(1, 2);
    unset($f);
    echo sorted(new R), "\n";
}
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "1~~3,2,13,2,1\n1~~3,2,13,2,1\n1~~3,2,13,2,1\n");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// Verifies one variadic method runs both as an interface-typed callable that receives named
/// extras and through ordinary interface and parent calls, which keep the declared container.
#[test]
fn test_method_callable_variadic_shares_method_with_interface_calls() {
    let out = compile_and_run(
        r#"<?php
interface I { function v(int $a, int ...$x): string; }
class A implements I { function v(int $a, int ...$x): string { return "a$a" . json_encode($x); } }
class B implements I { function v(int $a, int ...$x): string { $s = "b$a"; foreach ($x as $k => $n) { $s .= ",$k=$n"; } return $s; } }
class C extends A { function v(int $a, int ...$x): string { return "c" . count($x) . parent::v($a, ...$x); } }
function plain(I $i) { return $i->v(1, 2, 3); }
function named(I $i) { $f = $i->v(...); return $f(1, k: 5); }
function call(I $i) { $f = $i->v(...); return $f(1, 2, 3) . " " . call_user_func_array($i->v(...), [4, 5]); }
function parent_typed(A $a) { return $a->v(7, 8) . " " . ($a->v(...))(7, 8); }
foreach ([new A, new B, new C] as $o) { echo plain($o), " ", call($o), "\n"; }
echo parent_typed(new A), " ", parent_typed(new C), " ", named(new A), " ", named(new B), "\n";
"#,
    );
    assert_eq!(
        out,
        r#"a1[2,3] a1[2,3] a4[5]
b1,0=2,1=3 b1,0=2,1=3 b4,0=5
c2a1[2,3] c2a1[2,3] c1a4[5]
a7[8] a7[8] c1a7[8] c1a7[8] a1{"k":5} b1,k=5
"#
    );
}
