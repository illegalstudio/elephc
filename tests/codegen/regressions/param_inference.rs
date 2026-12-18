//! Purpose:
//! Regression tests for call-site parameter type inference of untyped parameters.
//! Ensures a parameter called with heterogeneous argument types is inferred as
//! `Mixed` (boxed), not collapsed to a single type that mis-tags scalar arguments.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - The bug surfaced via PDO `bindValue` with mixed `?`/`:name` placeholders: an
//!   int argument passed to a param that another call site passed a string to was
//!   coerced to a string, so `is_int` returned false and values were corrupted.

use crate::support::*;

/// A free function with an untyped parameter called with both string and int
/// arguments infers the parameter as `Mixed`, so `is_int` on the int argument is
/// true (the int is boxed, not coerced to string).
#[test]
fn test_untyped_param_heterogeneous_calls_infer_mixed() {
    let out = compile_and_run(
        r#"<?php
function tag($a) { return is_int($a) ? "I" : "N"; }
echo tag("x") . tag(1) . tag(2.5) . tag(7);
"#,
    );
    assert_eq!(out, "NINI");
}

/// The same inference applies to instance-method parameters: params called with
/// both int and string are `Mixed`, so `is_int` and the round-tripped argument
/// values are correct regardless of call order.
#[test]
fn test_untyped_method_param_heterogeneous_calls_infer_mixed() {
    let out = compile_and_run(
        r#"<?php
class Box {
    public function put($a, $b, int $c) {
        return (is_int($a) ? "I" : "N") . $a . ":" . $b . ":" . $c;
    }
}
$o = new Box();
echo $o->put(1, "x", 5) . "|" . $o->put("y", 2, 6);
"#,
    );
    assert_eq!(out, "I1:x:5|Ny:2:6");
}

/// A parameter that is genuinely homogeneous (only int call sites) stays a
/// concrete int and is not over-widened to `Mixed`.
#[test]
fn test_untyped_param_homogeneous_int_stays_int() {
    let out = compile_and_run(
        r#"<?php
function only_int($a) { return is_int($a) ? "I" : "N"; }
echo only_int(1) . only_int(2) . only_int(3);
"#,
    );
    assert_eq!(out, "III");
}

/// An integer argument passed to a declared `float` parameter is converted with int→float
/// (`IToF`) before the call, not reinterpreted as a raw 64-bit bit-pattern. A single int argument
/// to a single float parameter previously produced garbage (the int bits read as a double).
#[test]
fn test_int_arg_to_float_param_single() {
    let out = compile_and_run(
        r#"<?php
function f(float $g): float { return $g; }
echo f(2), "|", f(7);
"#,
    );
    assert_eq!(out, "2|7");
}

/// When a float parameter receiving an int argument sits next to another float argument, the
/// int→float conversion must target the correct slot. Without the conversion the unconverted
/// argument slot was overwritten by the neighbouring float argument, so both parameters read the
/// same value regardless of argument order.
#[test]
fn test_int_arg_to_float_param_beside_float_arg() {
    let out = compile_and_run(
        r#"<?php
function f(float $g, float $h): string { return $g . "," . $h; }
echo f(90.5, 2), "|", f(2, 90.5);
"#,
    );
    assert_eq!(out, "90.5,2|2,90.5");
}

/// An untyped variadic whose argument is a call that always throws collects `mixed`, so the
/// call compiles and the exception reaches the catch while the arguments are evaluated (#2838).
/// The `D("1")` built before the throwing argument is released by the unwind.
#[test]
fn test_untyped_variadic_with_never_returning_argument_throws_at_the_call() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class D { public function __construct(public string $n) {} public function __destruct() { echo "d{$this->n}\n"; } }
function boom() { throw new Exception("boom"); }
function take(...$rest) { echo "body\n"; }
function take2(...$rest) { echo "body\n"; }
try { take(boom()); } catch (Exception $e) { echo "caught\n"; }
try { take2(new D("1"), boom()); } catch (Exception $e) { echo "caught\n"; }
echo "end\n";
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "caught\nd1\ncaught\nend\n", "stderr={}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A `null` argument to an untyped variadic is collected as PHP null, first or after an int.
#[test]
fn test_untyped_variadic_collects_null_arguments() {
    let out = compile_and_run(
        r#"<?php
function first(...$rest) { var_dump($rest); }
function later(...$rest) { var_dump($rest); }
first(null);
later(1, null);
"#,
    );
    assert_eq!(
        out,
        "array(1) {\n  [0]=>\n  NULL\n}\narray(2) {\n  [0]=>\n  int(1)\n  [1]=>\n  NULL\n}\n"
    );
}

/// An untyped variadic joins the argument types of every collected argument and every call,
/// so a string or float argument after an int is not stored in an `array<int>` slot.
#[test]
fn test_untyped_variadic_heterogeneous_arguments_infer_mixed() {
    let out = compile_and_run(
        r#"<?php
function same(...$rest) { echo implode(",", $rest), "|"; }
function show(...$rest) { foreach ($rest as $v) { echo gettype($v), ":", $v, ";"; } echo "|"; }
same(1, 2);
same(3);
show(1, "a");
show(2.5);
"#,
    );
    assert_eq!(out, "1,2|3|integer:1;string:a;|double:2.5;|");
}
