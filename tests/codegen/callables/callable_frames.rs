//! Purpose:
//! Integration tests for the scope of what the checker knows about callable locals. The facts are
//! keyed by variable name, and a parameter named like a caller's local used to inherit the
//! caller's callable: `$c(...)` in the callee resolved `$x->m(...)` where `$x` does not exist.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Expected values are real `php` output for the same fixtures.
//! - Names are shared between bodies on purpose; renaming a variable hollows the test.

use crate::support::*;

/// The reported program: `g`'s `$c` must not resolve to the caller's `$x->s`.
#[test]
fn test_function_parameter_named_like_caller_method_callable() {
    let out = compile_and_run(
        r#"<?php
class R {
    public function s(string &$s, int $n) { $s .= $n; }
}
function g(callable $c) {
    $s = "a";
    $c($s, 3);
    echo $s, "\n";
}
function f() {
    $x = new R;
    $c = $x->s(...);
    g($c);
}
f();
"#,
    );
    assert_eq!(out, "a3\n");
}

/// The reported variant, whose method also takes a `float &` and a trailing string.
#[test]
fn test_by_ref_float_and_string_parameters_through_shared_name() {
    let out = compile_and_run(
        r#"<?php
class R {
    public function s(string &$s, int $n, float &$f, string $t) { $s .= $n . $t; $f += 1.5; }
}
function g(callable $c) {
    $s = "a";
    $f = 1.0;
    $c($s, 3, $f, "z");
    echo $s, $f, "\n";
}
function f() {
    $x = new R;
    $c = $x->s(...);
    g($c);
}
f();
"#,
    );
    assert_eq!(out, "a3z2.5\n");
}

/// Instance and static method parameters are as isolated as function parameters.
#[test]
fn test_method_parameters_named_like_caller_method_callable() {
    let out = compile_and_run(
        r#"<?php
class R {
    public $k = 2;
    public function s(string &$s, int $n) { $s .= $n; }
    public function m(int $n): int { return $n * $this->k; }
    public function u($v) { return $v; }
}
class H {
    public function g(callable $c) { $s = "a"; $c($s, 3); echo $s, "\n"; }
    public static function h(callable $c) { echo $c(4), "\n"; }
}
function f() {
    $x = new R;
    $c = $x->s(...);
    (new H)->g($c);
    $c = $x->m(...);
    H::h($c);
    echo $c(5), "\n";
}
f();
"#,
    );
    assert_eq!(out, "a3\n8\n10\n");
    let out = compile_and_run(
        r#"<?php
class R {
    public $k = 2;
    public function s(string &$s, int $n) { $s .= $n; }
    public function m(int $n): int { return $n * $this->k; }
    public function u($v) { return $v; }
}
class T {
    public static function g(callable $c, int $x) { $s = "a"; $c($s, $x); return $s; }
    public function run() { $x = new R; $c = $x->s(...); return self::g($c, 8); }
}
echo (new T)->run(), "\n";
$x = new R;
$c = $x->s(...);
echo T::g($c, 1), "\n";
"#,
    );
    assert_eq!(out, "a8\na1\n");
}

/// A closure's own `callable $c` hides the enclosing local, which keeps its callable after.
#[test]
fn test_closure_parameters_named_like_caller_method_callable() {
    let out = compile_and_run(
        r#"<?php
class R {
    public $k = 2;
    public function s(string &$s, int $n) { $s .= $n; }
    public function m(int $n): int { return $n * $this->k; }
    public function u($v) { return $v; }
}
function f() {
    $x = new R;
    $c = $x->m(...);
    $g = function (callable $c) { return $c(3); };
    echo $g(fn($a) => "s" . $a), "|", $g($c), "|", $c(2), "\n";
}
f();
"#,
    );
    assert_eq!(out, "s3|6|4\n");
}

/// `use ($c)` and arrow captures keep the callable they copy, nested arrows included.
#[test]
fn test_closures_capture_a_method_callable_by_value() {
    let out = compile_and_run(
        r#"<?php
class R {
    public $k = 2;
    public function s(string &$s, int $n) { $s .= $n; }
    public function m(int $n): int { return $n * $this->k; }
    public function u($v) { return $v; }
}
function f() {
    $x = new R;
    $c = $x->m(...);
    $g = function () use ($c) { return $c(3); };
    echo $g(), "\n";
    $h = fn($n) => $c($n) + 1;
    echo $h(6), "\n";
}
f();
"#,
    );
    assert_eq!(out, "6\n13\n");
    let out = compile_and_run(
        r#"<?php
class R {
    public $k = 2;
    public function s(string &$s, int $n) { $s .= $n; }
    public function m(int $n): int { return $n * $this->k; }
    public function u($v) { return $v; }
}
function f() {
    $x = new R;
    $c = $x->u(...);
    $g = fn($x) => $c("v") . $x;
    $h = fn() => $c("w") . $c(3);
    echo $g(3), $h(), "\n";
    $n = fn($x) => fn($y) => $c($x) . $y;
    echo $n("p")("q"), "\n";
}
f();
"#,
    );
    assert_eq!(out, "v3w3\npq\n");
}

