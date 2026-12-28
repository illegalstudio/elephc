//! Purpose:
//! Regression tests for named arguments collected by a declared variadic (`string ...$xs`).
//!
//! Called from:
//! - `cargo test --test codegen_tests_core` through Rust's test harness.
//!
//! Key details:
//! - The caller passes a named tail as a hash. A callee compiled for `array<string>` read it as
//!   an indexed block and crashed, or silently returned wrong elements for `int ...$xs`.
//! - The calls sit inside function bodies: a body is checked once, while a top-level call is
//!   checked again after the signature exists and never showed the function-side bug.
//! - Each fixture runs under heap debug, so a mistyped collector cleanup fails as a leak.

use crate::support::*;

/// Runs `source` under heap debug and asserts its output and a clean leak report.
fn assert_clean(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stderr: {}", out.stderr);
    assert_eq!(out.stdout, expected);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "stderr: {}", out.stderr);
}

/// `func_num_args()` snapshots the collector on entry, so it walks the named tail in a method.
#[test]
fn test_named_variadic_tail_with_func_num_args_in_method() {
    assert_clean(
        r#"<?php
class P { public function f(int $a, string ...$r) { return "P" . func_num_args() . json_encode($r); } }
function v(P $p, string $s) { return $p->f(7, x: $s . "1"); }
$x = "ab" . $argc; echo v(new P, $x), "\n";
"#,
        "P1{\"x\":\"ab11\"}\n",
    );
}

/// The same call through a plain function called from another function's body.
#[test]
fn test_named_variadic_tail_with_func_num_args_in_function() {
    assert_clean(
        r#"<?php
function f(int $a, string ...$r) { return "P" . func_num_args() . json_encode($r); }
function v(string $s) { return f(7, x: $s . "1"); }
$x = "ab" . $argc; echo v($x), "\n";
"#,
        "P1{\"x\":\"ab11\"}\n",
    );
}

/// An optional parameter adds the hidden actual-count slot, which no tail argument may bind.
#[test]
fn test_named_variadic_tail_beside_hidden_argument_count() {
    assert_clean(
        r#"<?php
function f(int $a = 1, string ...$r) { return func_num_args() . json_encode(func_get_args()) . json_encode($r) . "\n"; }
class P { public function f(int $a = 1, string ...$r) { return func_num_args() . json_encode($r) . "\n"; } }
function v(P $p, string $s) {
    echo f(5, x: $s), f(5, $s, y: $s), f(), f(x: $s, a: 3), f(5, ...[$s, $s]);
    echo $p->f(5, x: $s), $p->f(5, $s, y: $s);
}
v(new P, "q" . $argc);
"#,
        "1[5]{\"x\":\"q1\"}\n2[5,\"q1\"]{\"0\":\"q1\",\"y\":\"q1\"}\n0[][]\n1[3]{\"x\":\"q1\"}\n3[5,\"q1\",\"q1\"][\"q1\",\"q1\"]\n1{\"x\":\"q1\"}\n2{\"0\":\"q1\",\"y\":\"q1\"}\n",
    );
}

/// The introspection call only exposed the bug: an ordinary read of the collector hit it too.
#[test]
fn test_named_variadic_tail_reads_in_function_body() {
    assert_clean(
        r#"<?php
function s(string ...$r) { foreach ($r as $k => $v) echo $k, "=", $v, ";"; echo "\n"; }
function i(int ...$r) { foreach ($r as $k => $v) echo $k, "=", $v + 1, ";"; echo "\n"; }
function c(string ...$r) { return count($r) . ($r["x"] ?? "-") . "\n"; }
function v(string $s, int $n, array $a) { echo c($s, x: $s); s($s, x: $s . "!"); s($s); s(...$a); i(x: $n); i($n); }
v("a" . $argc, $argc, ["k" => "b" . $argc, "j" => "c"]);
"#,
        "2a1\n0=a1;x=a1!;\n0=a1;\nk=b1;j=c;\nx=2;\n0=2;\n",
    );
}

