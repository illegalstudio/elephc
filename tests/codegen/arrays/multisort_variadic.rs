//! Purpose:
//! End-to-end tests for `array_multisort()`'s php-src variadic grammar: one or more by-reference
//! array receivers sorted in lockstep, interspersed integer sort flags that modify the PRECEDING
//! array, and php-src's exact catchable diagnostics.
//!
//! Called from:
//! - `cargo test --test codegen_tests_data multisort` through Rust's test harness.
//!
//! Key details:
//! - Every runtime expectation is verbatim `php` (PHP 8.5.10) output for the same fixture.
//! - The legacy exactly-two-array shape keeps its original lowering; every other shape (a single
//!   array, three or more arrays, or any sort flag) runs the generalized descriptor path, which
//!   this suite pins.
//! - Sort flags must be compile-time constants; a flag whose value is only known at run time, a
//!   SORT_LOCALE_STRING/SORT_NATURAL comparator, SORT_STRING on a concrete integer array, and the
//!   same array passed twice in a variadic call are deliberate backend refusals pinned here.
//! - Spread forms (`...$args`, `...[$a, $b]`) are refused at check time and pinned in
//!   `tests/error_tests/array_builtins.rs`: PHP unpacks literal elements as values the
//!   by-reference sort must not write back to the source variables, which the shared planner's
//!   flattening cannot express yet.

use crate::support::*;

/// Verifies a single array argument sorts in place and returns true, as php-src allows.
#[test]
fn test_multisort_variadic_single_array_sorts_in_place() {
    let out = compile_and_run(
        r#"<?php
$a = [3, 1, 2];
var_dump(array_multisort($a));
foreach ($a as $v) { echo $v; }
echo "\n";
"#,
    );
    assert_eq!(out, "bool(true)\n123\n");
}

/// Verifies three arrays sort in lockstep by the first array's values.
#[test]
fn test_multisort_variadic_three_arrays_sort_in_lockstep() {
    let out = compile_and_run(
        r#"<?php
$x = [2, 1, 3]; $y = [20, 10, 30]; $z = [200, 100, 300];
array_multisort($x, $y, $z);
echo implode(",", $x), "|", implode(",", $y), "|", implode(",", $z), "\n";
"#,
    );
    assert_eq!(out, "1,2,3|10,20,30|100,200,300\n");
}

/// Verifies interspersed flags modify the PRECEDING array: SORT_DESC+SORT_NUMERIC reorder the
/// first array descending while the second array follows along with its own ascending order.
#[test]
fn test_multisort_variadic_interspersed_flags_apply_to_the_preceding_array() {
    let out = compile_and_run(
        r#"<?php
$a = [1, 3, 2]; $b = [1, 2, 3];
array_multisort($a, SORT_DESC, SORT_NUMERIC, $b, SORT_ASC, SORT_NUMERIC);
echo implode(",", $a), "|", implode(",", $b), "\n";
"#,
    );
    assert_eq!(out, "3,2,1|2,3,1\n");
}

/// Verifies SORT_DESC between two arrays reverses the first array's order and carries the
/// second array along in lockstep.
#[test]
fn test_multisort_variadic_sort_desc_carries_the_second_array() {
    let out = compile_and_run(
        r#"<?php
$a = [3, 1, 2];
$b = [30, 10, 20];
array_multisort($a, SORT_DESC, $b);
foreach ($a as $v) { echo $v; }
echo "|";
foreach ($b as $v) { echo $v; }
echo "\n";
"#,
    );
    assert_eq!(out, "321|302010\n");
}

/// Verifies inconsistent array sizes throw php-src's exact catchable ValueError, and that the
/// receivers keep their pre-call values when the throw is caught.
#[test]
fn test_multisort_variadic_inconsistent_sizes_throw_value_error() {
    let out = compile_and_run(
        r#"<?php
$p = [1, 2]; $q = [1, 2, 3];
try { array_multisort($p, $q); echo "missed\n"; }
catch (ValueError $e) { echo "VE:", $e->getMessage(), "\n"; }
echo implode(",", $p), "|", implode(",", $q), "\n";
"#,
    );
    assert_eq!(out, "VE:Array sizes are inconsistent\n1,2|1,2,3\n");
}

