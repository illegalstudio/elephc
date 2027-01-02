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

/// Verifies an interface-typed callable takes the implementation's own defaults, reference
/// parameters and renamed variadic, including one whose parent does not implement the interface.
#[test]
fn test_interface_method_callable_uses_implementation_signature() {
    let out = compile_and_run(
        r#"<?php
interface I { function s(int $by = 1): string; function r(int &$x, int $n = 1): void; function v(string ...$x): string; }
class A implements I { function s(int $by = 2): string { return "A$by"; } function r(int &$x, int $n = 3): void { $x += $n; } function v(string ...$x): string { return "A" . json_encode($x); } }
class B extends A { function s(int $by = 5, string $t = "t"): string { return "B$by$t"; } function r(int &$x, int $n = 7): void { $x += $n; } }
class Base { function s(int $by = 8): string { return "Base$by"; } }
class D extends Base implements I { function r(int &$x, int $n = 100): void { $x += $n; } function v(string ...$z): string { return "D" . json_encode($z); } }
function f(I $i): string { $c = $i->s(...); $r = $i->r(...); $v = $i->v(...); $x = 0; $r($x); $r($x, 1); $r(x: $x);
  return $c() . $c(9) . $x . $v("a", k: "b") . ($i->s(...))(4) . call_user_func($i->s(...), 6) . implode(",", array_map($i->s(...), [1, 2])); }
foreach ([new A, new B, new D] as $o) echo f($o), "|";
"#,
    );
    assert_eq!(out, r#"A2A97A{"0":"a","k":"b"}A4A6A1,A2|B5tB9t15A{"0":"a","k":"b"}B4tB6tB1t,B2t|Base8Base9201D{"0":"a","k":"b"}Base4Base6Base1,Base2|"#);
}

/// Verifies native callback helpers accept both callable forms of an interface-typed receiver.
#[test]
fn test_interface_method_callable_in_array_callbacks() {
    let out = compile_and_run(
        r#"<?php interface C { function c(int $a, int $b): int; function w(int $v): void; } class U implements C { function c(int $a, int $b): int { return $a <=> $b; } function w(int $v): void { echo $v, ";"; } } class V implements C { function c(int $a, int $b): int { return $b <=> $a; } function w(int $v): void { echo -$v, ";"; } }
function f(C $x) { $a = [2, 3, 1]; usort($a, $x->c(...)); echo implode(",", $a); $b = [2, 3, 1]; usort($b, [$x, 'c']); echo implode(",", $b); array_walk($a, $x->w(...)); array_walk($a, [$x, 'w']); } f(new U); f(new V);
"#,
    );
    assert_eq!(out, r#"1,2,31,2,31;2;3;1;2;3;3,2,13,2,1-3;-2;-1;-3;-2;-1;"#);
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

/// By-reference parameters of the selected override write to the caller's variables.
#[test]
fn test_method_callable_override_writes_references() {
    let out = compile_and_run(
        r#"<?php
class R {
 public function a(array &$a) { $a[] = "r"; }
 public function n(?int &$n) { $n = 5; }
 public function s(string &$s) { $s .= "r"; }
 public function u(&$u) { $u = "ru"; }
 public function m(mixed &$m) { $m = [1]; }
 public function f(float &$f) { $f += 1.5; }
 public function k(int $x, array &$a) { $a["k"] = $x; }
}
class R2 extends R {
 public function a(array &$a) { $a["z"] = 2.5; }
 public function s(string &$s) { $s .= "2"; }
 public function u(&$u) { $u = 7; }
 public function m(mixed &$m) { $m = null; }
 public function f(float &$f) { $f += 2.5; }
 public function k(int $x, array &$a) { $a["kk"] = $x; }
}
function f(R $x) {
 $a=[0]; $c=$x->a(...); $c($a); $c($a); echo json_encode($a);
 $s="s"; $c=$x->s(...); $c($s); ($x->s(...))($s); echo $s;
 $u=1; $c=$x->u(...); $c($u); echo json_encode($u);
 $m="q"; $c=$x->m(...); $c($m); echo json_encode($m);
 $g=1.0; $c=$x->f(...); $c($g); ($x->f(...))($g); echo $g;
 $b=[1]; $c=$x->k(...); $c(3, a: $b); echo json_encode($b);
 $d=[1]; ($x->k(...))(a: $d, x: 4); echo json_encode($d), count($d);
 $e=["p"=>1]; $c=$x->a(...); $c($e); foreach ($e as $kk=>$v) echo $kk,$v; echo "\n";
}
f(new R); f(new R2);"#,
    );
    assert_eq!(
        out,
        r#"[0,"r","r"]srr"ru"[1]4{"0":1,"k":3}{"0":1,"k":4}2p10r
{"0":0,"z":2.5}s227null6{"0":1,"kk":3}{"0":1,"kk":4}2p1z2.5
"#
    );
}

/// A reference is passed as an address, so float and string references do not shift later arguments.
#[test]
fn test_method_callable_reference_arguments_keep_their_registers() {
    let out = compile_and_run(
        r#"<?php
class R {
    public function s(string &$s, int $n, float &$f, string $t) { $s .= $t . $n; $f += $n; }
    public static function z(string &$s, int $n, float &$f, string $t) { $s .= "z" . $t . $n; $f += $n; }
}
class R2 extends R {
    public function s(string &$s, int $n, float &$f, string $t) { $s .= "!" . $t . $n; $f -= $n; }
}
function call(callable $c) { $s = "a"; $f = 1.5; $c($s, 3, $f, "t"); echo $s, $f, "|"; }
function f(R $x) {
    $s = "a"; $f = 1.5; $m = $x->s(...);
    $m($s, 3, $f, "t"); ($x->s(...))($s, 4, $f, "u"); echo $s, $f, "|";
    call($x->s(...));
}
f(new R); f(new R2); call(R::z(...)); call([new R2, "s"]); call("R::z");"#,
    );
    assert_eq!(
        out,
        r#"at3u48.5|at34.5|a!t3!u4-5.5|a!t3-1.5|azt34.5|a!t3-1.5|azt34.5|"#
    );
}

/// Nullable integer and array locals get the storage the parameter needs, overridden or not.
#[test]
fn test_method_callable_prepares_reference_locals() {
    let out = compile_and_run(
        r#"<?php
class R { public function n(?int &$n) { $n = 5; } public function p(array &$a) { $a[] = 1; } }
class R2 extends R { public function n(?int &$n) { $n = null; } }
function f(R $x) {
    $n = 1; $c = $x->n(...); $c($n); echo json_encode($n);
    $a = [0]; ($x->p(...))($a); echo json_encode($a);
}
f(new R); f(new R2);"#,
    );
    assert_eq!(
        out,
        r#"5[0,1]null[0,1]"#
    );
}
