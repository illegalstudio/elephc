//! Purpose:
//! Regression tests for functions and methods without a return type whose result can be a `null`
//! that the inferred type leaves out: `… ?? null` over an object or array, and an emptied
//! `array_pop()` / `array_shift()`.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Loops are bounded by a counter, so a missed `null` fails the comparison instead of hanging.
//! - Every fixture asserts a clean heap summary.
//! - Expected output was captured from PHP 8.3.

use crate::support::*;

/// A class with a nullable link, and `n()`, which prints `n` for null and `o` for anything else.
const PRELUDE: &str = r#"
class Foo {
    public ?Foo $next = null;
    public function __construct(public int $v = 3) {}
    public function v(): int { return $this->v; }
}
function n(mixed $x): string { return $x === null ? "n" : "o"; }
"#;

/// Runs `body` after [`PRELUDE`] with heap debugging and asserts its stdout and a leak-free exit.
fn assert_clean_output(body: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(&format!("<?php{PRELUDE}{body}"));
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, expected);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Every null check sees the `null` of an object result, directly and through a local.
#[test]
fn test_hidden_null_object_return_checks() {
    assert_clean_output(
        r#"
function g(Foo $f) { return $f->next ?? null; }
$w = new Foo; $w->next = new Foo(8);
foreach ([new Foo, $w] as $f) {
    $x = g($f);
    echo g($f) === null ? "n" : "o", null !== g($f) ? "o" : "n", $x === null ? "n" : "o",
        is_null($x) ? "n" : "o", isset($x) ? "o" : "n", empty($x) ? "n" : "o",
        $x == null ? "n" : "o", $x ? "o" : "n", is_object($x) ? "o" : "n",
        $x instanceof Foo ? "o" : "n", gettype($x), json_encode($x), $x?->v ?? "d",
        match (true) { $x === null => "m", default => "k" }, n($x), "|";
}
var_dump(g(new Foo));
echo g($w)->v + 1, g($w)->v();
"#,
        "nnnnnnnnnnNULLnulldmn|ooooooooooobject{\"next\":null,\"v\":8}8ko|NULL\n98",
    );
}

/// The same checks over packed and associative arrays, including `===` between two arrays.
#[test]
fn test_hidden_null_array_return_checks() {
    assert_clean_output(
        r#"
function p(int $q) { $s = ["b" => [3, 1, 2]]; $k = $q > 0 ? "z" : "b"; return $s[$k] ?? null; }
function h(int $q) { $s = ["b" => ["x" => 2]]; $k = $q > 0 ? "z" : "b"; return $s[$k] ?? null; }
function c($x, bool $same, bool $empty): void {
    echo n($x), $same ? "s" : "d", $empty ? "e" : "f", "|";
}
foreach ([1, 0] as $q) {
    $x = p($q); $y = h($q);
    echo p($q) === null ? "n" : "o", $x !== null ? "o" : "n", isset($x) ? "o" : "n",
        is_array($x) ? "o" : "n", is_iterable($x) ? "o" : "n", is_countable($x) ? "o" : "n",
        gettype($x), json_encode($x), $y === null ? "n" : "o", isset($y) ? "o" : "n",
        is_array($y) ? "o" : "n", gettype($y), json_encode($y), json_encode([$y, 1]);
    c($x, $x === p($q), $x === []);
}
echo p(1) === p(0) ? "s" : "d", "[" . p(1) . "]", count(p(1) ?? [7]);
"#,
        "nnnnnnNULLnullnnnNULLnull[null,1]nsf|ooooooarray[3,1,2]oooarray{\"x\":2}[{\"x\":2},1]osf|d[]1",
    );
}

/// An emptied `array_pop()` / `array_shift()` keeps its `null` for every element type.
#[test]
fn test_hidden_null_stack_returns() {
    assert_clean_output(
        r#"
function i(array &$s) { return array_pop($s); }
function s(int $k) { $s = ["", "ab"]; while ($k-- > 0) { array_shift($s); } $x = array_shift($s); return $x; }
function f(int $k) { $s = [1.5]; if ($k > 0) { array_pop($s); } return array_pop($s); }
function b(int $k) { $s = [false]; if ($k > 0) { array_pop($s); } return array_pop($s); }
function a(int $k) { $s = [[4], [5]]; while ($k-- > 0) { array_pop($s); } return array_pop($s); }
function o(int $k) { $s = [new Foo(6)]; if ($k > 0) { array_pop($s); } return array_pop($s); }
$l = [3, 0, 1]; $t = 0; $n = 0;
while (($x = i($l)) !== null && $n < 9) { $n++; $t += $x; }
echo $n, $t, n(i($l));
var_dump(s(0), s(1), s(2), f(0), f(1), b(0), b(1));
echo a(0)[0], a(1)[0], a(2) === null ? "n" : "o", o(0)->v(), o(1) === null ? "n" : "o";
function t(int $v) { return $v; }
$l = [4, 5];
echo t(i($l)) + 1, str_repeat("x", i($l)), strlen(s(1));
"#,
        "34nstring(0) \"\"\nstring(2) \"ab\"\nNULL\nfloat(1.5)\nNULL\nbool(false)\nNULL\n54n6n6xxxx2",
    );
}

