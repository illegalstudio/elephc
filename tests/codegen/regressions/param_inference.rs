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

/// A recursive call passes both arrays and scalar leaves through the same boxed parameter.
#[test]
fn test_untyped_recursive_array_param_preserves_mixed_cells() {
    let out = compile_and_run(
        r#"<?php
function depth($a): int {
    if (!is_array($a)) { return 0; }
    $m = 0;
    foreach ($a as $v) { $m = max($m, depth($v)); }
    return $m + 1;
}
function run(int $n): void {
    $v0 = ['a' => ['a' => [$n], $n], $n];
    echo depth($v0);
}
run($argc);
"#,
    );
    assert_eq!(out, "3");
}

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

/// Scalar leaves retain their tags when recursive foreach reaches a different array layout.
#[test]
fn test_untyped_recursive_foreach_does_not_unbox_scalar_leaves_as_hashes() {
    let out = compile_and_run(
        r#"<?php
function flat($a): array {
    $out = [];
    foreach ($a as $v) {
        if (is_array($v)) { $out = array_merge($out, flat($v)); }
        else { $out[] = $v; }
    }
    return $out;
}
function run(int $n): void {
    $items = ['a' => ['a' => $n, 'b' => 2], 'b' => ['a' => 3, 'b' => 4]];
    echo json_encode(flat($items));
}
run($argc);
"#,
    );
    assert_eq!(out, "[1,2,3,4]");
}

/// Copies of boxed parameters keep the dynamic element layout across recursive dispatch.
#[test]
fn test_untyped_recursive_foreach_copies_and_callables() {
    let out = compile_and_run(
        r#"<?php
function flatCopy($a): array {
    $b = $a;
    $out = [];
    foreach ($b as $v) {
        if (is_array($v)) { $out = array_merge($out, flatCopy($v)); }
        else { $out[] = $v; }
    }
    return $out;
}
class Flat {
    public function walk($a): array {
        $out = [];
        foreach ($a as $v) {
            if (is_array($v)) { $out = array_merge($out, $this->walk($v)); }
            else { $out[] = $v; }
        }
        return $out;
    }
    public static function walkStatic($a): array {
        $out = [];
        foreach ($a as $v) {
            if (is_array($v)) { $out = array_merge($out, self::walkStatic($v)); }
            else { $out[] = $v; }
        }
        return $out;
    }
}
function depthViaName($a): int {
    if (!is_array($a)) { return 0; }
    $fn = 'depthViaName';
    $m = 0;
    foreach ($a as $v) { $m = max($m, $fn($v)); }
    return $m + 1;
}
function run(int $n): void {
    $items = ['a' => ['a' => $n, 'b' => 2], 'b' => ['a' => 3, 'b' => 4]];
    echo json_encode(flatCopy($items)), json_encode((new Flat())->walk($items));
    echo json_encode(Flat::walkStatic($items)), depthViaName(['a' => ['a' => [$n], $n], $n]);
}
run($argc);
"#,
    );
    assert_eq!(out, "[1,2,3,4][1,2,3,4][1,2,3,4]3");
}

/// A conditional copy can expose scalar leaves even when the first call passed nested hashes.
#[test]
fn test_untyped_recursive_foreach_conditional_copy() {
    let out = compile_and_run(
        r#"<?php
function flatten($a): array {
    if (is_array($a)) {
        $b = $a;
        $out = [];
        foreach ($b as $v) {
            if (is_array($v)) { $out = array_merge($out, flatten($v)); }
            else { $out[] = $v; }
        }
        return $out;
    }
    return [];
}
echo json_encode(flatten(['a' => ['a' => $argc, 'b' => 2], 'b' => ['a' => 3, 'b' => 4]]));
"#,
    );
    assert_eq!(out, "[1,2,3,4]");
}