/// Verifies a boxed `mixed` first argument is classified at run time the way php-src's flag
/// parse classifies it: an integer holding a valid flag value is a misplaced flag, any other
/// integer is not a valid sort flag, and a non-integer non-array fails the plain type check.
#[test]
fn test_multisort_variadic_boxed_first_argument_dispatches_php_src_errors() {
    let out = compile_and_run(
        r#"<?php
function f(mixed $x): void {
    try { array_multisort($x); echo "missed\n"; }
    catch (TypeError $e) { echo "TE:", $e->getMessage(), "\n"; }
    catch (ValueError $e) { echo "VE:", $e->getMessage(), "\n"; }
}
f(SORT_ASC);
f(99);
f("hello");
f(5);
"#,
    );
    assert_eq!(
        out,
        concat!(
            "TE:array_multisort(): Argument #1 ($array) must be an array or a sort flag that has not already been specified\n",
            "VE:array_multisort(): Argument #1 ($array) must be a valid sort flag\n",
            "TE:array_multisort(): Argument #1 ($array) must be an array or a sort flag\n",
            "TE:array_multisort(): Argument #1 ($array) must be an array or a sort flag that has not already been specified\n",
        )
    );
}

/// Verifies the same first-argument dispatch inside a three-array call, where the generalized
/// path (not the legacy two-array path) owns the runtime validation.
#[test]
fn test_multisort_variadic_first_argument_dispatch_in_a_three_array_call() {
    let out = compile_and_run(
        r#"<?php
function g(mixed $x, array $y, array $z): void {
    try { array_multisort($x, $y, $z); echo "missed\n"; }
    catch (TypeError $e) { echo "TE:", $e->getMessage(), "\n"; }
    catch (ValueError $e) { echo "VE:", $e->getMessage(), "\n"; }
}
$g1 = [1, 2]; $g2 = [3, 4];
g(SORT_ASC, $g1, $g2);
g(99, $g1, $g2);
g("x", $g1, $g2);
g(5, $g1, $g2);
"#,
    );
    assert_eq!(
        out,
        concat!(
            "TE:array_multisort(): Argument #1 ($array) must be an array or a sort flag that has not already been specified\n",
            "VE:array_multisort(): Argument #1 ($array) must be a valid sort flag\n",
            "TE:array_multisort(): Argument #1 ($array) must be an array or a sort flag\n",
            "TE:array_multisort(): Argument #1 ($array) must be an array or a sort flag that has not already been specified\n",
        )
    );
}

/// Verifies by-reference function parameters: every array argument is mutated in lockstep and
/// the caller sees the sorted values.
#[test]
fn test_multisort_variadic_by_ref_params_mutate_every_array() {
    let out = compile_and_run(
        r#"<?php
function sortRows(array &$p, array &$q, array &$r): void {
    array_multisort($p, $q, $r);
}
$p = [2, 1, 3]; $q = ["b", "a", "c"]; $r = [20, 10, 30];
sortRows($p, $q, $r);
echo implode(",", $p), "|", implode(",", $q), "|", implode(",", $r), "\n";
"#,
    );
    assert_eq!(out, "1,2,3|a,b,c|10,20,30\n");
}

/// Verifies by-reference parameters combined with a sort flag between them.
#[test]
fn test_multisort_variadic_by_ref_params_with_flags() {
    let out = compile_and_run(
        r#"<?php
function f(array &$a, array &$b): void { array_multisort($a, SORT_DESC, $b); }
$a = [1, 3, 2]; $b = ["x", "y", "z"];
f($a, $b);
echo implode(",", $a), "|", implode(",", $b), "\n";
"#,
    );
    assert_eq!(out, "3,2,1|y,z,x\n");
}

/// Verifies ties in the first array break by the second array, and that a per-array SORT_DESC
/// reverses only that array's comparison.
#[test]
fn test_multisort_variadic_ties_break_by_later_arrays() {
    let out = compile_and_run(
        r#"<?php
$a = [1, 1, 2]; $b = [3, 2, 1];
array_multisort($a, $b);
echo implode(",", $a), "|", implode(",", $b), "\n";
$a = [1, 1, 2]; $b = [3, 2, 1];
array_multisort($a, SORT_ASC, $b, SORT_DESC);
echo implode(",", $a), "|", implode(",", $b), "\n";
"#,
    );
    assert_eq!(out, "1,1,2|2,3,1\n1,1,2|3,2,1\n");
}

