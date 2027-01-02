//! Purpose:
//! Regression tests for `$object->method(...)` on a receiver whose runtime class overrides the
//! method of its static class (issue #2466).
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Expected output is what the `php` interpreter prints for the same source.
//! - Direct calls, descriptor invocation and the array callback runtimes reach the method through
//!   different backend paths, so each has its own case.

use super::*;

/// A family where one override adds a parameter and another inherits it.
const FAMILY: &str = r#"<?php
class M {
    public function m(int $a = 0): string { return "m$a;"; }
    public function cmp($a, $b): int { return $a <=> $b; }
    public function big($a): bool { return $a > 1; }
    public function sum($a, $b): int { return $a + $b; }
}
class M2 extends M {
    public function m(int $a = 0, string $z = "z"): string { return "o$a$z;"; }
    public function cmp($a, $b): int { return $b <=> $a; }
    public function big($a): bool { return $a < 2; }
    public function sum($a, $b): int { return $a * 10 + $b; }
}
class M3 extends M2 {}
class M4 extends M3 { public function m(int $q = 7, string $z = "4"): string { return "f$q$z;"; } }
"#;

/// Compiles `body` after [`FAMILY`] and returns its output.
fn run_family(body: &str) -> String {
    compile_and_run(&format!("{FAMILY}{body}"))
}

/// Every way of invoking the callable runs the override, declared or inherited.
#[test]
fn test_overridden_method_callable_direct_and_user_func_calls() {
    let out = run_family(
        r#"function f(M $x) {
    $g = $x->m(...);
    echo $g(1), ($x->m(...))(2), call_user_func($x->m(...), 3), call_user_func_array($x->m(...), [4]);
    echo call_user_func($g, 5), call_user_func_array($g, [6]), 7 |> $g, "\n";
}
f(new M); f(new M2); f(new M3); f(new M4);"#,
    );
    assert_eq!(
        out,
        "m1;m2;m3;m4;m5;m6;m7;\no1z;o2z;o3z;o4z;o5z;o6z;o7z;\n\
         o1z;o2z;o3z;o4z;o5z;o6z;o7z;\nf14;f24;f34;f44;f54;f64;f74;\n"
    );
}

/// Sorting, mapping, filtering and reducing run the override, from a literal and from a local.
#[test]
fn test_overridden_method_callable_array_callbacks() {
    let out = run_family(
        r#"function f(M $x) {
    $a = [3, 1, 2]; usort($a, $x->cmp(...)); echo json_encode($a);
    $c = $x->cmp(...); $a = [3, 1, 2]; usort($a, $c); echo json_encode($a);
    echo implode(array_map($x->m(...), [1, 2])), json_encode(array_filter([1, 2, 3], $x->big(...)));
    $s = $x->sum(...); echo array_reduce([1, 2, 3], $s, 0), array_reduce([1, 2, 3], $x->sum(...), 0), "\n";
}
f(new M); f(new M2);"#,
    );
    assert_eq!(
        out,
        "[1,2,3][1,2,3]m1;m2;{\"1\":2,\"2\":3}66\n[3,2,1][3,2,1]o1z;o2z;[1]123123\n"
    );
}

/// The callable keeps its override when it escapes the creating function.
#[test]
fn test_overridden_method_callable_escapes() {
    let out = run_family(
        r#"function call(callable $f) { return $f(1); }
function ret(M $x): Closure { return $x->m(...); }
class Holder { public ?Closure $g = null; }
function f(M $x) {
    echo call($x->m(...)), ret($x)(2);
    $h = new Holder; $h->g = $x->m(...); echo ($h->g)(3);
    $list = [$x->m(...), 'k' => $x->m(...)]; echo $list[0](4), $list['k'](5);
    $fiber = new Fiber($x->m(...)); $fiber->start(6); echo $fiber->getReturn(), "\n";
}
f(new M); f(new M2); f(new M4);"#,
    );
    assert_eq!(out, "m1;m2;m3;m4;m5;m6;\no1z;o2z;o3z;o4z;o5z;o6z;\nf14;f24;f34;f44;f54;f64;\n");
}

/// By-reference parameters reach the override with the caller's own storage.
#[test]
fn test_overridden_method_callable_by_reference() {
    let out = compile_and_run(
        r#"<?php
class R {
    public function add(int &$n): void { $n = $n + 1; }
    public function push(array &$a) { $a[] = 1; }
}
class R2 extends R {
    public function add(int &$n): void { $n = $n + 10; }
    public function push(array &$a) { $a[] = 2; }
}
function f(R $x) {
    $a = [0]; $p = $x->push(...); $p($a); echo json_encode($a);
    $n = 1; $i = $x->add(...); $i($n); ($x->add(...))($n); echo $n, "\n";
}
f(new R); f(new R2);"#,
    );
    assert_eq!(out, "[0,1]3\n[0,2]21\n");
}

/// An abstract method binds the implementation, from outside and through `$this`.
#[test]
fn test_abstract_method_callable_binds_implementation() {
    let out = compile_and_run(
        r#"<?php
abstract class P {
    abstract public function m(int $r);
    abstract protected function h(string ...$p): string;
    public function own() { return $this->m(...); }
    public function named() { return ($this->h(...))("x", k: "y"); }
}
class A extends P {
    public function m(int $r) { return "a$r"; }
    protected function h(string ...$p): string { return json_encode($p); }
}
class B extends A {
    public function m(int $r) { return "b$r"; }
    protected function h(string ...$rest): string { return "B" . json_encode($rest); }
}
function f(P $x) {
    $g = $x->m(...);
    return $g(0) . implode(array_map($x->m(...), [1, 2])) . $x->own()(3) . $x->named() . "\n";
}
echo f(new A), f(new B);"#,
    );
    assert_eq!(out, "a0a1a2a3{\"0\":\"x\",\"k\":\"y\"}\nb0b1b2b3B{\"0\":\"x\",\"k\":\"y\"}\n");
}

