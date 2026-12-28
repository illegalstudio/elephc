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

/// A recursive walk over a nested literal passes each `mixed` element as it is. The recursive
/// call unboxed it to the array type the outer call had given the untyped parameter, so an `int`
/// element was walked as an array pointer (difffuzz seed 9, case 188).
#[test]
fn test_recursive_untyped_param_receives_nested_literal_elements() {
    let out = compile_and_run(
        r#"<?php
function depth($a): int {
    if (!is_array($a)) { return 0; }
    $m = 0;
    foreach ($a as $v) { $m = max($m, depth($v)); }
    return $m + 1;
}
$n = $argc;
$v0 = ['a' => [['a' => [($n + 1), ($n + 1)], ['a' => $n, ($n + 1)]], ['a' => ($n + 1), 'b' => $n], ($n + 1)], ['a' => [$n]]];
echo depth($v0), "\n";
"#,
    );
    assert_eq!(out, "4\n");
}

/// The first outer call fixes the checker's type for the parameter (a list here), and a
/// recursive call through a variable function name must not coerce to it either.
#[test]
fn test_recursive_untyped_param_through_callable_string() {
    let out = compile_and_run(
        r#"<?php
function depth($a): int {
    if (!is_array($a)) { return 0; }
    $m = 0;
    $f = 'depth';
    foreach ($a as $v) { $m = max($m, $f($v)); }
    return $m + 1;
}
echo depth([[$argc]]), "\n";
"#,
    );
    assert_eq!(out, "2\n");
}

/// Mutually recursive functions with untyped parameters forward `mixed` elements unconverted.
#[test]
fn test_mutually_recursive_untyped_params_receive_mixed_elements() {
    let out = compile_and_run(
        r#"<?php
function even($a): int {
    if (!is_array($a)) { return 0; }
    $m = 0;
    foreach ($a as $v) { $m = max($m, odd($v)); }
    return $m + 1;
}
function odd($a): int {
    if (!is_array($a)) { return 0; }
    $m = 0;
    foreach ($a as $v) { $m = max($m, even($v)); }
    return $m + 1;
}
echo even([[$argc], ['k' => [$argc, 'x']]]), "\n";
"#,
    );
    assert_eq!(out, "3\n");
}

/// An untyped parameter first called with a string keeps the runtime type of what a recursive
/// call passes; the call cast every element to `string`.
#[test]
fn test_recursive_untyped_param_keeps_scalar_types_after_string_call() {
    let out = compile_and_run(
        r#"<?php
function kind($s, $walk) {
    echo gettype($s), ";";
    if ($walk) {
        foreach ([1, 2.5, "z", null, true, [3]] as $v) { kind($v, false); }
    }
}
kind("x" . $argc, true);
"#,
    );
    assert_eq!(out, "string;integer;double;string;NULL;boolean;array;");
}

/// The leaves a recursive call collects keep their types in the outer call's result. The
/// parameter was typed by the outer call alone, so the returned array was inferred to hold
/// hashes and the caller read scalars as arrays (difffuzz seed 9, case 118).
#[test]
fn test_recursive_untyped_param_types_the_returned_leaves() {
    let out = compile_and_run(
        r#"<?php
function flat($a): array {
    $o = [];
    foreach ($a as $v) {
        if (is_array($v)) { $o = array_merge($o, flat($v)); } else { $o[] = $v; }
    }
    return $o;
}
$n = $argc;
$v = ['a' => ['a' => ['a' => ($n + 1), [$n, 's']], 'b' => ['a' => [42, 'b' => 's', 0]]], 'b' => ['a' => $n, [[$n, 's']]]];
echo json_encode(flat($v)), "\n";
"#,
    );
    assert_eq!(out, "[2,1,\"s\",42,\"s\",0,1,1,\"s\"]\n");
}

/// A value passed only by the recursive call comes back with its own type, and a parameter
/// first bound to a closure accepts another kind of value from the recursive call.
#[test]
fn test_recursive_untyped_param_joins_types_only_the_recursive_call_passes() {
    let out = compile_and_run(
        r#"<?php
function same($s, $again) { if ($again) { return same(5, false); } return $s; }
var_dump(same("x" . $argc, true), same("x" . $argc, false));
function apply($f, $again) {
    if (is_string($f)) { return "name:" . $f; }
    if ($again) { return apply("strlen", false); }
    return $f("abc");
}
var_dump(apply(function ($x) { return $x . "!"; }, true));
"#,
    );
    assert_eq!(out, "int(5)\nstring(2) \"x1\"\nstring(11) \"name:strlen\"\n");
}

/// One recursive call can widen an untyped parameter and the variadic collector together: both
/// are recorded during the walk of the body, and neither may discard the other.
#[test]
fn test_recursive_call_widens_untyped_param_and_variadic_together() {
    let out = compile_and_run(
        r#"<?php
function walk($a, ...$t) {
    if (is_array($a)) {
        foreach ($a as $v) { walk($v, "s", 2.5); }
        return;
    }
    echo gettype($a), ":", json_encode($t), ";";
}
walk([$argc, "x", [2]], 7);
walk("q");
"#,
    );
    assert_eq!(
        out,
        "integer:[\"s\",2.5];string:[\"s\",2.5];integer:[\"s\",2.5];string:[];"
    );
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

/// Numeric compound writes retire the boxed arithmetic temporary after scalar coercion.
#[test]
fn test_numeric_array_update_retires_boxed_temporary() {
    let output = compile_and_run_with_heap_debug(
        "<?php $a=[1,2]; $b=$a; $c=$b; $a[0]+=1; $a[0]+=1; echo $a[0],$b[0],$c[0];"
    );
    assert_eq!(output.stdout, "311");
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// Late boxed local storage does not add a lease before an explicit Acquire.
#[test]
fn test_array_alias_swaps_retire_projected_local_owners() {
    let output=compile_and_run_with_heap_debug(
        "<?php $a=[1,2]; $b=$a; $c=$b; $a[1]=$c[1]; $tmp=$b; $b=$a; $a=$tmp; unset($tmp); $tmp=$b; $b=$a; $a=$tmp; unset($tmp); unset($b); $b=[1,2]; $a=$b; $b[1]+=15; echo $b[1];"
    );
    assert_eq!(output.stdout,"17");
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"),"{}",output.stderr);
}
