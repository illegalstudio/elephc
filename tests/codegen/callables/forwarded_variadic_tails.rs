//! Purpose:
//! Regression tests for forwarding a named variadic tail (`g(...$xs)`), unpacking an `array` of
//! unknown keys into a variadic, and reading such a collector with array builtins.
//!
//! Called from:
//! - `cargo test --test codegen_tests_core` through Rust's test harness.
//!
//! Key details:
//! - The collector's `array<mixed>` storage may hold a hash. A body that may receive one reads it
//!   as PHP's exact `array`; reading it as an indexed list crashed or printed raw words.
//! - Keys and values are built from `$argc`, so no static expansion hides the run-time binding.
//! - Every fixture that ends normally runs under heap debug and must not leak.

use crate::support::*;

/// Runs `source` under heap debug and asserts its output and a clean leak report.
fn assert_clean(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stderr: {}", out.stderr);
    assert_eq!(out.stdout, expected);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "stderr: {}", out.stderr);
}

/// A named tail keeps its keys through functions, recursion, untyped collectors and a prefix.
#[test]
fn test_forwarded_variadic_tail_keeps_names_through_functions() {
    assert_clean(
        r#"<?php
function g(string ...$q) { echo json_encode($q), "\n"; }
function u(...$q) { echo count($q), $q["x"] ?? "-", json_encode($q), "\n"; }
function f(string ...$r) { g(...$r); g("z", ...$r); g("z", ...$r, w: "e"); u(...$r); }
function r(int $n, int ...$q) { if ($n > 0) { r($n - 1, ...$q); return; } echo json_encode($q), "\n"; }
function m(string $s) { f("p", x: $s . "1"); f("a", "b"); r(2, 5, k: strlen($s)); }
m("ab" . $argc);
"#,
        "{\"0\":\"p\",\"x\":\"ab11\"}\n{\"0\":\"z\",\"1\":\"p\",\"x\":\"ab11\"}\n\
         {\"0\":\"z\",\"1\":\"p\",\"x\":\"ab11\",\"w\":\"e\"}\n2ab11{\"0\":\"p\",\"x\":\"ab11\"}\n\
         [\"a\",\"b\"]\n[\"z\",\"a\",\"b\"]\n{\"0\":\"z\",\"1\":\"a\",\"2\":\"b\",\"w\":\"e\"}\n\
         2-[\"a\",\"b\"]\n{\"0\":5,\"k\":3}\n",
    );
}

/// The same through interface dispatch, an override calling its parent, a trait and `new static`.
#[test]
fn test_forwarded_variadic_tail_keeps_names_through_methods() {
    assert_clean(
        r#"<?php
interface A { public function g(string ...$q); }
class B implements A { public function g(string ...$q) { echo "B", json_encode($q), "\n"; } }
class C extends B { public function g(string ...$q) { echo "C"; parent::g(...$q); } }
trait T { public function t(string ...$r) { $this->u(...$r); } }
class U { use T; private function u(string ...$r) { echo implode("|", $r), count($r), "\n"; } }
class P {
    public $v;
    public function __construct(string ...$r) { $this->v = $r; }
    public static function mk(string ...$r) { return new static(...$r); }
}
class Q extends P {}
function f(A $a, string ...$r) { $a->g(...$r); $a->g("t", "u"); }
function m(string $s) {
    f(new B, "p", x: $s); f(new C, "p", x: $s); (new U)->t("a", y: $s);
    echo json_encode(P::mk("p", x: $s)->v), json_encode(Q::mk(k: $s)->v), "\n";
}
m("ab" . $argc);
"#,
        "B{\"0\":\"p\",\"x\":\"ab1\"}\nB[\"t\",\"u\"]\nCB{\"0\":\"p\",\"x\":\"ab1\"}\n\
         CB[\"t\",\"u\"]\na|ab12\n{\"0\":\"p\",\"x\":\"ab1\"}{\"k\":\"ab1\"}\n",
    );
}

/// Forwarding into fixed and optional parameters binds a name to the parameter it matches.
#[test]
fn test_forwarded_variadic_tail_binds_matching_parameters() {
    assert_clean(
        r#"<?php
function g(string $a, string $x = "d") { echo "$a|$x\n"; }
function h(string $s = "d", string ...$q) { echo $s, func_num_args(), json_encode($q), "\n"; }
function f(string ...$r) { g(...$r); h(...$r); }
function k(array $r) { h(...$r); }
function m(string $s) { f("p", x: $s . "1"); f($s); k([]); k(["s" => "S", "t" => $s]); k(["a", "b", "x" => $s]); }
m("ab" . $argc);
"#,
        "p|ab11\np1{\"x\":\"ab11\"}\nab1|d\nab11[]\nd0[]\nS1{\"t\":\"ab1\"}\na2{\"0\":\"b\",\"x\":\"ab1\"}\n",
    );
}