/// A captured `$x->m(...)` keeps its receiver when the closure has its own `$x`.
#[test]
fn test_closure_parameter_named_like_captured_callables_receiver() {
    let out = compile_and_run(
        r#"<?php
class R {
    public $k = 2;
    public function s(string &$s, int $n) { $s .= $n; }
    public function m(int $n): int { return $n * $this->k; }
    public function u($v) { return $v; }
}
function f() {
    $x = new R;
    $c = $x->m(...);
    $g = function (int $x) use ($c) { return $c($x); };
    echo $g(3), "\n";
}
f();
"#,
    );
    assert_eq!(out, "6\n");
    let out = compile_and_run(
        r#"<?php
class R {
    public $k = 2;
    public function s(string &$s, int $n) { $s .= $n; }
    public function m(int $n): int { return $n * $this->k; }
    public function u($v) { return $v; }
}
function f() {
    $x = new R;
    $c = $x->u(...);
    $g = function (int $x) use ($c) { return $c("v") . $x; };
    echo $g(3), "\n";
}
f();
"#,
    );
    assert_eq!(out, "v3\n");
    let out = compile_and_run(
        r#"<?php
class R {
    public $k = 2;
    public function s(string &$s, int $n) { $s .= $n; }
    public function m(int $n): int { return $n * $this->k; }
    public function u($v) { return $v; }
}
function f() {
    $x = new R;
    $c = $x->s(...);
    $g = function (int $x) use ($c) { $s = "q"; $c($s, $x); return $s; };
    echo $g(3), "\n";
}
f();
"#,
    );
    assert_eq!(out, "q3\n");
}

/// A by-reference capture calls the shared callable, and the enclosing local still works.
#[test]
fn test_closure_captures_a_method_callable_by_reference() {
    let out = compile_and_run(
        r#"<?php
class R {
    public $k = 2;
    public function s(string &$s, int $n) { $s .= $n; }
    public function m(int $n): int { return $n * $this->k; }
    public function u($v) { return $v; }
}
function f() {
    $x = new R;
    $c = $x->s(...);
    $g = function () use (&$c) { $s = "r"; $c($s, 1); return $s; };
    echo $g();
    $s = "t";
    $c($s, 2);
    echo $s, "\n";
    $h = function (callable $c, $x) { $t = "z"; $c($t, $x); return $t; };
    echo $h($c, 9), "\n";
}
f();
"#,
    );
    assert_eq!(out, "r1t2\nz9\n");
}

/// A callable the closure stores through `use (&$c)` types the enclosing local's next call.
#[test]
fn test_closure_rebinds_a_callable_captured_by_reference() {
    let out = compile_and_run(
        r#"<?php
function f() {
    $c = fn(int $a): int => $a * 3;
    $set = function () use (&$c) { $c = fn(int $a): string => "n" . $a; };
    $set();
    echo $c(5), "\n";
}
f();
"#,
    );
    assert_eq!(out, "n5\n");
    let out = compile_and_run(
        r#"<?php
function f() {
    $fact = function (int $n) use (&$fact) { return $n < 2 ? 1 : $n * $fact($n - 1); };
    echo $fact(5), "\n";
}
f();
"#,
    );
    assert_eq!(out, "120\n");
}

/// The leak ran outwards too: a callee's local `$c` retyped the caller's `$c`.
#[test]
fn test_callee_local_does_not_replace_the_callers_callable() {
    let out = compile_and_run(
        r#"<?php
function g() {
    $c = fn(int $a): int => $a + 1;
    return $c(1);
}
function f() {
    $c = fn(string $a): string => $a . "!";
    echo g(), "\n";
    echo $c("x"), strlen($c("yy")), "\n";
}
f();
"#,
    );
    assert_eq!(out, "2\nx!3\n");
    let out = compile_and_run(
        r#"<?php
$c = fn(string $a): string => $a . "!";
function g() {
    $c = function(int $a) { return $a + 1; };
    return $c(1);
}
echo g(), $c("x"), "\n";
$k = function () {
    $c = fn(int $z) => $z * 2;
    return $c(4);
};
echo $k(), $c("y"), $k() + 1, "\n";
"#,
    );
    assert_eq!(out, "2x!\n8y!9\n");
}