/// Verifies full ties keep input order (the sort is stable) and a trailing flag with no
/// following array is accepted.
#[test]
fn test_multisort_variadic_full_ties_are_stable_and_trailing_flags_are_accepted() {
    let out = compile_and_run(
        r#"<?php
$a = [1, 1, 1]; $b = [2, 2, 2];
array_multisort($a, $b);
echo implode(",", $a), "|", implode(",", $b), "\n";
$d = [3, 1, 2];
var_dump(array_multisort($d, SORT_DESC));
echo implode(",", $d), "\n";
"#,
    );
    assert_eq!(out, "1,1,1|2,2,2\nbool(true)\n3,2,1\n");
}

/// Verifies the comparison-type flags on boxed string arrays: SORT_STRING compares spellings
/// (`10` before `9`), SORT_NUMERIC and SORT_REGULAR compare values (`9` before `10`).
#[test]
fn test_multisort_variadic_comparison_flags_on_boxed_strings() {
    let out = compile_and_run(
        r#"<?php
function f(array &$a): void { array_multisort($a, SORT_ASC, SORT_STRING); }
$a = ["10", "9", "100"];
f($a);
echo implode(",", $a), "\n";
function g(array &$a): void { array_multisort($a, SORT_ASC, SORT_NUMERIC); }
$b = ["10", "9", "100"];
g($b);
echo implode(",", $b), "\n";
function h(array &$a): void { array_multisort($a); }
$c = ["10", "9", "100"];
h($c);
echo implode(",", $c), "\n";
"#,
    );
    assert_eq!(out, "10,100,9\n9,10,100\n9,10,100\n");
}

/// Verifies different flags on two boxed arrays in one call: the first array compares as
/// strings ascending, the second as numbers descending.
#[test]
fn test_multisort_variadic_mixed_flags_on_two_boxed_arrays() {
    let out = compile_and_run(
        r#"<?php
function f(array &$a, array &$b): void { array_multisort($a, SORT_ASC, SORT_STRING, $b, SORT_DESC, SORT_NUMERIC); }
$a = ["b", "a", "c"]; $b = [1, 3, 2];
f($a, $b);
echo implode(",", $a), "|", implode(",", $b), "\n";
"#,
    );
    assert_eq!(out, "a,b,c|3,1,2\n");
}