/// The `null` survives forwarding, containers, properties, closures and callable strings.
#[test]
fn test_hidden_null_returns_are_forwarded() {
    assert_clean_output(
        r#"
function g(Foo $f) { return $f->next ?? null; }
function fw(Foo $f, int $d) { if ($d > 0) { return fw($f, $d - 1); } $x = g($f); return $x; }
function pop(int $k) { $s = [7]; if ($k > 0) { array_pop($s); } return array_pop($s); }
function tern(int $k) { return $k > 5 ? 1 : pop($k); }
function ap(callable $c, Foo $f) { $r = $c($f); return $r === null ? "n" : "o"; }
function cb(callable $c, int $k) { $r = $c($k); return $r === null ? "n" : "o"; }
class H { public $p; public ?Foo $q = null; public mixed $r = 1; }
$f = new Foo;
echo n(fw($f, 2)), n(tern(1)), tern(0), ap("g", $f), ap(g(...), $f), cb("pop", 1), cb("pop", 0);
$h = new H; $h->p = g($f); $h->q = g($f); $h->r = pop(1);
echo n($h->p), $h->q === null ? "n" : "o", n($h->r);
$l = [g($f), $f]; $l[] = g($f); $m = ["k" => g($f)];
foreach ($l as $x) { echo $x === null ? "n" : "o"; }
echo $l[0] === null ? "n" : "o", $m["k"] === null ? "n" : "o";
$c = fn() => g($f); echo $c() === null ? "n" : "o";
foreach (array_map("pop", [1, 0]) as $x) { echo n($x); }
"#,
        "nn7nnnonnnnonnnnno",
    );
}

/// Methods, static methods, inherited methods, traits and abstract declarations behave alike.
#[test]
fn test_hidden_null_method_returns() {
    assert_clean_output(
        r#"
trait T { public function tr(Foo $f) { return $f->next ?? null; } }
abstract class A {
    use T;
    abstract public function go(int $k);
    public function run(int $k) { return $this->go($k); }
    public static function st(int $k) { $s = ["b"]; if ($k > 0) { array_pop($s); } return array_pop($s); }
}
class B extends A { public function go(int $k) { $s = [2]; if ($k > 0) { array_pop($s); } return array_pop($s); } }
class C extends B {}
function r(A $a, int $k) { return $a->go($k); }
foreach ([new B, new C] as $x) {
    echo $x->tr(new Foo) === null ? "n" : "o", $x->go(1) === null ? "n" : "o", $x->go(0),
        $x->run(1) === null ? "n" : "o", $x->run(0), r($x, 1) === null ? "n" : "o", r($x, 0),
        $x::st(1) === null ? "n" : "o", $x::st(0), "|";
}
"#,
        "nn2n2n2nb|nn2n2n2nb|",
    );
}

/// Array results stay raw arrays, so in-place writes, sorts and typed parameters keep working.
#[test]
fn test_hidden_null_array_return_stays_usable() {
    assert_clean_output(
        r#"
function g() { $s = ["b" => [3, 1, 2]]; return $s["b"] ?? null; }
function o() { $s = ["b" => new Foo]; return $s["b"] ?? null; }
function ta(array $a): array { return $a; }
function fo(): Foo { return o(); }
$a = g(); unset($a[1]); echo count($a);
$b = g(); sort($b); $b[] = 9; echo max($b), array_pop($b), max($b);
$c = g(); array_splice($c, 0, 1); echo implode(",", $c);
echo count(array_merge(g(), [1])), count(ta(g())), json_encode(array_diff(g(), [1]));
$x = o(); $x->v++; unset($x->next); echo $x->v, isset($x->next) ? "s" : "u", fo()->v;
"#,
        "29931,243{\"0\":3,\"2\":2}4u3",
    );
}