/// The private method of the creating class wins over a subclass's method of the same name.
#[test]
fn test_private_method_callable_is_not_overridden() {
    let out = compile_and_run(
        r#"<?php
class S {
    private function m() { return "S"; }
    public function other(C $c) { $g = $c->m(...); return $g() . ($c->m(...))(); }
    public function own() { $g = $this->m(...); return $g(); }
}
class C extends S { public function m() { return "C"; } }
class D extends C { public function m() { return "D"; } }
function outside(C $c) { $g = $c->m(...); return $g(); }
echo (new S)->other(new C), (new S)->other(new D), (new D)->own(), outside(new C), outside(new D);"#,
    );
    assert_eq!(out, "SSSSSCD");
}

/// Stack-passed arguments, variadics and covariant returns survive the runtime selection.
#[test]
fn test_overridden_method_callable_abi_shapes() {
    let out = compile_and_run(
        r#"<?php
class N {
    public function add(int $a, int ...$r): int { return $a + array_sum($r); }
    public function wide(int $a, int $b, int $c, int $d, int $e, int $f, int $g, int $h, string $s): string { return "N$a$h$s"; }
    public function half(int $i): float { return $i / 2; }
    public function maybe(?int $x): ?string { return $x === null ? null : "n$x"; }
    public function self(): N { return $this; }
    public function name(): string { return "N"; }
}
class O extends N {
    public function add(int $a, int ...$r): int { return $a * 100 + count($r); }
    public function wide(int $a, int $b, int $c, int $d, int $e, int $f, int $g, int $h, string $s): string { return "O$h$a$s"; }
    public function half(int $i): float { return $i * 1.5; }
    public function maybe(?int $x): string { return "o" . json_encode($x); }
    public function self(): O { return new O; }
    public function name(): string { return "O"; }
}
function f(N $x) {
    $a = $x->add(...); echo $a(1, 2, 3), "|";
    $w = $x->wide(...); echo $w(1, 2, 3, 4, 5, 6, 7, 8, "s"), call_user_func($w, 1, 2, 3, 4, 5, 6, 7, 8, "t"), "|";
    $h = $x->half(...); echo $h(3) + 1, "|";
    $m = $x->maybe(...); echo json_encode($m(null)), $m(2), "|";
    $s = $x->self(...); echo $s()->name(), ($s()->name(...))(), "\n";
}
f(new N); f(new O);"#,
    );
    assert_eq!(out, "6|N18sN18t|2.5|nulln2|NN\n102|O81sO81t|5.5|\"onull\"o2|OO\n");
}

/// The selected descriptor owns its receiver exactly once, whichever class is selected.
#[test]
fn test_overridden_method_callable_receiver_ownership() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class A {
    public string $n;
    public function __construct(string $n) { $this->n = $n; }
    public function __destruct() { echo "~{$this->n}"; }
    public function m() { return "a" . $this->n; }
    private function p() { return "p"; }
    public function hidden() { $g = mk(1, "h")->p(...); echo $g(); unset($g); }
}
class B extends A {
    public function m() { return "b" . $this->n; }
    public function p() { return "wrong"; }
}
function mk(int $i, string $n): A { return $i ? new B($n) : new A($n); }
function t(int $i) {
    $g = mk($i, "1")->m(...); echo $g(); unset($g);
    echo "|", (mk($i, "2")->m(...))(), "|";
    if (mk($i, "3")->m(...)) { echo "T"; }
    for ($j = 0; $j < 2; $j++) { $q = mk($i, "l$j")->m(...); echo $q(); }
    unset($q); echo "\n";
}
t(0); t(1); (new A("o"))->hidden();"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        "a1~1|~2a2|~3Tal0~l0al1~l1\nb1~1|~2b2|~3Tbl0~l0bl1~l1\np~h~o"
    );
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// A bound private method keeps its own parameter names and defaults, not the subclass's.
#[test]
fn test_private_method_callable_keeps_its_own_signature() {
    let out = compile_and_run(
        r#"<?php
class S {
    private function m(int $x, string ...$r) { return "S$x" . json_encode($r); }
    private function n($x = 5) { return "Sn$x"; }
    protected function q(int $a) { return "Sq$a"; }
    public function f(C $c, S $s) {
        $g = $c->m(...); echo $g(x: 1), $g(2, "a"), ($c->m(...))(x: 3), call_user_func($c->m(...), 4), json_encode(array_map($c->m(...), [5]));
        $h = $c->n(...); echo $h(), $h(x: 6), ($c->n(...))(7); echo "\n";
        $g = $s->m(...); echo $g(x: 1), "\n";
    }
}
class C extends S {
    public function m(int $y, string ...$r) { return "C$y"; }
    public function n($z = "zz") { return "Cn$z"; }
    protected function q(int $b) { return "Cq$b"; }
}
(new S)->f(new C, new C);
$g = (new C)->m(...); echo $g(y: 9);
"#,
    );
    assert_eq!(
        out,
        r#"S1[]S2["a"]S3[]S4[]["S5[]"]Sn5Sn6Sn7
S1[]
C9"#
    );
}