/// Verifies php-src's flag-state errors: a duplicate order flag, a duplicate type flag, and an
/// invalid flag integer each throw their verbatim catchable message naming the argument position.
#[test]
fn test_multisort_variadic_duplicate_and_invalid_flags_throw_php_src_errors() {
    let out = compile_and_run(
        r#"<?php
$a = [2, 1]; $b = [1, 2];
try { array_multisort($a, SORT_ASC, SORT_DESC, $b); echo "missed\n"; }
catch (TypeError $e) { echo "TE:", $e->getMessage(), "\n"; }
try { array_multisort($a, SORT_ASC, SORT_NUMERIC, SORT_STRING, $b); echo "missed\n"; }
catch (TypeError $e) { echo "TE:", $e->getMessage(), "\n"; }
try { array_multisort($a, 99); echo "missed\n"; }
catch (ValueError $e) { echo "VE:", $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(
        out,
        concat!(
            "TE:array_multisort(): Argument #3 must be an array or a sort flag that has not already been specified\n",
            "TE:array_multisort(): Argument #4 must be an array or a sort flag that has not already been specified\n",
            "VE:array_multisort(): Argument #2 must be a valid sort flag\n",
        )
    );
}

/// Verifies empty arrays and single-element arrays sort trivially and return true, including a
/// flagged two-array call over single elements.
#[test]
fn test_multisort_variadic_empty_and_single_element_arrays_return_true() {
    let out = compile_and_run(
        r#"<?php
$e1 = []; $e2 = []; $e3 = [];
var_dump(array_multisort($e1, $e2, $e3));
$s = [5];
var_dump(array_multisort($s));
echo implode(",", $s), "\n";
$one = [7]; $two = [70];
var_dump(array_multisort($one, SORT_DESC, $two));
echo implode(",", $one), "|", implode(",", $two), "\n";
"#,
    );
    assert_eq!(out, "bool(true)\nbool(true)\n5\nbool(true)\n7|70\n");
}

/// Verifies declared property receivers are stabilized, sorted, and written back: a by-value
/// snapshot taken before the call keeps the pre-sort order, a flagged call reorders both
/// properties, and the legacy same-property-twice alias still sorts once.
#[test]
fn test_multisort_variadic_property_receivers_write_back() {
    let out = compile_and_run(
        r#"<?php
class Holder { public array $values = [3, 1, 2]; public array $other = [30, 10, 20]; }
$h = new Holder();
$snap = $h->values;
array_multisort($h->values, $h->other);
echo implode(",", $h->values), "|", implode(",", $h->other), "|", implode(",", $snap), "\n";
$h2 = new Holder();
array_multisort($h2->values, SORT_DESC, $h2->other);
echo implode(",", $h2->values), "|", implode(",", $h2->other), "\n";
$h3 = new Holder();
array_multisort($h3->values, $h3->values);
echo implode(",", $h3->values), "\n";
"#,
    );
    assert_eq!(out, "1,2,3|10,20,30|3,1,2\n3,2,1|30,20,10\n1,2,3\n");
}

/// Verifies the deliberate backend refusals: the same array passed twice in a variadic call,
/// a sort flag whose value is not a compile-time constant, the locale/natural comparators, and
/// SORT_STRING on a concrete integer array.
#[test]
fn test_multisort_variadic_deliberate_backend_refusals() {
    for (source, message) in [
        (
            r#"<?php $b = [2, 1, 3]; $c = [20, 10, 30]; array_multisort($b, $c, $b);"#,
            "same array passed twice in a variadic",
        ),
        (
            r#"<?php function f(array $a, int $flag): void { array_multisort($a, $flag); }
$x = [2, 1];
f($x, 4);"#,
            "sort flag whose value is not a compile-time constant",
        ),
        (
            r#"<?php $a = [2, 1]; array_multisort($a, SORT_LOCALE_STRING);"#,
            "SORT_LOCALE_STRING or SORT_NATURAL is not supported",
        ),
        (
            r#"<?php $a = [3, 1, 2]; array_multisort($a, SORT_STRING);"#,
            "SORT_STRING on a concrete integer array is not supported",
        ),
    ] {
        let error = compile_source_expect_backend_error(source);
        assert!(
            error.contains(message),
            "expected `{message}` for this source, got: {error}"
        );
    }
}

/// Regression: SORT_DESC + SORT_NUMERIC on a boxed/mixed array must invert the numeric
/// comparator's greater-than result. Before the fix, the GT fallthrough in
/// `__rt_ms_cmp_boxed_numeric_desc` returned +1 (the ascending result) instead of -1, so
/// descending numeric sorts on boxed arrays produced the wrong order. php-src negates the
/// full three-way result for descending comparators; the GT case must be negated too.
#[test]
fn test_multisort_variadic_desc_numeric_inverts_gt_on_boxed_mixed_arrays() {
    let out = compile_and_run(
        r#"<?php
function descNumeric(array &$a): void { array_multisort($a, SORT_DESC, SORT_NUMERIC); }
function ascNumeric(array &$a): void { array_multisort($a, SORT_ASC, SORT_NUMERIC); }
function descNumericThenAscString(array &$a, array &$b): void {
    array_multisort($a, SORT_DESC, SORT_NUMERIC, $b, SORT_ASC, SORT_STRING);
}
// The original bug repro: [2, 3, "a", 1.5] descending numeric.
// "a" casts to 0.0, so PHP orders by double value descending: 3, 2, 1.5, "a".
$a = [2, 3, "a", 1.5];
descNumeric($a);
echo implode(",", $a), "\n";
// Ascending must be unaffected by the descending fix.
$a = [2, 3, "a", 1.5];
ascNumeric($a);
echo implode(",", $a), "\n";
// Multi-array lockstep: the first array sorts DESC NUMERIC, the second follows in lockstep
// with its own ASC STRING order breaking ties.
$a = [2, 3, "a", 1.5]; $b = ["w", "x", "y", "z"];
descNumericThenAscString($a, $b);
echo implode(",", $a), "|", implode(",", $b), "\n";
// Negative and float values exercise the GT fallthrough in both directions.
$a = [-3.5, 2.1, -1.0, 0.0, 5.5, -0.1];
descNumeric($a);
echo implode(",", $a), "\n";
"#,
    );
    assert_eq!(out, "3,2,1.5,a\na,1.5,2,3\n3,2,1.5,a|x,w,z,y\n5.5,2.1,0,-0.1,-1,-3.5\n");
}
