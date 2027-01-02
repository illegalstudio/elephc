//! Purpose:
//! Regression coverage for `range()` with a `$step` that is only known to be numeric at
//! runtime (mixed, string, or float) — issue #3138.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - PHP coerces `$step` with its `int|float` rules: integral numeric strings and ints yield
//!   int elements, floats and other numeric strings yield float elements, and a float step
//!   makes EVERY element a float. The three `ValueError` guards and the non-numeric-string
//!   `TypeError` run inside `__rt_range_mixed` in php-src's order.

use crate::support::*;

/// Verifies a runtime-typed (mixed / float / string) `range()` step keeps its fraction and
/// produces the same element types and error wording as PHP 8.5.
#[test]
fn test_range_dynamic_step_keeps_fraction_and_php_guards() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function s(int $n): mixed { return $n > 0 ? 0.5 : 1; }
echo json_encode(range(0, 2, s(1))), "\n";
var_dump(range(0, 2, s(1)));
echo json_encode(range(2, 0, 0.5)), "\n";
$x = 0.5;
echo json_encode(range(0, 2, $x)), "\n";
var_dump(range(0, 2, "2"));
echo json_encode(range(0, 2, "0.5")), "\n";
var_dump(range(0, 0, 5));
var_dump(range(0, 2, s(0)));
function z(int $n): mixed { return [0.0, -0.5, 3, "abc"][$n]; }
foreach ([0, 1, 2, 3] as $i) {
  try { range(0, 2, z($i)); echo "case$i: no throw\n"; } catch (Throwable $e) { echo "case$i: ", get_class($e), ": ", $e->getMessage(), "\n"; }
}
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        r#"[0,0.5,1,1.5,2]
array(5) {
  [0]=>
  float(0)
  [1]=>
  float(0.5)
  [2]=>
  float(1)
  [3]=>
  float(1.5)
  [4]=>
  float(2)
}
[2,1.5,1,0.5,0]
[0,0.5,1,1.5,2]
array(2) {
  [0]=>
  int(0)
  [1]=>
  int(2)
}
[0,0.5,1,1.5,2]
array(1) {
  [0]=>
  int(0)
}
array(3) {
  [0]=>
  int(0)
  [1]=>
  int(1)
  [2]=>
  int(2)
}
case0: ValueError: range(): Argument #3 ($step) cannot be 0
case1: ValueError: range(): Argument #3 ($step) must be greater than 0 for increasing ranges
case2: ValueError: range(): Argument #3 ($step) must be less than the range spanned by argument #1 ($start) and argument #2 ($end)
case3: TypeError: range(): Argument #3 ($step) must be of type int|float, string given
"#
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies an oversized `range()` with a runtime-typed `$step` raises the same catchable,
/// interpolated `ValueError` as the int-step path instead of a fatal (#3138).
#[test]
fn test_range_dynamic_step_oversized_throws_catchable_value_error() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function f(mixed $s): void {
    try { range(1, 3000000000, $s); echo "no throw\n"; } catch (ValueError $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
}
f(1);
f("2");
try { range(3000000000, 1, 1.5); echo "no throw\n"; } catch (ValueError $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
function g(mixed $s): void {
    try { range(PHP_INT_MIN, PHP_INT_MAX, $s); echo "no throw\n"; } catch (ValueError $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
}
g(2);
$f = 1.5;
try { range(0, 2000000000, $f); echo "no throw\n"; } catch (ValueError $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
echo "after\n";
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        r#"ValueError: The supplied range exceeds the maximum array size by 1926258176 elements: start=1, end=3000000000, step=1. Calculated size: 2999999999. Maximum size: 1073741824.
ValueError: The supplied range exceeds the maximum array size by 426258176 elements: start=1, end=3000000000, step=2. Calculated size: 1499999999. Maximum size: 1073741824.
ValueError: The supplied range exceeds the maximum array size by 926258176.3 elements: start=1.0, end=3000000000.0, step=1.5. Max size: 1073741824
ValueError: The supplied range exceeds the maximum array size by 9223372035781033984 elements: start=-9223372036854775808, end=9223372036854775807, step=2. Calculated size: 9223372036854775807. Maximum size: 1073741824.
ValueError: The supplied range exceeds the maximum array size by 259591510.3 elements: start=0.0, end=2000000000.0, step=1.5. Max size: 1073741824
after
"#
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies an uncaught oversized `range()` with a runtime-typed `$step` terminates with the
/// PHP-shaped uncaught diagnostic naming `ValueError` and carrying the interpolated interval.
#[test]
fn test_range_dynamic_step_oversized_uncaught_is_fatal() {
    let err = compile_and_run_expect_failure(
        "<?php function f(mixed $s): void { range(0, 1073741823, $s); } f(1);",
    );
    assert!(
        err.contains("Uncaught ValueError: The supplied range exceeds the maximum array size by 0 elements: start=0, end=1073741823, step=1. Calculated size: 1073741823. Maximum size: 1073741824."),
        "{}",
        err
    );
}

/// Verifies an integral float `$step` (`2.0`, `"2.0"`) counts as an integer step, both for the
/// element type and for the oversized-range wording, while a fractional one stays a float step
/// even when its magnitude is so small that the excess overflows to infinity.
#[test]
fn test_range_integral_float_step_is_an_integer_step() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function r(int $a, int $b, mixed $s): void {
    try { var_dump(range($a, $b, $s)); } catch (ValueError $e) { echo $e->getMessage(), "\n"; }
}
r(0, 2, 2.0);
r(2, 0, -2.0);
r(0, 2, "2.0");
r(0, 1, 0.75);
r(1, 3000000000, 2.0);
r(3000000000, 1, -1.5);
r(0, 2, 1e-320);
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        r#"array(2) {
  [0]=>
  int(0)
  [1]=>
  int(2)
}
array(2) {
  [0]=>
  int(2)
  [1]=>
  int(0)
}
array(2) {
  [0]=>
  int(0)
  [1]=>
  int(2)
}
array(2) {
  [0]=>
  float(0)
  [1]=>
  float(0.75)
}
The supplied range exceeds the maximum array size by 426258176 elements: start=1, end=3000000000, step=2. Calculated size: 1499999999. Maximum size: 1073741824.
The supplied range exceeds the maximum array size by 926258176.3 elements: start=1.0, end=3000000000.0, step=1.5. Max size: 1073741824
The supplied range exceeds the maximum array size by inf elements: start=0.0, end=2.0, step=0.0. Max size: 1073741824
"#
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies the runtime-typed path reads the span as unsigned: the widest interval with a huge
/// step holds three elements in PHP, so it must not be reported as oversized.
#[test]
fn test_range_dynamic_step_widest_interval_is_unsigned() {
    let out = compile_and_run(
        r#"<?php
function r(mixed $s): void { echo implode(",", range(PHP_INT_MIN, PHP_INT_MAX, $s)), "\n"; }
r(PHP_INT_MAX);
"#,
    );
    assert_eq!(out, "-9223372036854775808,-1,9223372036854775806\n");
}

/// Verifies a non-finite `$step` raises PHP's dedicated `ValueError` before every other guard:
/// the negative-step, single-element, and oversized checks never get to see it. The sign of an
/// infinity is not reported, and an overflowing numeric string counts as infinite.
#[test]
fn test_range_non_finite_step_throws_php_value_error() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function r(int $a, int $b, mixed $s): void {
    try { range($a, $b, $s); echo "no throw\n"; } catch (ValueError $e) { echo $e->getMessage(), "\n"; }
}
r(0, 2, NAN);
r(5, 5, NAN);
r(1, 3000000000, NAN);
r(0, 2, INF);
r(5, 5, INF);
r(0, 2, -INF);
r(2, 0, -INF);
r(0, 2, "1e999");
$f = NAN;
try { range(0, 2, $f); echo "no throw\n"; } catch (ValueError $e) { echo $e->getMessage(), "\n"; }
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    let nan = "range(): Argument #3 ($step) must be a finite number, NAN provided\n";
    let inf = "range(): Argument #3 ($step) must be a finite number, INF provided\n";
    assert_eq!(out.stdout, nan.repeat(3) + &inf.repeat(5) + nan);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