/// `return $i($n)` is typed from the closure's own local after its body was checked.
#[test]
fn test_closure_return_reads_the_callable_its_body_assigned() {
    let out = compile_and_run(
        r#"<?php
function f() {
    $h = function ($n) { $i = function($q) { return "v" . $q; }; return $i($n); };
    echo strlen($h(33)), $h(1), "\n";
    echo implode(",", array_map(function($n) { $i = fn($q) => "w" . $q; return $i($n); }, [1,2])), "\n";
}
f();
"#,
    );
    assert_eq!(out, "3v1\nw1,w2\n");
}

/// `global $c` aliases the top-level callable, method targets and rebinding included.
#[test]
fn test_global_callable_is_shared_between_bodies() {
    let out = compile_and_run(
        r#"<?php
$cb = fn(int $a): int => $a * 3;
function g() {
    global $cb;
    return $cb(2) + 1;
}
function s() {
    global $cb;
    $cb = fn(int $a): string => "n" . $a;
}
echo g(), "\n";
s();
echo $cb(5), "\n";
"#,
    );
    assert_eq!(out, "7\nn5\n");
    let out = compile_and_run(
        r#"<?php
class R {
    public $k = 2;
    public function s(string &$s, int $n) { $s .= $n; }
    public function m(int $n): int { return $n * $this->k; }
    public function u($v) { return $v; }
}
$x = new R;
$c = $x->m(...);
function g() {
    global $c;
    return $c(4);
}
class M {
    public function t() { global $c; return $c(5); }
}
$k = function () {
    global $c;
    return $c(6);
};
echo g(), (new M)->t(), $k(), $c(1), "\n";
"#,
    );
    assert_eq!(out, "810122\n");
}

/// A captured `[$x, 'm']` keeps its receiver when the closure has its own `$x`.
#[test]
fn test_captured_callable_array_with_shadowed_receiver() {
    let out = compile_and_run(
        r#"<?php
class R {
    public $k = 2;
    public function s(string &$s, int $n) { $s .= $n; }
    public function m(int $n): int { return $n * $this->k; }
    public function u($v) { return $v; }
}
function f() {
    $x = new R;
    $c = [$x, 'm'];
    $g = function () use ($c) { return $c(3); };
    echo $g(), "\n";
    $h = function (int $x) use ($c) { return $c($x); };
    echo $h(4), "\n";
    $i = function (callable $c) { return $c(1); };
    echo $i($c), "\n";
}
f();
"#,
    );
    assert_eq!(out, "6\n8\n2\n");
}

/// A callable parameter passed on through a closure capture reaches the method.
#[test]
fn test_callable_parameter_captured_by_a_closure() {
    let out = compile_and_run(
        r#"<?php
class R {
    public $k = 2;
    public function s(string &$s, int $n) { $s .= $n; }
    public function m(int $n): int { return $n * $this->k; }
    public function u($v) { return $v; }
}
function g(callable $c) {
    $k = function () use ($c) { return $c(7); };
    return $k();
}
function f() {
    $x = new R;
    $c = $x->m(...);
    echo g($c), "\n";
}
f();
"#,
    );
    assert_eq!(out, "14\n");
}

/// The parameter's declared shape does not matter for isolation.
#[test]
fn test_variadic_nullable_and_untyped_parameters_named_like_a_caller_callable() {
    let out = compile_and_run(
        r#"<?php
class R {
    public $k = 2;
    public function s(string &$s, int $n) { $s .= $n; }
    public function m(int $n): int { return $n * $this->k; }
    public function u($v) { return $v; }
}
function g(callable ...$c) {
    return $c[0](3);
}
function k(?callable $c = null) {
    return $c === null ? "none" : $c(9);
}
function n($c) {
    return $c(2);
}
function f() {
    $x = new R;
    $c = $x->m(...);
    echo g($c), k($c), k(), n($c), n(fn($a) => "k" . $a), "\n";
}
f();
"#,
    );
    assert_eq!(out, "618none4k2\n");
}

/// Recursion, loops and reassignment inside a callee leave each frame's `$c` alone.
#[test]
fn test_recursive_and_reassigned_callable_parameters() {
    let out = compile_and_run(
        r#"<?php
function rec(callable $c, int $n) {
    if ($n == 0) return $c($n);
    $d = $c;
    $c = fn(int $v) => $d($v) + 1;
    return rec($c, $n - 1);
}
function f() {
    $c = fn(int $z) => $z + 100;
    echo rec($c, 3), "\n";
    for ($i = 0; $i < 2; $i++) { echo h($c), $c($i), "\n"; }
}
function h(callable $c) {
    $t = 0;
    foreach ([1, 2] as $c2) { $t += $c($c2); }
    $c = fn(string $s) => "h" . $s;
    return $t . $c("a");
}
f();
"#,
    );
    assert_eq!(out, "103\n203ha100\n203ha101\n");
}