/// Array builtins read a named tail as the hash it is, and leave the caller's array alone.
#[test]
fn test_named_variadic_tail_through_array_builtins() {
    assert_clean(
        r#"<?php
function f(string ...$r) {
    echo json_encode(array_slice($r, 1)), json_encode(array_reverse($r)), "\n";
    echo json_encode(array_map(fn($v) => $v . "!", $r)), json_encode(["z", ...$r]), "\n";
    echo json_encode(array_merge($r, ["k" => "v"])), json_encode(array_filter($r, fn($v) => $v !== "p")), "\n";
    $t = $r; ksort($t); sort($t); echo json_encode($t), array_shift($r), count($r), array_pop($r), "\n";
}
function m(string $s) { f("p", x: $s . "1"); f("b", "a"); }
m("ab" . $argc);
"#,
        "{\"x\":\"ab11\"}{\"x\":\"ab11\",\"0\":\"p\"}\n{\"0\":\"p!\",\"x\":\"ab11!\"}{\"0\":\"z\",\"1\":\"p\",\"x\":\"ab11\"}\n\
         {\"0\":\"p\",\"x\":\"ab11\",\"k\":\"v\"}{\"x\":\"ab11\"}\n[\"ab11\",\"p\"]p1ab11\n\
         [\"a\"][\"a\",\"b\"]\n[\"b!\",\"a!\"][\"z\",\"b\",\"a\"]\n\
         {\"0\":\"b\",\"1\":\"a\",\"k\":\"v\"}[\"b\",\"a\"]\n[\"a\",\"b\"]b1a\n",
    );
}

/// An `array` parameter unpacked into a typed variadic converts and checks each element.
#[test]
fn test_unpacked_array_parameter_binds_declared_variadic_elements() {
    assert_clean(
        r#"<?php
class I { public function __construct(public string $n) {} }
function g(int ...$q) { var_dump($q); echo array_sum($q), "\n"; }
function o(I ...$q) { foreach ($q as $k => $i) echo $k, $i->n, "\n"; }
function f(array $r) { try { g(...$r); } catch (\TypeError $e) { echo get_class($e), "\n"; } }
function h(array $r) { try { o(...$r); } catch (\TypeError $e) { echo get_class($e), "\n"; } }
f(["5", "x" => 7.0 + $argc]); f([1, "zz" . $argc]);
h([new I("a" . $argc), "k" => new I("b")]); h([new I("c"), "s" . $argc]);
"#,
        "array(2) {\n  [0]=>\n  int(5)\n  [\"x\"]=>\n  int(8)\n}\n13\nTypeError\n0a1\nkb\nTypeError\n",
    );
}

/// Closures, first-class callables and generators forward a named tail as well.
#[test]
fn test_forwarded_variadic_tail_through_callables_and_generators() {
    assert_clean(
        r#"<?php
function g(string ...$q) { return json_encode(array_reverse($q)) . "\n"; }
function y(string ...$q) { foreach ($q as $k => $v) yield $k => $v; }
function f(string ...$r) {
    $h = g(...); $c = fn(string ...$z) => g(...$z);
    echo $h(...$r), $c(...$r), $h("1", w: $r[0]), call_user_func_array("g", $r);
    foreach (y(...$r) as $k => $v) echo "$k=$v,";
}
function m(string $s) { f("p", x: $s); }
m("ab" . $argc);
"#,
        "{\"x\":\"ab1\",\"0\":\"p\"}\n{\"x\":\"ab1\",\"0\":\"p\"}\n{\"w\":\"p\",\"0\":\"1\"}\n\
         {\"x\":\"ab1\",\"0\":\"p\"}\n0=p,x=ab1,",
    );
}

/// A repeated name and a positional value after a name raise PHP's `Error`.
#[test]
fn test_unpacked_variadic_names_raise_php_errors() {
    let out = compile_and_run(
        r#"<?php
function g(string $a, string ...$q) { echo $a, json_encode($q), "\n"; }
function f(array $r, array $s) {
    foreach ([0, 1, 2] as $i) {
        try {
            if ($i === 0) g("q", ...$r); elseif ($i === 1) g("w", ...$s, ...$s); else g(...$s, ...["a" => "v"]);
        } catch (\Error $e) { echo $e->getMessage(), "\n"; }
    }
}
f(["a" => "1" . $argc], ["x" => "p"]);
"#,
    );
    assert_eq!(
        out,
        "Named parameter $a overwrites previous argument\n\
         Named parameter $x overwrites previous argument\nv{\"x\":\"p\"}\n",
    );
}

/// Unpacking an `array` that turns out to be a list still suits a body using list builtins.
#[test]
fn test_unpacked_array_keeps_accepting_list_only_builtins() {
    let out = compile_and_run(
        r#"<?php
function g(...$q) { sort($q); echo implode(",", $q), array_sum($q), max($q), "\n"; }
function f(array $r) { g(...$r); }
f([3, 1, $argc]);
"#,
    );
    assert_eq!(out, "1,1,353\n");
}

/// An interface call keeps the names, and the argument count its implementation reads, when it
/// can select an enum with a hidden count slot, another enum or a class.
#[test]
fn test_unpacked_variadic_names_through_interface_with_enum_implementations() {
    let out = compile_and_run(
        r#"<?php
interface U { public function f(int $x = 1, int ...$rest): string; }
enum X implements U { case A; public function f(int $x = 1, int ...$rest): string { return func_num_args() . ':' . $x . json_encode($rest); } }
enum Y implements U { case B; public function f(int $x = 1, int ...$rest): string { return 'Y' . json_encode(array_reverse($rest)); } }
class Z implements U { public function f(int $x = 1, int ...$rest): string { return 'Z' . $x . json_encode($rest); } }
function invoke(U $u, array $a): string { return $u->f(...$a); }
function all(U $u, int $n): void { echo invoke($u, []), invoke($u, [1, 2, 'e' => $n]), $u->f(3, k: $n), "\n"; }
all(X::A, $argc); all(Y::B, $argc); all(new Z, $argc);
"#,
    );
    assert_eq!(
        out,
        "0:1[]2:1{\"0\":2,\"e\":1}1:3{\"k\":1}\nY[]Y{\"e\":1,\"0\":2}Y{\"k\":1}\n\
         Z1[]Z1{\"0\":2,\"e\":1}Z3{\"k\":1}\n",
    );
}