/// A widened method, its overrides, and interface implementations share one collector storage,
/// whichever receiver type dispatches the call.
#[test]
fn test_named_variadic_tail_through_method_dispatch() {
    assert_clean(
        r#"<?php
function show(string $l, array $r) { echo $l; foreach ($r as $k => $v) echo $k, "=", $v, ";"; echo "\n"; }
interface I { public function f(string ...$r); }
class P implements I { public function f(string ...$r) { show("P", $r); foreach ($r as $k => $v) echo $k, $v, "\n"; } }
class C extends P { public function f(string ...$r) { foreach ($r as $k => $v) echo "C", $k, $v, "\n"; } }
class D extends P { }
function byParent(P $p, string $s) { $p->f(x: $s); $p->f($s); }
function byInterface(I $i, string $s) { $i->f(y: $s); }
byParent(new P, "a" . $argc); byParent(new C, "b" . $argc); byParent(new D, "d" . $argc);
byInterface(new C, "e" . $argc);
"#,
        "Px=a1;\nxa1\nP0=a1;\n0a1\nCxb1\nC0b1\nPx=d1;\nxd1\nP0=d1;\n0d1\nCye1\n",
    );
}

/// A keyed call on a child leaves the parent's positional callers, which dispatch to it, intact.
#[test]
fn test_named_variadic_tail_on_override_keeps_parent_positional_calls() {
    assert_clean(
        r#"<?php
class P { public function f(string ...$r) { foreach ($r as $k => $v) echo "P", $k, $v, ";"; } }
class C extends P { public function f(string ...$r) { foreach ($r as $k => $v) echo "C", $k, $v, ";"; } }
function g(P $p, string $s) { $p->f($s); }
function h(C $c, string $s) { $c->f(x: $s); }
g(new P, "a" . $argc); g(new C, "b" . $argc); h(new C, "c" . $argc);
"#,
        "P0a1;C0b1;Cxc1;",
    );
}

/// Interface-only dispatch widens an implementation inherited from a class outside the interface.
#[test]
fn test_named_variadic_tail_through_inherited_interface_implementation() {
    assert_clean(
        r#"<?php
interface I { public function f(string ...$r); }
class B { public function f(string ...$r) { foreach ($r as $k => $v) echo $k, $v, ";"; } }
class C extends B implements I { }
function g(I $i, string $s) { $i->f(x: $s); }
g(new C, "a" . $argc); (new B)->f("z" . $argc);
"#,
        "xa1;0z1;",
    );
}

/// Constructors and static methods, including `parent::`, `self::` and `static::` calls.
#[test]
fn test_named_variadic_tail_in_constructors_and_static_methods() {
    assert_clean(
        r#"<?php
class P {
    public function __construct(string ...$r) { foreach ($r as $k => $v) echo "p", $k, $v, ";"; }
    public static function f(string ...$r) { foreach ($r as $k => $v) echo "P", $k, $v, ";"; }
    public static function g(string $s) { static::f(x: $s); self::f($s, y: $s); }
}
class C extends P {
    public function __construct(string $s) { parent::__construct(x: $s); parent::__construct($s); }
    public static function f(string ...$r) { foreach ($r as $k => $v) echo "C", $k, $v, ";"; }
}
function v(string $s) { new P(z: $s); new C($s); P::g($s); C::g($s); }
v("a" . $argc);
"#,
        "pza1;pxa1;p0a1;Pxa1;P0a1;Pya1;Cxa1;P0a1;Pya1;",
    );
}

/// Refcounted elements stay owned by exactly one collector on both tail shapes.
#[test]
fn test_named_variadic_tail_with_object_elements() {
    assert_clean(
        r#"<?php
class O { public function __construct(public int $i) {} public function __destruct() { echo "d", $this->i, ";"; } }
function f(O ...$r) { foreach ($r as $k => $v) echo $k, $v->i, ";"; }
function v(int $n) { f(x: new O($n)); f(new O($n + 1)); }
v($argc);
"#,
        "x1;d1;02;d2;",
    );
}
