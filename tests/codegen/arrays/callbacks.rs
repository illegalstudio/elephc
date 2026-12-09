//! Purpose:
//! Integration or regression tests for end-to-end codegen coverage of array array callbacks, including map, map single, and map string values to ints.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP fixtures are compiled to native binaries and assertions compare stdout or expected failures.

use crate::support::*;

// --- Callback-based array functions ---

/// Verifies an internal array callback may pass a value to a zero-parameter
/// user closure, matching PHP's acceptance of surplus user-call arguments.
#[test]
fn test_array_map_zero_parameter_closure_ignores_supplied_value() {
    let out = compile_and_run(
        r#"<?php
$mapped = array_map(static fn (): string => "?", [10, 20, 30]);
echo implode("", $mapped);
"#,
    );
    assert_eq!(out, "???");
}

// Tests `array_map` with a user-defined callback that doubles each element.
/// Verifies that array map.
#[test]
fn test_array_map() {
    let out = compile_and_run(
        r#"<?php
function double($x) { return $x * 2; }
$a = [1, 2, 3];
$b = array_map("double", $a);
echo $b[0] . $b[1] . $b[2];
"#,
    );
    assert_eq!(out, "246");
}

// Tests `array_map` on a single-element array with a user-defined increment callback.
/// Verifies that array map single.
#[test]
fn test_array_map_single() {
    let out = compile_and_run(
        r#"<?php
function inc($x) { return $x + 1; }
$a = [10];
$b = array_map("inc", $a);
echo $b[0];
"#,
    );
    assert_eq!(out, "11");
}

// Tests `array_map` with a typed builtin callback (`strlen`) applied to string values,
// verifying mixed-type result handling in array_map codegen.
/// Verifies that array map string values to ints.
#[test]
fn test_array_map_string_values_to_ints() {
    let out = compile_and_run(
        r#"<?php
function string_len(string $value) { return strlen($value); }
$a = ["aa", "bbbb"];
$b = array_map("string_len", $a);
echo $b[0];
echo ",";
echo $b[1];
"#,
    );
    assert_eq!(out, "2,4");
}

/// Verifies object elements reach typed callbacks and object results remain owned by the map.
#[test]
fn test_array_map_object_elements_and_results() {
    let out = compile_and_run(
        r#"<?php
final class MapBox {
    public function __construct(public string $value) {}
}
$boxes = [new MapBox("left"), new MapBox("right")];
$labels = array_map(static fn (MapBox $box): string => $box->value, $boxes);
$identity = array_map(static fn (MapBox $box): MapBox => $box, $boxes);
unset($boxes);
echo implode(",", $labels), "|", $identity[0]->value, ",", $identity[1]->value;
"#,
    );
    assert_eq!(out, "left,right|left,right");
}

/// Verifies runtime string builtin callback variables dispatch through descriptor-backed array_map.
#[test]
fn test_array_map_dynamic_string_builtin_callback_uses_descriptor_invoker() {
    let source = r#"<?php
$name = "STRTOUPPER";
$callback = $name;
$out = array_map($callback, ["ada", "lin"]);
echo $out[0] . ":" . $out[1];
"#;
    let out = compile_and_run(source);
    assert_eq!(out, "ADA:LIN");

    let dir = make_cli_test_dir("elephc_array_map_dynamic_string_builtin_descriptor");
    let (user_asm, _runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    assert!(
        // Any `__rt_array_map*` helper: the callback's resolved `string` result narrows the
        // mapped array to `array<string>`, which selects the typed `__rt_array_map_str_owned`
        // over `__rt_array_map_mixed`. Either way the callback runs through its descriptor invoker.
        user_asm.contains("__rt_array_map_") && user_asm.contains("callable_invoker"),
        "array_map dynamic string callbacks should route through descriptor invokers:\n{}",
        user_asm
    );
    let _ = fs::remove_dir_all(dir);
}

/// Verifies `array_map('strval', ...)` casts gradual values at each callback invocation.
#[test]
fn test_array_map_strval_callback_accepts_gradual_values() {
    let out = compile_and_run(
        r#"<?php
function stringify_all($items): array {
    return array_map('strval', $items);
}

echo implode('|', stringify_all(['alpha', 12, false, null])), ':';
foreach (stringify_all(['x' => 24, 'y' => false]) as $value) {
    echo $value, ',';
}
"#,
    );
    assert_eq!(out, "alpha|12||:24,,");
}

/// Verifies runtime string user callbacks can produce mixed array_map result shapes.
#[test]
fn test_array_map_dynamic_string_user_callback_mixed_results() {
    let out = compile_and_run(
        r#"<?php
function upper_runtime_map(string $value): string {
    return strtoupper($value);
}

$callback = "upper_runtime_map";
$out = array_map($callback, ["ada"]);
echo $out[0];
echo ":";

$callback = "strlen";
$lengths = array_map($callback, ["abcd"]);
echo $lengths[0];
"#,
    );
    assert_eq!(out, "ADA:4");
}

// Tests `array_filter` with a predicate that keeps even integers, verifying correct
// iteration, element removal, and count/foreach output.
/// Verifies that array filter.
#[test]
fn test_array_filter() {
    let out = compile_and_run(
        r#"<?php
function is_even($x) { return $x % 2 == 0; }
$a = [1, 2, 3, 4, 5, 6];
$b = array_filter($a, "is_even");
echo count($b);
foreach ($b as $v) { echo $v; }
"#,
    );
    assert_eq!(out, "3246");
}

/// Verifies omitting the callback applies PHP truthiness to integer array elements.
#[test]
fn test_array_filter_without_callback_uses_php_truthiness() {
    let out = compile_and_run(
        r#"<?php
$filtered = array_filter([0, 1, 2, 0, 3]);
echo implode(',', $filtered);
"#,
    );
    assert_eq!(out, "1,2,3");
}

/// Verifies the null callback filters boxed heterogeneous elements with PHP truthiness.
///
/// `array_filter()` preserves keys: the survivors are `[3 => 2, 4 => "ok"]`, so keys 0 and 1
/// are missing and read as empty (php 8.5 prints `2||` plus two warnings). The expectation
/// used to be `2|2|ok`, which encoded the old renumbering of the filtered result.
#[test]
fn test_array_filter_null_callback_uses_boxed_truthiness() {
    let out = compile_and_run(
        r#"<?php
$filtered = array_filter([0, "0", "", 2, "ok", false, null], null, ARRAY_FILTER_USE_KEY);
echo count($filtered) . '|' . $filtered[0] . '|' . $filtered[1] . '|' . $filtered[3] . '|' . $filtered[4];
"#,
    );
    assert_eq!(out, "2|||2|ok");
}

/// Verifies an untyped array boundary is checked and filtered through gradual array storage.
#[test]
fn test_array_filter_without_callback_accepts_gradual_array() {
    let out = compile_and_run(
        r#"<?php
function keep_truthy($values) {
    return array_filter($values);
}
$filtered = keep_truthy([0, 4, 0, 5]);
echo count($filtered);
"#,
    );
    assert_eq!(out, "2");
}

// Tests `array_filter` with a typed builtin callback (`str_starts_with`) applied to
// string values, verifying correct filtering and mixed string output.
/// Verifies that array filter string values.
#[test]
fn test_array_filter_string_values() {
    let out = compile_and_run(
        r#"<?php
function starts_a(string $value) { return str_starts_with($value, "a"); }
$a = ["aa", "bb", "ab"];
$b = array_filter($a, "starts_a");
echo count($b);
foreach ($b as $value) { echo $value; }
"#,
    );
    assert_eq!(out, "2aaab");
}

/// Verifies explicit `ARRAY_FILTER_USE_VALUE` keeps the default value-only callback shape.
#[test]
fn test_array_filter_explicit_use_value_mode() {
    let out = compile_and_run(
        r#"<?php
function positive_value($value) { return $value > 0; }
$filtered = array_filter([-1, 2, 0, 3], "positive_value", ARRAY_FILTER_USE_VALUE);
echo count($filtered);
foreach ($filtered as $value) { echo $value; }
"#,
    );
    assert_eq!(out, "223");
}

/// Verifies `ARRAY_FILTER_USE_BOTH` passes value and key to the callback.
#[test]
fn test_array_filter_use_both_mode() {
    let out = compile_and_run(
        r#"<?php
function keep_value_key($value, $key) { return ($value + $key) >= 5; }
$filtered = array_filter([1, 2, 3, 4], "keep_value_key", ARRAY_FILTER_USE_BOTH);
echo count($filtered);
foreach ($filtered as $value) { echo $value; }
"#,
    );
    assert_eq!(out, "234");
}

/// Verifies `ARRAY_FILTER_USE_KEY` passes only the source key to the callback.
#[test]
fn test_array_filter_use_key_mode() {
    let out = compile_and_run(
        r#"<?php
function keep_odd_key($key) { return $key % 2 == 1; }
$filtered = array_filter([10, 20, 30, 40], "keep_odd_key", ARRAY_FILTER_USE_KEY);
echo count($filtered);
foreach ($filtered as $value) { echo $value; }
"#,
    );
    assert_eq!(out, "22040");
}

/// Verifies associative filtering preserves string keys, adapts boxed callback arguments,
/// and releases direct-adapter string conversions after each invocation.
#[test]
fn test_array_filter_associative_array_preserves_keys_and_types() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function keep_named_positive(int $value, string $key): bool {
    return $key !== "drop" && $value > 0;
}
$filtered = array_filter(
    ["first" => 2, "drop" => 4, "last" => 3],
    "keep_named_positive",
    ARRAY_FILTER_USE_BOTH,
);
echo count($filtered) . "|" . $filtered["first"] . "|" . $filtered["last"];
foreach ($filtered as $key => $value) {
    echo "|" . $key . ":" . $value;
}
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "2|2|3|first:2|last:3");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected direct callback adaptation to leave a clean heap, got: {}",
        out.stderr
    );
}

/// Verifies callback-free associative filtering uses boxed PHP truthiness and keeps keys.
#[test]
fn test_array_filter_associative_array_without_callback_preserves_keys() {
    let out = compile_and_run(
        r#"<?php
$filtered = array_filter(["zero" => 0, "two" => 2, "empty" => "", "text" => "ok"]);
echo count($filtered) . "|" . $filtered["two"] . "|" . $filtered["text"];
"#,
    );
    assert_eq!(out, "2|2|ok");
}

/// Verifies associative filtering preserves refcounted string values through a typed callback.
#[test]
fn test_array_filter_associative_string_values() {
    let out = compile_and_run(
        r#"<?php
$filtered = array_filter(
    ["first" => "keep", "second" => "", "third" => "also"],
    static fn(string $value): bool => $value !== "",
);
echo $filtered["first"] . "|" . $filtered["third"];
"#,
    );
    assert_eq!(out, "keep|also");
}

/// Verifies associative filtering balances the temporary box and retained result payloads.
#[test]
fn test_array_filter_associative_array_leaves_clean_heap() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
$filtered = array_filter(
    ["first" => "keep", "second" => "", "third" => "also"],
    static fn(string $value): bool => $value !== "",
);
echo $filtered["first"] . "|" . $filtered["third"];
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "keep|also");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected associative filtering to leave a clean heap, got: {}",
        out.stderr
    );
}

/// PHP 8.6 invalid literal modes throw a catchable ValueError before callback invocation.
#[test]
fn test_array_filter_invalid_literal_mode_throws_value_error() {
    let out = compile_and_run_with_php_version(
        r#"<?php
function keep_value($value) { echo "callback"; return true; }
try {
    array_filter([1], "keep_value", 3);
    echo "bad";
} catch (ValueError $e) {
    echo "ValueError";
}
"#,
        elephc::php_version::PhpVersion::Php86,
    );
    assert_eq!(out, "ValueError");
}

/// PHP 8.6 invalid runtime modes throw a catchable ValueError.
#[test]
fn test_array_filter_invalid_runtime_mode_throws_value_error() {
    let out = compile_and_run_with_php_version(
        r#"<?php
function keep_value_runtime($value) { echo "callback"; return true; }
$mode = 9;
try {
    array_filter([1], "keep_value_runtime", $mode);
    echo "bad";
} catch (ValueError $e) {
    echo "ValueError";
}
"#,
        elephc::php_version::PhpVersion::Php86,
    );
    assert_eq!(out, "ValueError");
}

/// Verifies PHP 8.6 array_filter mode constants resolve in namespaces and through `defined()`.
#[test]
fn test_array_filter_use_value_constant_defined_and_namespaced() {
    let out = compile_and_run(
        r#"<?php
namespace Demo;
echo defined("ARRAY_FILTER_USE_VALUE") ? "Y" : "N";
echo ":";
echo ARRAY_FILTER_USE_VALUE;
echo ":";
echo ARRAY_FILTER_USE_BOTH;
echo ":";
echo \ARRAY_FILTER_USE_KEY;
"#,
    );
    assert_eq!(out, "Y:0:1:2");
}

/// Verifies array callback runtimes accept callback names selected through string variables.
#[test]
fn test_array_callback_runtimes_dynamic_string_callbacks_use_descriptor_invokers() {
    let source = r#"<?php
function even_runtime($value): bool {
    return $value % 2 == 0;
}

function show_runtime($value): void {
    echo $value;
}

function add_runtime($carry, $item): int {
    return $carry + $item;
}

$name = "even_runtime";
$filter = $name;
$filtered = array_filter([1, 2, 3, 4], $filter);
foreach ($filtered as $value) {
    echo $value;
}
echo ":";

$name = "show_runtime";
$walk = $name;
$walked = [5, 6];
array_walk($walked, $walk);
echo ":";

$name = "add_runtime";
$reduce = $name;
echo array_reduce([1, 2, 3], $reduce, 0);
"#;
    let out = compile_and_run(source);
    assert_eq!(out, "24:56:6");

    let dir = make_cli_test_dir("elephc_array_callback_runtime_string_descriptors");
    let (user_asm, _runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    // `array_walk` is lowered through its AST prelude (`crate::array_walk_prelude`), which calls
    // the callback through the same descriptor invoker instead of `__rt_array_walk`.
    assert!(
        user_asm.contains("__rt_array_predicate_boxed")
            && user_asm.contains("__rt_array_reduce")
            && user_asm.contains("callable_invoker"),
        "array callback runtime string paths should route through descriptor invokers:\n{}",
        user_asm
    );
    let _ = fs::remove_dir_all(dir);
}

/// Verifies sort callback runtimes accept comparator names selected through string variables.
#[test]
fn test_sort_callback_runtimes_dynamic_string_callbacks_use_descriptor_invokers() {
    let source = r#"<?php
function choose_sort_name(bool $descending): string {
    return $descending ? "runtime_desc_compare" : "runtime_asc_compare";
}

function runtime_desc_compare($left, $right): int {
    return $right - $left;
}

function runtime_asc_compare($left, $right): int {
    return $left - $right;
}

$sort = choose_sort_name(true);

$usorted = [1, 3, 2];
usort($usorted, $sort);
foreach ($usorted as $value) {
    echo $value;
}
echo ":";

$uksorted = [1, 3, 2];
uksort($uksorted, $sort);
foreach ($uksorted as $value) {
    echo $value;
}
echo ":";

$uasorted = [1, 3, 2];
uasort($uasorted, $sort);
foreach ($uasorted as $value) {
    echo $value;
}
"#;
    let out = compile_and_run(source);
    assert_eq!(out, "321:231:321");

    let dir = make_cli_test_dir("elephc_sort_callback_runtime_string_descriptors");
    let (user_asm, _runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    assert!(
        user_asm.contains("elephc_u_zs_u_order") && user_asm.contains("callable_invoker"),
        "sort callback runtime string paths should route through descriptor invokers:\n{}",
        user_asm
    );
    let _ = fs::remove_dir_all(dir);
}

// Tests `array_filter` when the callback returns falsy for every element, producing
// an empty array and confirming count is 0.
/// Verifies that array filter none pass.
#[test]
fn test_array_filter_none_pass() {
    let out = compile_and_run(
        r#"<?php
function never($x) { return 0; }
$a = [1, 2, 3];
$b = array_filter($a, "never");
echo count($b);
"#,
    );
    assert_eq!(out, "0");
}

// Tests `array_reduce` with a two-argument user callback (carry + item) over a five-element
// array, providing an explicit initial value of 0.
/// Verifies that array reduce.
#[test]
fn test_array_reduce() {
    let out = compile_and_run(
        r#"<?php
function add($carry, $item) { return $carry + $item; }
$a = [1, 2, 3, 4, 5];
$sum = array_reduce($a, "add", 0);
echo $sum;
"#,
    );
    assert_eq!(out, "15");
}

/// Verifies `array_reduce()` supplies PHP's default null carry when the initial value is omitted.
#[test]
fn test_array_reduce_without_initial_value() {
    let out = compile_and_run(
        r#"<?php
function add_without_initial($carry, $item) { return $carry + $item; }
echo array_reduce([1, 2, 3], "add_without_initial");
"#,
    );
    assert_eq!(out, "6");
}

// Tests `array_reduce` with a user callback (carry * item) and an explicit initial
// value of 1, verifying the carry accumulates correctly across the array.
/// Verifies that array reduce with initial.
#[test]
fn test_array_reduce_with_initial() {
    let out = compile_and_run(
        r#"<?php
function mul($carry, $item) { return $carry * $item; }
$a = [2, 3, 4];
$product = array_reduce($a, "mul", 1);
echo $product;
"#,
    );
    assert_eq!(out, "24");
}

// Tests `array_walk` with a variable argument, verifying the by-reference lvalue guard keeps
// accepting writable storage and leaves the walked array available after the call.
/// Verifies `array_walk` accepts and walks a variable argument.
#[test]
fn test_array_walk() {
    let out = compile_and_run(
        r#"<?php
function show($x) { echo $x; }
$a = [10, 20, 30];
array_walk($a, "show");
echo "|";
echo implode(",", $a);
"#,
    );
    assert_eq!(out, "102030|10,20,30");
}

// Tests `usort` with a comparison callback that sorts an unsorted array in ascending
// order, verifying both value ordering and that the array is modified in place.
/// Verifies that usort.
#[test]
fn test_usort() {
    let out = compile_and_run(
        r#"<?php
function cmp($a, $b) { return $a - $b; }
$a = [5, 3, 1, 4, 2];
usort($a, "cmp");
foreach ($a as $v) { echo $v; }
"#,
    );
    assert_eq!(out, "12345");
}

// A literal naming a builtin is a valid callback for the user-callback sorts; php accepts it and
// so must the compiler (it used to be refused at compile time, or die at run time for the
// key-preserving variants). The expected output is php -n's.
/// Verifies that usort, uasort and uksort accept a literal builtin name as the comparator.
#[test]
fn test_user_sorts_accept_a_literal_builtin_name() {
    let out = compile_and_run(
        r#"<?php
$a = ["banana", "apple", "cherry", "Apple"];
usort($a, 'strcmp');
echo implode(",", $a), "\n";
$b = ["b" => "x2", "a" => "x10", "c" => "x1"];
uasort($b, 'strcmp');
echo json_encode($b), "\n";
uksort($b, 'strcasecmp');
echo json_encode($b), "\n";
"#,
    );
    assert_eq!(
        out,
        "Apple,apple,banana,cherry\n{\"c\":\"x1\",\"a\":\"x10\",\"b\":\"x2\"}\n{\"a\":\"x10\",\"b\":\"x2\",\"c\":\"x1\"}\n"
    );
}

// Tests `usort` with a comparison callback that reverses order (`b - a`), verifying
// values are re-sorted in descending order.
/// Verifies that usort reverse.
#[test]
fn test_usort_reverse() {
    let out = compile_and_run(
        r#"<?php
function rcmp($a, $b) { return $b - $a; }
$a = [1, 3, 2];
usort($a, "rcmp");
foreach ($a as $v) { echo $v; }
"#,
    );
    assert_eq!(out, "321");
}

// Tests `uksort` with a comparison callback, verifying keys are reordered while values
// stay associated with their original keys.
/// Verifies that uksort orders the KEYS of a list (`0..4` stay in order here) and keeps each value
/// with its key; it used to sort the values and renumber them (`12345`). Host PHP 8.5: `53142`.
#[test]
fn test_uksort() {
    let out = compile_and_run(
        r#"<?php
function cmp($a, $b) { return $a - $b; }
$a = [5, 3, 1, 4, 2];
uksort($a, "cmp");
foreach ($a as $v) { echo $v; }
"#,
    );
    assert_eq!(out, "53142");
}

// Tests `uasort` with a comparison callback, verifying values are sorted while preserving
// key-to-value associations.
/// Verifies that uasort.
#[test]
fn test_uasort() {
    let out = compile_and_run(
        r#"<?php
function cmp($a, $b) { return $a - $b; }
$a = [30, 10, 20];
uasort($a, "cmp");
foreach ($a as $value) { echo $value . " "; }
"#,
    );
    assert_eq!(out, "10 20 30 ");
}

// Tests `call_user_func` with a user-defined function and a single argument.
/// Verifies that call user func.
#[test]
fn test_call_user_func() {
    let out = compile_and_run(
        r#"<?php
function greet($x) { return $x + 100; }
$result = call_user_func("greet", 42);
echo $result;
"#,
    );
    assert_eq!(out, "142");
}

// Tests `call_user_func` with a user-defined function that takes no arguments.
/// Verifies that call user func no args.
#[test]
fn test_call_user_func_no_args() {
    let out = compile_and_run(
        r#"<?php
function get_value() { return 99; }
$result = call_user_func("get_value");
echo $result;
"#,
    );
    assert_eq!(out, "99");
}

// Tests `call_user_func` with a function accepting 9 parameters and 9 overflow arguments
// passed on the stack, verifying stack-passed overflow argument handling.
/// Verifies that call user func supports stack passed overflow args.
#[test]
fn test_call_user_func_supports_stack_passed_overflow_args() {
    let out = compile_and_run(
        r#"<?php
function sum9($a, $b, $c, $d, $e, $f, $g, $h, $i) {
    return $a + $b + $c + $d + $e + $f + $g + $h + $i;
}
echo call_user_func("sum9", 1, 2, 3, 4, 5, 6, 7, 8, 9);
"#,
    );
    assert_eq!(out, "45");
}

// Tests `call_user_func` with a builtin function name (`STRLEN`) passed as a string,
// verifying case-insensitive builtin callback resolution.
/// Verifies that call user func string builtin callback.
#[test]
fn test_call_user_func_string_builtin_callback() {
    let out = compile_and_run(r#"<?php echo call_user_func("STRLEN", "hello");"#);
    assert_eq!(out, "5");
}

// Tests `function_exists` returns true for a user-defined function.
/// Verifies that call user func accepts callable without known signature.
#[test]
fn test_call_user_func_accepts_callable_without_known_signature() {
    let out = compile_and_run(
        r#"<?php
function make_callback(): callable {
    return function($a, $b, $c): int {
        return $a + $b + $c;
    };
}
echo call_user_func(make_callback(), 2, 3, 4);
"#,
    );
    assert_eq!(out, "9");
}

/// Verifies that function exists true.
#[test]
fn test_function_exists_true() {
    let out = compile_and_run(
        r#"<?php
function my_func() { return 1; }
if (function_exists("my_func")) { echo "yes"; } else { echo "no"; }
"#,
    );
    assert_eq!(out, "yes");
}

// Tests `function_exists` returns false for a non-existent function name.
/// Verifies that function exists false.
#[test]
fn test_function_exists_false() {
    let out = compile_and_run(
        r#"<?php
if (function_exists("nonexistent")) { echo "yes"; } else { echo "no"; }
"#,
    );
    assert_eq!(out, "no");
}

// Tests `usort` on an already-sorted array, verifying the comparator is still called and
// the output is unchanged (regression: no sorting skipped incorrectly).
/// Verifies that usort already sorted.
#[test]
fn test_usort_already_sorted() {
    let out = compile_and_run(
        r#"<?php
function cmp($a, $b) { return $a - $b; }
$a = [1, 2, 3];
usort($a, "cmp");
foreach ($a as $v) { echo $v; }
"#,
    );
    assert_eq!(out, "123");
}

// Tests `usort` on a single-element array, verifying the comparator is called and the
// array remains unchanged.
/// Verifies that usort single element.
#[test]
fn test_usort_single_element() {
    let out = compile_and_run(
        r#"<?php
function cmp($a, $b) { return $a - $b; }
$a = [42];
usort($a, "cmp");
echo $a[0];
"#,
    );
    assert_eq!(out, "42");
}

// Tests `array_map` with a callback that squares each element, verifying correct
// element mapping on a four-element array.
/// Verifies that array map with complex callback.
#[test]
fn test_array_map_with_complex_callback() {
    let out = compile_and_run(
        r#"<?php
function square($x) { return $x * $x; }
$a = [1, 2, 3, 4];
$b = array_map("square", $a);
echo $b[0] . " " . $b[1] . " " . $b[2] . " " . $b[3];
"#,
    );
    assert_eq!(out, "1 4 9 16");
}

// Tests `array_reduce` on a single-element array with an initial carry value of 100,
// verifying the callback is invoked once with the carry and item.
/// Verifies that array reduce single.
#[test]
fn test_array_reduce_single() {
    let out = compile_and_run(
        r#"<?php
function add($carry, $item) { return $carry + $item; }
$a = [42];
$sum = array_reduce($a, "add", 100);
echo $sum;
"#,
    );
    assert_eq!(out, "142");
}

/// Verifies static-method callable-array variables route through descriptor callback wrappers.
#[test]
fn test_static_callable_array_variable_callback_runtimes() {
    let out = compile_and_run(
        r#"<?php
class StaticCallableArrayRuntime {
    public static function keep($value): bool {
        return $value > 2;
    }

    public static function add($carry, $item): int {
        return $carry + $item + 10;
    }

    public static function show($item): void {
        echo $item + 10;
        echo ",";
    }

    public static function compare($a, $b): int {
        return $b - $a;
    }
}

$filter = ["StaticCallableArrayRuntime", "keep"];
$reduce = ["StaticCallableArrayRuntime", "add"];
$walk = ["StaticCallableArrayRuntime", "show"];
$sort = ["StaticCallableArrayRuntime", "compare"];

$filtered = array_filter([1, 3, 4], $filter);
foreach ($filtered as $value) {
    echo $value;
}
echo ":";
echo array_reduce([1, 2], $reduce, 0);
echo ":";
$walked = [1, 2];
array_walk($walked, $walk);
echo ":";

$usorted = [1, 3, 2];
usort($usorted, $sort);
foreach ($usorted as $value) {
    echo $value;
}
echo ":";

$uksorted = [1, 3, 2];
uksort($uksorted, $sort);
foreach ($uksorted as $value) {
    echo $value;
}
echo ":";

$uasorted = [1, 3, 2];
uasort($uasorted, $sort);
foreach ($uasorted as $value) {
    echo $value;
}
"#,
    );
    assert_eq!(out, "34:23:11,12,:321:231:321");
}

/// Verifies runtime-selected instance callable arrays route array_map through Mixed descriptors.
#[test]
fn test_dynamic_instance_callable_array_variable_array_map_mixed_result() {
    let out = compile_and_run(
        r#"<?php
class DynamicInstanceMapRuntime {
    public string $prefix = "";

    public function wrap(string $name): string {
        return $this->prefix . $name;
    }

    public function length(string $name): int {
        return strlen($name);
    }
}

$box = new DynamicInstanceMapRuntime();
$box->prefix = "first:";
$method = "wrap";
$wrap = [$box, $method];
$method = "length";
$length = [$box, $method];

$box = new DynamicInstanceMapRuntime();
$box->prefix = "second:";

$names = array_map($wrap, ["Ada", "Lin"]);
echo $names[0];
echo "|";
echo $names[1];
echo ":";
$lengths = array_map($length, ["Ada", "Linus"]);
echo $lengths[0];
echo "|";
echo $lengths[1];
"#,
    );
    assert_eq!(out, "first:Ada|first:Lin:3|5");
}

/// Verifies runtime-selected static callable arrays route array_map through Mixed descriptors.
#[test]
fn test_dynamic_static_callable_array_variable_array_map_mixed_result() {
    let out = compile_and_run(
        r#"<?php
class DynamicStaticMapRuntime {
    public static function wrap(string $name): string {
        return "static:" . $name;
    }

    public static function length(string $name): int {
        return strlen($name);
    }
}

$class = "DynamicStaticMapRuntime";
$method = "wrap";
$wrap = [$class, $method];
$method = "length";
$length = [$class, $method];

$names = array_map($wrap, ["Ada", "Lin"]);
echo $names[0];
echo "|";
echo $names[1];
echo ":";
$lengths = array_map($length, ["Ada", "Linus"]);
echo $lengths[0];
echo "|";
echo $lengths[1];
"#,
    );
    assert_eq!(out, "static:Ada|static:Lin:3|5");
}

/// Verifies runtime-selected instance callable arrays route fixed-return callbacks through descriptors.
#[test]
fn test_dynamic_instance_callable_array_variable_fixed_callback_runtimes() {
    let out = compile_and_run(
        r#"<?php
class DynamicInstanceCallbackRuntime {
    public int $limit = 0;
    public int $offset = 0;
    public bool $descending = false;

    public function keep($value): bool {
        return $value > $this->limit;
    }

    public function add($carry, $item): int {
        return $carry + $item + $this->offset;
    }

    public function show($item): void {
        echo $item + $this->offset;
        echo ",";
    }

    public function compare($a, $b): int {
        if ($this->descending) {
            return $b - $a;
        }
        return $a - $b;
    }
}

$box = new DynamicInstanceCallbackRuntime();
$box->limit = 2;
$box->offset = 10;
$box->descending = true;

$method = "keep";
$filter = [$box, $method];
$method = "add";
$reduce = [$box, $method];
$method = "show";
$walk = [$box, $method];
$method = "compare";
$sort = [$box, $method];

$box = new DynamicInstanceCallbackRuntime();
$box->limit = 100;
$box->offset = 100;
$box->descending = false;

$filtered = array_filter([1, 3, 4], $filter);
foreach ($filtered as $value) {
    echo $value;
}
echo ":";
echo array_reduce([1, 2], $reduce, 0);
echo ":";
$walked = [1, 2];
array_walk($walked, $walk);
echo ":";

$usorted = [1, 3, 2];
usort($usorted, $sort);
foreach ($usorted as $value) {
    echo $value;
}
echo ":";

$uksorted = [1, 3, 2];
uksort($uksorted, $sort);
foreach ($uksorted as $value) {
    echo $value;
}
echo ":";

$uasorted = [1, 3, 2];
uasort($uasorted, $sort);
foreach ($uasorted as $value) {
    echo $value;
}
"#,
    );
    assert_eq!(out, "34:23:11,12,:321:231:321");
}

// --- array_map over heterogeneous (Mixed-element) input arrays ---

/// Verifies every value-callback checker keeps typed closure declarations over an
/// `array`-hinted parameter instead of fabricating integer element arguments.
#[test]
fn test_typed_array_callbacks_over_unknown_element_parameter() {
    let out = compile_and_run(
        r#"<?php
function is_false_value(false $value): bool { return true; }

function exercise(array $values): void {
    $mapped = array_map(static fn(false $value): false => $value, $values);
    echo count($mapped), ":";

    $filtered = array_filter($values, static fn(false $value): bool => true);
    echo count($filtered), ":";

    $walked = $values;
    array_walk($walked, static function (false $value): void { echo "w"; });
    echo ":";

    $recursive = $values;
    array_walk_recursive($recursive, static function (false $value): void { echo "r"; });
    echo ":";

    $reduced = array_reduce(
        $values,
        static fn(int $carry, false $value): int => $carry + 1,
        0,
    );
    echo $reduced, ":";

    $found = array_find($values, static fn(false $value): bool => true);
    echo gettype($found), ":";
    echo array_any($values, "is_false_value"), ":";
    echo array_all($values, static fn(false $value): bool => true), ":";

    $difference = array_udiff(
        $values,
        [false],
        static fn(false $left, false $right): int => 0,
    );
    echo count($difference), ":";

    $intersection = array_uintersect(
        $values,
        [false],
        static fn(false $left, false $right): int => 0,
    );
    echo count($intersection);
}

exercise([false, false]);
"#,
    );
    assert_eq!(out, "2:2:ww:rr:2:boolean:1:1:0:2");
}

/// Verifies boxed declared arrays preserve COW, by-reference writes, actual keys, and recursive
/// leaf order when the callback receives runtime-typed Mixed values.
#[test]
fn test_declared_array_walks_preserve_references_keys_and_cow() {
    let out = compile_and_run(
        r#"<?php
function walk_declared(array $values): void {
    $copy = $values;
    $alias = $values;
    array_walk($values, static function (mixed &$value, mixed $key) use (&$alias): void {
        if ($key === "first") {
            $alias["first"] = 100;
            unset($alias[7]);
        }
        echo gettype($value), "/", gettype($key), "/", $key, ";";
        $value = $value + 10;
    });
    echo $values["first"], ",", $values[7], "|", $copy["first"], ",", $copy[7], "|";
    echo $alias["first"], ",", count($alias), ":";
}

function walk_recursive_declared(array $values): void {
    $copy = $values;
    $alias = $values;
    array_walk_recursive($values, static function (mixed &$value, mixed $key) use (&$alias): void {
        if ($key === "leaf") {
            $alias[9] = 40;
            unset($alias["outer"]);
        }
        echo gettype($value), "/", gettype($key), "/", $key, ";";
        $value = $value + 10;
    });
    echo $values["outer"]["leaf"], ",", $values[9], "|";
    echo $copy["outer"]["leaf"], ",", $copy[9], "|", $alias[9], ",", count($alias);
}

walk_declared(["first" => 1, 7 => 2]);
walk_recursive_declared(["outer" => ["leaf" => 3], 9 => 4]);
"#,
    );
    assert_eq!(
        out,
        "integer/string/first;integer/integer/7;11,12|1,2|100,1:\
         integer/string/leaf;integer/integer/9;13,14|3,4|40,1"
    );
}

/// Verifies the reported repro: array_map with an untyped closure over a heterogeneous
/// array preserves each element (the string element must not coerce to integer 0).
#[test]
fn test_array_map_untyped_closure_over_mixed_array() {
    let out = compile_and_run(
        r#"<?php
$items = [1, "two", 3];
$out = array_map(function ($x) { return $x; }, $items);
foreach ($out as $v) { echo $v . " "; }
"#,
    );
    assert_eq!(out, "1 two 3 ");
}

/// Verifies array_map with an explicit `mixed`-typed closure parameter over a heterogeneous
/// array preserves the runtime type tags of every element.
#[test]
fn test_array_map_mixed_param_closure_preserves_tags() {
    let out = compile_and_run(
        r#"<?php
$out = array_map(function (mixed $x) { return gettype($x); }, [1, "two", 3.5, true, null]);
echo implode(",", $out);
"#,
    );
    assert_eq!(out, "integer,string,double,boolean,NULL");
}

/// Verifies array_map over a heterogeneous array dispatched to a named function with a
/// `mixed` parameter, which routes through the descriptor-backed callback wrapper.
#[test]
fn test_array_map_named_mixed_callback_over_mixed_array() {
    let out = compile_and_run(
        r#"<?php
function passthrough(mixed $x) { return $x; }
$out = array_map("passthrough", [1, "two", 3]);
foreach ($out as $v) { echo $v . " "; }
"#,
    );
    assert_eq!(out, "1 two 3 ");
}

/// Verifies a transforming closure over a heterogeneous array: the boxed Mixed element is
/// usable in string concatenation and the mapped results are correct per PHP semantics.
#[test]
fn test_array_map_mixed_array_string_transform() {
    let out = compile_and_run(
        r#"<?php
$out = array_map(function (mixed $x) { return "<" . $x . ">"; }, [1, "two", 3]);
foreach ($out as $v) { echo $v . " "; }
"#,
    );
    assert_eq!(out, "<1> <two> <3> ");
}

/// A callback over an `array<mixed>` literal maps through the key-preserving hash path, so the
/// call's checked type must be the boxed container that path answers with, not `array<string>`.
/// Typed as `array<string>`, the mapped hash was read as a list of string slots and
/// `implode()` printed `0` where php prints `t1`.
#[test]
fn test_array_map_over_mixed_literal_string_callback_result_is_a_string() {
    let out = compile_and_run(
        r#"<?php
echo implode(",", array_map(fn($x) => "t".$x, [1]));
echo "|";
echo implode(",", array_map(fn($x) => "t".$x, [1, "two", 3]));
"#,
    );
    assert_eq!(out, "t1|t1,ttwo,t3");
}

/// Root-cause unit test: a closure with a `mixed` parameter that returns the parameter must
/// infer a `mixed` return type, so a string argument survives instead of coercing to int 0.
#[test]
fn test_mixed_param_closure_return_preserves_string() {
    let out = compile_and_run(
        r#"<?php
$c = function (mixed $x) { return $x; };
echo $c("two") . ":" . $c(1);
"#,
    );
    assert_eq!(out, "two:1");
}

/// Verifies the same passthrough closure invoked through the descriptor invoker
/// (`call_user_func`) also preserves a string argument.
#[test]
fn test_mixed_param_closure_via_call_user_func_preserves_string() {
    let out = compile_and_run(
        r#"<?php
$c = function (mixed $x) { return $x; };
echo call_user_func($c, "two") . ":" . call_user_func($c, 1);
"#,
    );
    assert_eq!(out, "two:1");
}

/// Verifies runtime-selected static callable arrays route fixed-return callbacks through descriptors.
/// Verifies `usort` over an array of objects with an explicitly typed comparator:
/// the comparator reads an integer property from each object handle and the array
/// is reordered by that property.
#[test]
fn test_usort_objects_typed_comparator() {
    let out = compile_and_run(
        r#"<?php
class Item { public int $weight; public function __construct(int $w) { $this->weight = $w; } }
$items = [new Item(30), new Item(10), new Item(20)];
usort($items, function (Item $a, Item $b) { return $a->weight <=> $b->weight; });
foreach ($items as $it) { echo $it->weight, ","; }
"#,
    );
    assert_eq!(out, "10,20,30,");
}

/// Verifies `usort` over an array of objects with an *unannotated* comparator:
/// the comparator parameters are typed from the array element so `$a->prop`
/// resolves and the `<=>` comparison reorders the objects correctly.
#[test]
fn test_usort_objects_untyped_comparator() {
    let out = compile_and_run(
        r#"<?php
class Item { public int $weight; public function __construct(int $w) { $this->weight = $w; } }
$items = [new Item(30), new Item(10), new Item(20)];
usort($items, function ($a, $b) { return $a->weight <=> $b->weight; });
foreach ($items as $it) { echo $it->weight, ","; }
"#,
    );
    assert_eq!(out, "10,20,30,");
}

/// Verifies `uasort` over an indexed array of objects: the comparator reorders the
/// object handles by an integer property the same way `usort` does.
#[test]
fn test_uasort_objects() {
    let out = compile_and_run(
        r#"<?php
class Item { public int $weight; public function __construct(int $w) { $this->weight = $w; } }
$items = [new Item(30), new Item(10), new Item(20)];
uasort($items, fn ($a, $b) => $a->weight <=> $b->weight);
foreach ($items as $it) { echo $it->weight, ","; }
"#,
    );
    assert_eq!(out, "10,20,30,");
}

/// Verifies dynamic static callable arrays across fixed-callback array helpers.
#[test]
fn test_dynamic_static_callable_array_variable_fixed_callback_runtimes() {
    let out = compile_and_run(
        r#"<?php
class DynamicStaticCallbackRuntime {
    public static function keep($value): bool {
        return $value > 2;
    }

    public static function add($carry, $item): int {
        return $carry + $item + 10;
    }

    public static function show($item): void {
        echo $item + 10;
        echo ",";
    }

    public static function compare($a, $b): int {
        return $b - $a;
    }
}

$class = "DynamicStaticCallbackRuntime";
$method = "keep";
$filter = [$class, $method];
$method = "add";
$reduce = [$class, $method];
$method = "show";
$walk = [$class, $method];
$method = "compare";
$sort = [$class, $method];

$filtered = array_filter([1, 3, 4], $filter);
foreach ($filtered as $value) {
    echo $value;
}
echo ":";
echo array_reduce([1, 2], $reduce, 0);
echo ":";
$walked = [1, 2];
array_walk($walked, $walk);
echo ":";

$usorted = [1, 3, 2];
usort($usorted, $sort);
foreach ($usorted as $value) {
    echo $value;
}
echo ":";

$uksorted = [1, 3, 2];
uksort($uksorted, $sort);
foreach ($uksorted as $value) {
    echo $value;
}
echo ":";

$uasorted = [1, 3, 2];
uasort($uasorted, $sort);
foreach ($uasorted as $value) {
    echo $value;
}
"#,
    );
    assert_eq!(out, "34:23:11,12,:321:231:321");
}

/// Verifies array_walk_recursive() visits the leaf values of a nested indexed array
/// depth-first, invoking the callback on each scalar leaf.
/// Fixture: [[1,2],[3,4]] → leaves 1,2,3,4 in order.
#[test]
fn test_array_walk_recursive_indexed() {
    let out = compile_and_run(
        r#"<?php
function show($x) { echo $x; echo ","; }
$a = [[1, 2], [3, 4]];
array_walk_recursive($a, "show");
"#,
    );
    assert_eq!(out, "1,2,3,4,");
}

/// Verifies array_walk_recursive() descends into nested associative arrays and visits
/// the leaf values in insertion order.
/// Fixture: {g1:{a:1,b:2}, g2:{c:3}} → leaves 1,2,3.
#[test]
fn test_array_walk_recursive_assoc() {
    let out = compile_and_run(
        r#"<?php
function p($x) { echo $x; echo ";"; }
$a = ["g1" => ["a" => 1, "b" => 2], "g2" => ["c" => 3]];
array_walk_recursive($a, "p");
"#,
    );
    assert_eq!(out, "1;2;3;");
}

/// Verifies array_walk_recursive() recurses through three levels of nesting.
/// Fixture: [[[1,2]],[[3]]] → leaves 1,2,3.
#[test]
fn test_array_walk_recursive_deep() {
    let out = compile_and_run(
        r#"<?php
function q($x) { echo $x; }
$a = [[[1, 2]], [[3]]];
array_walk_recursive($a, "q");
"#,
    );
    assert_eq!(out, "123");
}

/// Verifies array_walk_recursive() is callable case-insensitively, matching PHP builtin name rules.
/// Fixture: mixed-case spelling over a nested indexed array.
#[test]
fn test_array_walk_recursive_case_insensitive() {
    let out = compile_and_run(
        r#"<?php
function r($x) { echo $x; }
$a = [[1], [2]];
Array_Walk_Recursive($a, "r");
"#,
    );
    assert_eq!(out, "12");
}

/// Verifies array_find() (PHP 8.4) returns the first element satisfying the predicate.
/// Fixture: first element > 2 in [1,2,3,4] is 3.
#[test]
fn test_array_find_returns_first_match() {
    let out = compile_and_run(
        r#"<?php
function gt2($x) { return $x > 2; }
echo array_find([1, 2, 3, 4], "gt2");
"#,
    );
    assert_eq!(out, "3");
}

/// Verifies array_find() returns null when no element satisfies the predicate.
/// Fixture: no element > 2 in [1,2]; the boxed null compares equal to null.
#[test]
fn test_array_find_returns_null_when_absent() {
    let out = compile_and_run(
        r#"<?php
function gt2($x) { return $x > 2; }
$r = array_find([1, 2], "gt2");
echo ($r === null) ? "null" : "value";
"#,
    );
    assert_eq!(out, "null");
}

/// Verifies array_find() works with a closure predicate.
/// Fixture: first element >= 10 in [5,10,15] is 10.
#[test]
fn test_array_find_closure() {
    let out = compile_and_run(
        r#"<?php
$r = array_find([5, 10, 15], fn($x) => $x >= 10);
echo $r;
"#,
    );
    assert_eq!(out, "10");
}

/// Verifies array_any() (PHP 8.4) returns true iff some element satisfies the predicate.
/// Fixture: [1,2,3] has an element > 2 (true); [1,2] does not (false).
#[test]
fn test_array_any() {
    let out = compile_and_run(
        r#"<?php
function gt2($x) { return $x > 2; }
echo array_any([1, 2, 3], "gt2") ? "y" : "n";
echo array_any([1, 2], "gt2") ? "y" : "n";
"#,
    );
    assert_eq!(out, "yn");
}

/// Verifies array_all() (PHP 8.4) returns true iff every element satisfies the predicate.
/// Fixture: all of [1,2,3] are positive (true); [1,-2,3] is not all positive (false).
#[test]
fn test_array_all() {
    let out = compile_and_run(
        r#"<?php
function is_positive($x) { return $x > 0; }
echo array_all([1, 2, 3], "is_positive") ? "y" : "n";
echo array_all([1, -2, 3], "is_positive") ? "y" : "n";
"#,
    );
    assert_eq!(out, "yn");
}

/// Verifies array_any() / array_all() walk keyed arrays and gradual values holding an array, and
/// hand the predicate the key as its second argument, as php does.
#[test]
fn test_array_any_all_keyed_and_gradual_arrays() {
    let out = compile_and_run(
        r#"<?php
$list = [3, 5, 8];
var_dump(array_any($list, fn ($v, $k) => $k === 2), array_all($list, fn ($v, $k) => $k < 3));
$map = ['a' => 'x', 'b' => 'yy'];
var_dump(array_any($map, fn ($v, $k) => $k === 'b' && strlen($v) === 2), array_all($map, fn ($v) => is_string($v)));
function files($key) { return $key === 'none' ? null : ($key === 'one' ? 'f' : ['f', 'g']); }
function hasFile($key) {
    if (! is_array($files = files($key))) {
        $files = [$files];
    }
    return array_any($files, fn ($file) => $file === 'g');
}
var_dump(hasFile('none'), hasFile('one'), hasFile('many'));
var_dump(array_any([], fn () => true), array_all([], fn () => false));
"#,
    );
    assert_eq!(
        out,
        "bool(true)\nbool(true)\nbool(true)\nbool(true)\nbool(false)\nbool(false)\nbool(true)\nbool(false)\nbool(true)\n"
    );
}

/// Verifies php 8.4's array_find() / array_find_key() over keyed arrays, compiled and inside
/// eval(), and array_any() / array_all() inside eval(): the predicate sees the value and the key.
/// Laravel's interpreted `Arr::first()` calls array_find_key(), which eval did not know at all.
#[test]
fn test_array_find_and_find_key_compiled_and_interpreted() {
    let out = compile_and_run(
        r#"<?php
$a = ['x' => 1, 'y' => 20, 'z' => 30];
var_dump(array_find_key($a, fn ($v) => $v > 10));
var_dump(array_find($a, fn ($v, $k) => $k === 'z'));
var_dump(array_find_key([1, 2], fn ($v) => $v > 5));
var_dump(array_find([3, 4], fn ($v) => $v % 2 === 0));
eval('var_dump(array_find_key(["a" => 1, "b" => 2], fn ($v, $k) => $v === 2));
var_dump(array_find(["a" => 1, "b" => 2], fn ($v) => $v > 5));
var_dump(array_find(["a" => 1, "b" => 2], fn ($v, $k) => $k === "b"));
var_dump(array_any(["a" => 1, "b" => 2], fn ($v, $k) => $k === "b"));
var_dump(array_all([2, 4], fn ($v) => $v % 2 === 0), array_all([], fn () => false));
var_dump(array_any([], fn () => true));');
"#,
    );
    assert_eq!(
        out,
        "string(1) \"y\"\nint(30)\nNULL\nint(4)\nstring(1) \"b\"\nNULL\nint(2)\nbool(true)\nbool(true)\nbool(true)\nbool(false)\n"
    );
}

/// Verifies array_find / array_any / array_all are callable case-insensitively.
/// Fixture: mixed-case spellings over a small numeric array.
#[test]
fn test_array_find_any_all_case_insensitive() {
    let out = compile_and_run(
        r#"<?php
function is_positive($x) { return $x > 0; }
echo Array_Find([3, 6], "is_positive");
echo Array_Any([0, 0], "is_positive") ? "y" : "n";
echo Array_All([1, 2], "is_positive") ? "y" : "n";
"#,
    );
    assert_eq!(out, "3ny");
}

/// Verifies array_udiff() keeps elements of the first array whose comparator never returns 0
/// against any element of the second array.
/// Fixture: udiff([1,2,3,4], [2,4]) with a numeric comparator keeps 1 and 3.
#[test]
fn test_array_udiff_string_comparator() {
    let out = compile_and_run(
        r#"<?php
function cmp($a, $b) { return $a - $b; }
$r = array_udiff([1, 2, 3, 4], [2, 4], "cmp");
foreach ($r as $v) { echo $v; }
"#,
    );
    assert_eq!(out, "13");
}

/// Verifies array_uintersect() keeps elements of the first array that compare equal to some
/// element of the second array.
/// Fixture: uintersect([1,2,3,4], [2,4]) keeps 2 and 4.
#[test]
fn test_array_uintersect_string_comparator() {
    let out = compile_and_run(
        r#"<?php
function cmp($a, $b) { return $a - $b; }
$r = array_uintersect([1, 2, 3, 4], [2, 4], "cmp");
foreach ($r as $v) { echo $v; }
"#,
    );
    assert_eq!(out, "24");
}

/// Verifies array_udiff() works with a non-capturing closure (spaceship) comparator.
/// Fixture: udiff([5,10,15], [10]) keeps 5 and 15.
#[test]
fn test_array_udiff_closure_comparator() {
    let out = compile_and_run(
        r#"<?php
$r = array_udiff([5, 10, 15], [10], fn($a, $b) => $a <=> $b);
foreach ($r as $v) { echo $v; echo ","; }
"#,
    );
    assert_eq!(out, "5,15,");
}

/// Verifies array_udiff() / array_uintersect() result sizes and case-insensitive calls.
/// Fixture: udiff keeps 2 of 4; uintersect keeps 2 of 4.
#[test]
fn test_array_udiff_uintersect_case_insensitive() {
    let out = compile_and_run(
        r#"<?php
function cmp($a, $b) { return $a - $b; }
echo count(Array_Udiff([1, 2, 3, 4], [2, 4], "cmp"));
echo count(Array_Uintersect([1, 2, 3, 4], [2, 4], "cmp"));
"#,
    );
    assert_eq!(out, "22");
}

// --- array_map() over ASSOCIATIVE sources (`__rt_hash_map`) ---
//
// php-src's single-array `array_map()` PRESERVES string keys. Before `__rt_hash_map` existed the
// checker rejected an associative second argument outright with
// `array_map() second argument must be array`, so every fixture below used to be a compile error.
// The sources come from a FUNCTION RETURN rather than a literal because a literal associative
// array is const-folded, which hid the defect and would hide a regression the same way.

/// Verifies `array_map()` over a `string => string` hash keeps the source keys.
/// Fixture: `["a" => "p", "b" => "q"]` mapped through a suffixing closure.
#[test]
fn test_array_map_assoc_string_values_preserves_keys() {
    let out = compile_and_run(
        r#"<?php
function build(): array { return ["a" => "p", "b" => "q"]; }
$m = array_map(function (string $s): string { return $s . "!"; }, build());
foreach ($m as $k => $v) { echo $k, "=", $v, ";"; }
"#,
    );
    assert_eq!(out, "a=p!;b=q!;");
}

/// A descriptor callback's transient string remains live after later string operations reuse scratch storage.
#[test]
fn test_array_map_assoc_descriptor_string_result_owns_bytes() {
    let out = compile_and_run_with_heap_debug(r#"<?php
$source = ["A" => chr(233)];
$mapped = array_map(fn($value) => bin2hex($value), $source);
echo bin2hex($mapped["A"]), "|", $mapped["A"];
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "6539|e9");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies `array_map()` over a `string => int` hash keeps the source keys.
/// Fixture: `["a" => 1, "b" => 2]` doubled through an arrow function.
#[test]
fn test_array_map_assoc_int_values_preserves_keys() {
    let out = compile_and_run(
        r#"<?php
function build(): array { return ["a" => 1, "b" => 2]; }
$m = array_map(fn (int $n): int => $n * 2, build());
foreach ($m as $k => $v) { echo $k, "=", $v, ";"; }
"#,
    );
    assert_eq!(out, "a=2;b=4;");
}

/// Verifies `array_map()` over an INTEGER-keyed hash keeps those integer keys.
/// Fixture: `[5 => "x", 7 => "y"]` stays keyed by 5 and 7, not reindexed to 0 and 1.
#[test]
fn test_array_map_assoc_int_keys_are_not_reindexed() {
    let out = compile_and_run(
        r#"<?php
function build(): array { return [5 => "x", 7 => "y"]; }
$m = array_map(function (string $s): string { return $s . "!"; }, build());
foreach ($m as $k => $v) { echo $k, "=", $v, ";"; }
"#,
    );
    assert_eq!(out, "5=x!;7=y!;");
}

/// Verifies the callback may change the VALUE type while the keys survive unchanged.
/// Fixture: a `string => string` hash mapped to `string => int` through strlen().
#[test]
fn test_array_map_assoc_callback_may_change_the_value_type() {
    let out = compile_and_run(
        r#"<?php
function build(): array { return ["a" => "xx", "b" => "yyy"]; }
$m = array_map(function (string $s): int { return strlen($s); }, build());
foreach ($m as $k => $v) { echo $k, "=", $v, ";"; }
"#,
    );
    assert_eq!(out, "a=2;b=3;");
}

/// Verifies a CAPTURING closure reaches `__rt_hash_map` through its callback environment.
/// Fixture: the captured suffix is appended to every value of a `string => string` hash.
#[test]
fn test_array_map_assoc_capturing_closure() {
    let out = compile_and_run(
        r#"<?php
function build(): array { return ["a" => "p", "b" => "q"]; }
function go(string $sfx): array {
    $f = function (string $s) use ($sfx): string { return $s . $sfx; };
    return array_map($f, build());
}
foreach (go("-Z") as $k => $v) { echo $k, "=", $v, ";"; }
"#,
    );
    assert_eq!(out, "a=p-Z;b=q-Z;");
}

/// Verifies a callable-array (static method) callback works over an associative source.
/// Fixture: `['T', 'up']` applied to a `string => string` hash.
#[test]
fn test_array_map_assoc_static_method_callable_array() {
    let out = compile_and_run(
        r#"<?php
class T { public static function up(string $s): string { return $s . "*"; } }
function build(): array { return ["a" => "p", "b" => "q"]; }
foreach (array_map(['T', 'up'], build()) as $k => $v) { echo $k, "=", $v, ";"; }
"#,
    );
    assert_eq!(out, "a=p*;b=q*;");
}

/// Verifies an empty associative source maps to an empty array without entering the loop body.
/// Fixture: a hash emptied by unset() before the map.
#[test]
fn test_array_map_assoc_empty_source() {
    let out = compile_and_run(
        r#"<?php
function build(): array { $a = ["a" => 1]; unset($a["a"]); return $a; }
echo count(array_map(function (int $n): int { return $n; }, build()));
"#,
    );
    assert_eq!(out, "0");
}

/// Verifies an untyped arrow-function predicate passed to `array_filter` inherits the
/// indexed array's `string` element type, so `strlen()` in its body compiles and runs.
#[test]
fn test_array_filter_untyped_closure_param_inherits_string_element() {
    let out = compile_and_run(
        r#"<?php
$w = ["banana", "apple", "fig"];
$r = array_filter($w, fn($v) => strlen($v) > 3);
echo implode(",", $r);
"#,
    );
    assert_eq!(out, "banana,apple");
}

/// Verifies an untyped arrow-function callback passed to `array_map` inherits the indexed
/// array's `string` element type.
#[test]
fn test_array_map_untyped_closure_param_inherits_string_element() {
    let out = compile_and_run(
        r#"<?php
$w = ["banana", "apple"];
$r = array_map(fn($v) => strtoupper($v), $w);
echo implode(",", $r);
"#,
    );
    assert_eq!(out, "BANANA,APPLE");
}

// --- usort over indexed string arrays (16-byte descriptor slots) ---

/// Verifies the audit repro: an untyped arrow-function comparator passed to `usort`
/// inherits the indexed array's `string` element type and the backend reorders the
/// 16-byte string descriptor slots through `__rt_usort_str`.
#[test]
fn test_usort_string_array_untyped_arrow_comparator() {
    let out = compile_and_run(
        r#"<?php
$words = ["banana", "apple"];
usort($words, fn($a, $b) => strlen($a) <=> strlen($b));
echo implode(",", $words);
"#,
    );
    assert_eq!(out, "apple,banana");
}

/// Verifies `usort` orders a string array alphabetically through a `strcmp()` comparator.
#[test]
fn test_usort_string_array_strcmp_ascending() {
    let out = compile_and_run(
        r#"<?php
$w = ["pear", "apple", "fig", "banana", "date"];
usort($w, fn($a, $b) => strcmp($a, $b));
echo implode("|", $w);
"#,
    );
    assert_eq!(out, "apple|banana|date|fig|pear");
}

/// Verifies a reversed `strcmp()` comparator produces descending string order.
#[test]
fn test_usort_string_array_strcmp_descending() {
    let out = compile_and_run(
        r#"<?php
$w = ["pear", "fig", "banana", "date"];
usort($w, fn($a, $b) => strcmp($b, $a));
echo implode(",", $w);
"#,
    );
    assert_eq!(out, "pear,fig,date,banana");
}

/// Verifies the string sort is stable like PHP 8's `usort`: elements the comparator
/// reports equal keep their original relative order.
#[test]
fn test_usort_string_array_is_stable_for_equal_elements() {
    let out = compile_and_run(
        r#"<?php
$w = ["bb", "aa", "c", "dd", "e"];
usort($w, fn($a, $b) => strlen($a) <=> strlen($b));
echo implode(",", $w);
"#,
    );
    assert_eq!(out, "c,e,bb,aa,dd");
}

/// Verifies `usort` renumbers a string array's keys from zero, matching PHP.
#[test]
fn test_usort_string_array_reindexes_keys() {
    let out = compile_and_run(
        r#"<?php
$w = ["zeta", "alpha", "mid"];
usort($w, fn($a, $b) => strcmp($a, $b));
foreach ($w as $k => $v) { echo $k, "=", $v, ";"; }
"#,
    );
    assert_eq!(out, "0=alpha;1=mid;2=zeta;");
}

/// Verifies a single-element string array survives `usort` unchanged.
#[test]
fn test_usort_string_array_single_element() {
    let out = compile_and_run(
        r#"<?php
$w = ["only"];
usort($w, fn($a, $b) => strcmp($a, $b));
echo count($w), "|", implode(",", $w);
"#,
    );
    assert_eq!(out, "1|only");
}

/// Verifies an empty string array is a no-op for `usort`.
/// Fixture: `array_pop()` empties a string array so the element type stays `string`.
#[test]
fn test_usort_string_array_empty() {
    let out = compile_and_run(
        r#"<?php
function empties(): array { $w = ["a"]; array_pop($w); return $w; }
$w = empties();
usort($w, fn($a, $b) => strcmp($a, $b));
echo count($w), "|", implode(",", $w);
"#,
    );
    assert_eq!(out, "0|");
}

/// Verifies empty-string elements sort correctly, guarding the zero-length descriptor.
#[test]
fn test_usort_string_array_with_empty_string_element() {
    let out = compile_and_run(
        r#"<?php
$w = ["", "bb", "a"];
usort($w, fn($a, $b) => strlen($a) <=> strlen($b));
echo "[", implode("|", $w), "]";
"#,
    );
    assert_eq!(out, "[|a|bb]");
}

/// Verifies a string-literal comparator name resolves to a user function for string sorts.
#[test]
fn test_usort_string_array_named_function_comparator() {
    let out = compile_and_run(
        r#"<?php
function cmp_len(string $a, string $b): int { return strlen($a) <=> strlen($b); }
$w = ["xxx", "y", "zz"];
usort($w, 'cmp_len');
echo implode(",", $w);
"#,
    );
    assert_eq!(out, "y,zz,xxx");
}

/// Verifies a runtime string variable naming the comparator dispatches through the
/// string-callback descriptor path for a string receiver.
#[test]
fn test_usort_string_array_runtime_string_comparator() {
    let out = compile_and_run(
        r#"<?php
function cmp_len(string $a, string $b): int { return strlen($a) <=> strlen($b); }
$name = "cmp_len";
$w = ["xxx", "y", "zz"];
usort($w, $name);
echo implode(",", $w);
"#,
    );
    assert_eq!(out, "y,zz,xxx");
}

/// Verifies a `callable`-typed variable holding a closure sorts a string array through
/// the descriptor-callback runtime path.
#[test]
fn test_usort_string_array_callable_variable_comparator() {
    let out = compile_and_run(
        r#"<?php
$cb = fn(string $a, string $b): int => strcmp($a, $b);
$w = ["c", "a", "b"];
usort($w, $cb);
echo implode(",", $w);
"#,
    );
    assert_eq!(out, "a,b,c");
}

/// Verifies a closure comparator with a `use` capture reaches the string sorter with its
/// capture environment intact.
#[test]
fn test_usort_string_array_closure_capture_comparator() {
    let out = compile_and_run(
        r#"<?php
$dir = -1;
$w = ["a", "c", "b"];
usort($w, function (string $x, string $y) use ($dir): int { return $dir * strcmp($x, $y); });
echo implode(",", $w);
"#,
    );
    assert_eq!(out, "c,b,a");
}

/// Verifies a comparator with an inferred (non-`int`) return type still drives the string
/// sort through the Mixed-return adapter.
#[test]
fn test_usort_string_array_untyped_return_comparator() {
    let out = compile_and_run(
        r#"<?php
$w = ["bbb", "a", "cc"];
usort($w, function (string $a, string $b) { return strlen($a) - strlen($b); });
echo implode(",", $w);
"#,
    );
    assert_eq!(out, "a,cc,bbb");
}

/// Verifies sorting a copy of a string array leaves the original untouched, exercising the
/// copy-on-write split before the in-place slot permutation.
#[test]
fn test_usort_string_array_copy_on_write_split() {
    let out = compile_and_run(
        r#"<?php
$words = ["banana", "apple", "cherry", "fig"];
usort($words, fn($a, $b) => strcmp($a, $b));
$copy = $words;
usort($copy, fn($a, $b) => strlen($a) <=> strlen($b));
echo implode(",", $copy), "/", implode(",", $words);
"#,
    );
    assert_eq!(out, "fig,apple,banana,cherry/apple,banana,cherry,fig");
}

/// Verifies a static-method first-class callable comparator sorts a string array through
/// the two-string callback wrapper ABI.
#[test]
fn test_usort_string_array_static_method_comparator() {
    let out = compile_and_run(
        r#"<?php
class Cmp { public static function byStr(string $a, string $b): int { return strcmp($a, $b); } }
$w = ["c", "a", "b"];
usort($w, Cmp::byStr(...));
echo implode(",", $w);
"#,
    );
    assert_eq!(out, "a,b,c");
}

/// Verifies an instance-method first-class callable comparator sorts a string array with
/// the captured receiver reaching the method body.
#[test]
fn test_usort_string_array_instance_method_comparator() {
    let out = compile_and_run(
        r#"<?php
class Cmp {
    public function __construct(private int $dir) {}
    public function cmp(string $a, string $b): int { return $this->dir * strcmp($a, $b); }
}
$o = new Cmp(-1);
$w = ["a", "c", "b", "d"];
usort($w, $o->cmp(...));
echo implode(",", $w);
"#,
    );
    assert_eq!(out, "d,c,b,a");
}

/// Verifies typed first-class-callable callbacks over Mixed elements compile through the
/// inline argument adapter, which must be minted as a real symbol for `label_global()`.
#[test]
fn test_first_class_callable_callbacks_adapt_mixed_elements() {
    let out = compile_and_run(
        r#"<?php
function cmp(int $a, int $b): int { return $a <=> $b; }
function dbl(int $x): int { return $x * 2; }
function mk(): array { return [3, "1", 2]; }
$a = mk();
usort($a, cmp(...));
echo json_encode($a), "\n";
$b = [3, "1", 2];
usort($b, cmp(...));
echo json_encode($b), "\n";
echo json_encode(array_map(dbl(...), mk())), "\n";
"#,
    );
    assert_eq!(out, "[\"1\",2,3]\n[\"1\",2,3]\n[6,2,4]\n");
}

// --- array_reduce over indexed string arrays (16-byte descriptor slots) ---

/// Verifies `array_reduce()` folds an indexed string array into an integer accumulator,
/// with the untyped arrow-function parameters typed from the array element.
#[test]
fn test_array_reduce_string_array_untyped_arrow_callback() {
    let out = compile_and_run(
        r#"<?php
$w = ["a", "bb", "ccc"];
echo array_reduce($w, fn($c, $v) => $c + strlen($v), 0);
"#,
    );
    assert_eq!(out, "6");
}

/// Verifies a string-literal callback name folds a string array through the runtime helper.
#[test]
fn test_array_reduce_string_array_named_function_callback() {
    let out = compile_and_run(
        r#"<?php
function acc(int $c, string $v): int { return $c + strlen($v); }
$w = ["a", "bb", "ccc"];
echo array_reduce($w, 'acc', 0);
"#,
    );
    assert_eq!(out, "6");
}

/// Verifies a runtime string variable naming the callback dispatches through the
/// string-callback descriptor path for a string source array.
#[test]
fn test_array_reduce_string_array_runtime_string_callback() {
    let out = compile_and_run(
        r#"<?php
function acc(int $c, string $v): int { return $c + strlen($v); }
$n = "acc";
$w = ["a", "bb", "ccc"];
echo array_reduce($w, $n, 0);
"#,
    );
    assert_eq!(out, "6");
}

/// Verifies a `callable`-typed variable holding a closure folds a string array through the
/// descriptor-callback runtime path.
#[test]
fn test_array_reduce_string_array_callable_variable_callback() {
    let out = compile_and_run(
        r#"<?php
$cb = fn(int $c, string $v): int => $c + strlen($v);
$w = ["a", "bb", "ccc"];
echo array_reduce($w, $cb, 0);
"#,
    );
    assert_eq!(out, "6");
}

/// Verifies a closure callback with a `use` capture reaches the string-array reducer with
/// its capture environment intact, starting from a non-zero initial accumulator.
#[test]
fn test_array_reduce_string_array_closure_capture_callback() {
    let out = compile_and_run(
        r#"<?php
$mul = 2;
$w = ["a", "bb", "ccc"];
echo array_reduce($w, function (int $c, string $v) use ($mul): int { return $c + $mul * strlen($v); }, 100);
"#,
    );
    assert_eq!(out, "112");
}

/// Verifies an empty string array returns the initial accumulator without calling back.
/// Fixture: `array_pop()` empties a string array so the element type stays `string`.
#[test]
fn test_array_reduce_string_array_empty_returns_initial() {
    let out = compile_and_run(
        r#"<?php
function empties(): array { $w = ["a"]; array_pop($w); return $w; }
echo array_reduce(empties(), fn($c, $v) => $c + strlen($v), 7);
"#,
    );
    assert_eq!(out, "7");
}

/// Verifies a single-element string array folds exactly once, including an empty-string
/// element whose zero-length descriptor must still reach the callback.
#[test]
fn test_array_reduce_string_array_single_empty_string_element() {
    let out = compile_and_run(
        r#"<?php
$w = [""];
echo array_reduce($w, fn($c, $v) => $c + strlen($v) + 1, 0);
"#,
    );
    assert_eq!(out, "1");
}

// --- array_map speaks ONE type: the storage it builds ---
//
// `array_map` used to keep the checker's precise container AND a separate EIR result slot of
// `Mixed`. The value was then a boxed cell wrapping boxed slots while every boundary that quotes
// the CHECKER's type — a return contract, a parameter contract, a property — was told it held an
// int array. Each test below printed a POINTER before that was made one answer, and the same call
// used inside the function printed the right number, which is what hid it.

/// Verifies the reduced case: a mapped array crossing a return boundary, indexed by the caller.
#[test]
fn test_array_map_result_returned_then_indexed() {
    let out = compile_and_run(
        r#"<?php
function c(array $s) { return array_map(fn(int $x): int => $x * $x, $s); }
echo c([1, 2, 3])[0];
"#,
    );
    assert_eq!(out, "1");
}

/// Verifies a DECLARED `: array` return does not reintroduce the boxed cell. The declaration is
/// refined to the inferred element type, so this is the same contract as the inferred form.
#[test]
fn test_array_map_result_returned_through_declared_array_return() {
    let out = compile_and_run(
        r#"<?php
function c(array $s): array { return array_map(fn(int $x): int => $x * $x, $s); }
echo c([1, 2, 3])[2];
"#,
    );
    assert_eq!(out, "9");
}

/// Verifies the result survives a local and two call hops, which is how it reaches most real
/// call sites.
#[test]
fn test_array_map_result_returned_through_a_local_and_two_hops() {
    let out = compile_and_run(
        r#"<?php
function inner(array $s) { $r = array_map(fn(int $x): int => $x + 1, $s); return $r; }
function outer(array $s) { return inner($s); }
echo outer([1, 2, 3])[1];
"#,
    );
    assert_eq!(out, "3");
}

/// Verifies every element of a returned mapped array, not just the first: a boxed slot read as a
/// raw one is wrong at every index, and `count()` stayed right throughout, so only the VALUES
/// catch it.
#[test]
fn test_array_map_result_returned_then_iterated() {
    let out = compile_and_run(
        r#"<?php
function c(array $s) { return array_map(fn(int $x): int => $x * $x, $s); }
$out = "";
foreach (c([1, 2, 3]) as $v) { $out .= $v . ","; }
echo $out, count(c([1, 2, 3]));
"#,
    );
    assert_eq!(out, "1,4,9,3");
}

/// Verifies the result binds to a typed array PARAMETER. The argument boundary quotes the same
/// checker type as the return boundary and was wrong in the same way.
#[test]
fn test_array_map_result_passed_to_an_array_parameter() {
    let out = compile_and_run(
        r#"<?php
function first(array $a): int { return $a[0]; }
function c(array $s) { return array_map(fn(int $x): int => $x * 10, $s); }
echo first(c([4, 5]));
"#,
    );
    assert_eq!(out, "40");
}

/// Verifies the result stores into a declared array PROPERTY. That assignment used to be refused
/// outright — `prop_set assigning PHP type Mixed to H::$items with PHP type Array(Mixed)` — because
/// the value was a boxed cell rather than a container.
#[test]
fn test_array_map_result_stored_into_an_array_property() {
    let out = compile_and_run(
        r#"<?php
class H { public array $items = []; }
$h = new H();
$h->items = array_map(fn(int $x): int => $x * 3, [1, 2]);
echo $h->items[1];
"#,
    );
    assert_eq!(out, "6");
}

/// Verifies a STRING callback naming a user function still crosses a return boundary. This is the
/// shape the second answer existed for: its element ABI is decided by a runtime descriptor, so the
/// result element type stays `Mixed` — and being `Mixed` on BOTH channels is what makes it right.
#[test]
fn test_array_map_string_callback_result_returned_then_indexed() {
    let out = compile_and_run(
        r#"<?php
function twice(int $x): int { return $x * 2; }
function c(array $s) { return array_map('twice', $s); }
echo c([1, 2])[1];
"#,
    );
    assert_eq!(out, "4");
}

/// Verifies a callback return type that CANNOT be narrowed keeps working through the boxed path.
/// `float` is outside the narrowable set on purpose: the descriptor lowering accepts only `Int`,
/// `Bool` and `Str` from the result slot.
#[test]
fn test_array_map_float_callback_result_returned_then_indexed() {
    let out = compile_and_run(
        r#"<?php
function c(array $s) { return array_map(fn(int $x): float => $x / 2, $s); }
echo c([1, 3])[1];
"#,
    );
    assert_eq!(out, "1.5");
}

/// Verifies a callback returning an ARRAY — also outside the narrowable set — survives the return
/// boundary and can be indexed twice.
#[test]
fn test_array_map_nested_array_callback_result_returned_then_indexed() {
    let out = compile_and_run(
        r#"<?php
function c(array $s) { return array_map(fn(int $x): array => [$x, $x + 1], $s); }
echo c([1, 2])[1][1];
"#,
    );
    assert_eq!(out, "3");
}

/// Verifies an ASSOCIATIVE source keeps its keys across the return boundary, which is the
/// key-preserving single-array form php-src implements.
#[test]
fn test_array_map_assoc_result_returned_keeps_keys() {
    let out = compile_and_run(
        r#"<?php
function c(array $s) { return array_map(fn(int $x): int => $x * 2, $s); }
$r = c(['a' => 1, 'b' => 2]);
echo $r['b'];
"#,
    );
    assert_eq!(out, "4");
}

/// Verifies a `callable` parameter carrying the callback still maps and returns correctly: the
/// callback reaches EIR as a descriptor, not as a string, so the element type is the closure's.
#[test]
fn test_array_map_through_a_callable_parameter_returned() {
    let out = compile_and_run(
        r#"<?php
function c(callable $f, array $s) { return array_map($f, $s); }
echo c(fn(int $x): int => $x + 1, [1, 2])[1];
"#,
    );
    assert_eq!(out, "3");
}

/// Verifies a first-class callable as the callback, returned and indexed.
#[test]
fn test_array_map_first_class_callable_result_returned() {
    let out = compile_and_run(
        r#"<?php
function twice(int $x): int { return $x * 2; }
function c(array $s) { return array_map(twice(...), $s); }
echo c([1, 2])[1];
"#,
    );
    assert_eq!(out, "4");
}

/// A container popped out of a nested array unboxes EXACTLY, and must not be refused.
///
/// `array_pop` boxes the element it removes, so an `array<array<int>>` yields a `Mixed` cell
/// whose payload is a real `array<int>` with raw slots — the IR is indistinguishable from the
/// `array_map` shape that used to carry boxed slots, and a static refusal at that boundary
/// rejected this program (found by an external review, which ran it).
///
/// The boundary reads the payload's own value_type tag instead of deciding from the types:
/// raw slots pass, boxed slots fatal. A mutation proves the second half — restoring the
/// two-answer `array_map` makes `echo c([1,2,3])[0]` exit 1 with that fatal, where it used to
/// print a pointer.
///
/// The CONTRACT is written in a doc block rather than as `: array`, and that is not a detail. A
/// bare `array` declaration is now `array<mixed>|array<mixed, mixed>`, a type that names no
/// element at all, so `array_pop` on one is `mixed` and the return is refused — `Function 'last'
/// return type expects array, got mixed` — for this program and for the one that really does
/// return an int. Neither is decidable from that declaration any more, and relaxing the boundary
/// to accept `mixed` was measured and rejected: it compiles `function bad(array $a): array {
/// return array_pop($a); } bad([1, 2])` into a program that prints `int(2)` where php throws a
/// TypeError. A concrete element type is what makes the question answerable, so that is what
/// these two fixtures declare.
#[test]
fn test_popped_container_unboxes_into_a_typed_element_contract() {
    let out = compile_and_run(
        "<?php \
         /** @return array<int> */ \
         function last(array $a) { return array_pop($a); } \
         $r = last([[1, 2], [3, 4]]); \
         echo $r[0], $r[1], count($r);",
    );
    assert_eq!(out, "342");
}

/// The associative form of the same shape: the popped value is a hash with typed values.
#[test]
fn test_shifted_hash_unboxes_into_a_typed_value_contract() {
    let out = compile_and_run(
        "<?php \
         /** @return array<string, int> */ \
         function first(array $a) { return array_shift($a); } \
         $r = first([['a' => 1, 'b' => 2], ['a' => 3]]); \
         echo $r['a'], $r['b'];",
    );
    assert_eq!(out, "12");
}

/// A callback that returns nothing maps to a list of nulls, as php-src does.
///
/// The inline static path builds the result array from the CALLBACK's return type rather than
/// from the checker's answer, so a `void` callback reached `array_push` with a `Void` operand —
/// which has no lowering — and a program php accepts was refused. It now declines the shortcut
/// and takes the ordinary runtime path, which boxes each result.
///
/// Only the first-class-callable-over-a-literal shape took that shortcut: the closure-literal
/// form was always correct, which is what hid it. Found by an external review that ran it.
#[test]
fn test_array_map_with_a_void_callback_yields_nulls() {
    let out = compile_and_run(
        "<?php \
         function nop(int $x): void {} \
         $b = array_map(nop(...), [1, 2]); \
         var_dump($b);",
    );
    assert_eq!(out, "array(2) {\n  [0]=>\n  NULL\n  [1]=>\n  NULL\n}\n");
}

/// The `never` form of the same shape reaches the callback and throws, instead of being refused.
#[test]
fn test_array_map_with_a_never_callback_throws_from_the_callback() {
    let err = compile_and_run_expect_failure(
        "<?php \
         function boom(int $x): never { throw new Exception('no'); } \
         $b = array_map(boom(...), [1, 2]); \
         echo 'unreached';",
    );
    assert!(
        err.contains("Uncaught Exception: no"),
        "expected the callback's own exception, got: {err}"
    );
}

/// `array_filter()` over an ASSOCIATIVE source, which php has always allowed and the compiled
/// path refused outright — the check arm matched `PhpType::Array` only, so the most ordinary
/// associative idiom there is did not compile:
///
/// ```php
/// array_filter(["b" => 2, "a" => 1], fn($x) => $x > 1)
/// ```
///
/// The eval interpreter has supported it all along, key preservation included, so this is the
/// compiled path catching up rather than a new semantic. php drops entries and never renumbers,
/// so every surviving key comes across untouched — which is what `json_encode` shows here and
/// what `implode` would have hidden.
#[test]
fn test_array_filter_over_a_string_keyed_hash_preserves_keys() {
    let out = compile_and_run(
        r#"<?php
$h = ["b" => 2, "a" => 1, "c" => 3];
echo json_encode(array_filter($h, fn($x) => $x > 1)), "|";
$s = ["b" => "yy", "a" => "", "c" => "zz"];
echo json_encode(array_filter($s, fn($x) => $x !== "")), "|";
echo json_encode(array_filter($h, fn($x) => $x > 9)), "|";
echo json_encode(array_filter($h, fn($x) => $x > 0));
"#,
    );
    assert_eq!(
        out,
        "{\"b\":2,\"c\":3}|{\"b\":\"yy\",\"c\":\"zz\"}|[]|{\"b\":2,\"a\":1,\"c\":3}"
    );
}

/// An integer-keyed hash keeps its own keys too, including one built through a gapped variable
/// index — the storage a write the checker cannot bound against the array's length now picks.
#[test]
fn test_array_filter_over_an_integer_keyed_hash_preserves_keys() {
    let out = compile_and_run(
        r#"<?php
$h = [10 => 2, 20 => 1, 30 => 3];
echo json_encode(array_filter($h, fn($x) => $x > 1)), "|";
$rows = [];
foreach ([101, 102, 205] as $id) { $rows[$id] = $id % 2; }
echo json_encode(array_filter($rows, fn($x) => $x === 1));
"#,
    );
    assert_eq!(out, "{\"10\":2,\"30\":3}|{\"101\":1,\"205\":1}");
}

/// The source is only ever READ, and a surviving string value is duplicated rather than shared,
/// so three hundred filters neither corrupt the source nor alias its payloads.
///
/// The heap is deliberately NOT asserted clean here. `array_filter()` leaks its RESULT — three
/// blocks per call on this fixture — and always has, identically on the indexed path and on
/// committed `main`; asserting `clean` would pin a property the builtin has never had. The
/// source's own integrity is what this fixture is for, and a value aliased instead of duplicated
/// would corrupt it as the released results piled up.
#[test]
fn test_array_filter_over_a_hash_leaves_the_source_intact_and_owns_its_values() {
    let out = compile_and_run(
        r#"<?php
$h = ["b" => "yy", "a" => "xx", "c" => "zz"];
$n = 0;
for ($i = 0; $i < 300; $i++) {
    $kept = array_filter($h, fn($x) => $x !== "xx");
    $n += count($kept);
}
echo $n, "|", json_encode($h);
"#,
    );
    assert_eq!(out, "600|{\"b\":\"yy\",\"a\":\"xx\",\"c\":\"zz\"}");
}

/// `array_reduce()` over an ASSOCIATIVE source, which the backend refused outright although the
/// checker never restricted the argument's shape — it reads the element through
/// `array_element_type`, which understands both.
///
/// A hash folds its VALUES the way an indexed array folds its elements, and the answer is a
/// scalar either way, so there is no destination to build and no key to preserve. Insertion order
/// is what the fold follows, which the subtraction here would expose if it did not.
#[test]
fn test_array_reduce_over_a_hash_folds_its_values_in_insertion_order() {
    let out = compile_and_run(
        r#"<?php
$h = ["a" => 1, "b" => 2, "c" => 3];
echo array_reduce($h, fn($c, $x) => $c + $x, 0), "|";
echo array_reduce($h, fn($c, $x) => $c - $x, 100), "|";
$i = [10 => 1, 20 => 2];
echo array_reduce($i, fn($c, $x) => $c + $x, 0), "|";
$empty = [];
$empty["gone"] = 1;
unset($empty["gone"]);
echo array_reduce($empty, fn($c, $x) => $c + $x, 7);
"#,
    );
    assert_eq!(out, "6|94|3|7");
}

/// The same fold over a hash built by a gapped variable index — the storage a write the checker
/// cannot bound against the array's length now picks — and through a capturing closure, whose
/// environment the runtime helper appends only when it is non-null.
#[test]
fn test_array_reduce_over_a_gapped_hash_with_a_capturing_closure() {
    let out = compile_and_run(
        r#"<?php
$rows = [];
foreach ([101, 102, 205] as $id) { $rows[$id] = 1; }
$weight = 10;
echo array_reduce($rows, fn($c, $x) => $c + $x * $weight, 0), "|", count($rows);
"#,
    );
    assert_eq!(out, "30|3");
}

/// `array_filter($h, $cb, 0)` over a hash: the DEFAULT mode written out.
///
/// php passes the value alone for mode 0, which is the two-argument call exactly, so the explicit
/// spelling has to lower the same way. Testing `mode.is_some()` refused it and reported a backend
/// error for a valid program; the mode is read statically now, and an absent operand already
/// answers `Some(0)`, so both spellings are one predicate.
///
/// The non-default modes stay refused — they pass a KEY, whose register shape is independent of
/// the value's — and that refusal is what the second half pins.
#[test]
fn test_array_filter_over_a_hash_accepts_the_explicitly_written_default_mode() {
    let out = compile_and_run(
        r#"<?php
$h = ["a" => 1, "b" => 2, "c" => 3];
$kept = array_filter($h, fn($v) => $v > 1, 0);
echo count($kept), "|", json_encode($kept), "|";
$none = array_filter($h, fn($v) => false, 0);
echo count($none);
"#,
    );
    assert_eq!(out, "2|{\"b\":2,\"c\":3}|0");
}

/// `array_map(null, $a)` is the identity over typed and boxed arrays, and stays copy-on-write.
///
/// The checker typed the identity as a mapped `array<mixed>` while its lowering boxed the result,
/// so `array_map(null, ["direct"])` printed four garbage integers and leaked the box. It now keeps
/// the source's own type and shares the source; a write to the result must not reach the source.
#[test]
fn test_array_map_null_callback_is_the_copy_on_write_identity() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function viaParam(array $items): array { return array_map(null, $items); }
$list = ["direct", "two"];
$map = ["k" => 1, "j" => 2];
for ($i = 0; $i < 30; $i++) {
    $a = array_map(null, $list);
    $b = array_map(null, $map);
    $a[0] = "changed";
    $b["k"] = 9;
    $c = viaParam($list);
}
echo $list[0], "|", $a[0], "|", count($a), "|", $map["k"], "|", $b["k"], "|", implode(",", array_keys($b)), "|", $c[1];
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "direct|changed|2|1|9|k,j|two", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A literal string callback over a runtime-produced array keeps its known string return ABI.
/// The backend previously forced the descriptor wrapper to Mixed while the EIR result remained
/// `array<string>`, producing an unsupported result-element mismatch.
#[test]
fn test_array_map_literal_string_callback_over_runtime_array_keeps_result_type() {
    let out = compile_and_run(
        r#"<?php
function source(): array { return ['ada', 'lin']; }
$mapped = array_map('strtoupper', source());
echo implode(',', $mapped);
"#,
    );
    assert_eq!(out, "ADA,LIN");
}

/// Verifies a statically associative Mixed/Mixed source uses the key-preserving gradual map path.
#[test]
fn test_array_map_assoc_mixed_source_preserves_keys() {
    let out = compile_and_run(
        r#"<?php
function build(): array {
    $values = [];
    $values["first"] = 1;
    $values["second"] = "two";
    return $values;
}
$mapped = array_map(static fn (mixed $value): string => gettype($value), build());
foreach ($mapped as $key => $value) {
    echo $key, "=", $value, ";";
}
"#,
    );
    assert_eq!(out, "first=integer;second=string;");
}

/// Verifies `array_map()` normalizes a runtime-promoted `array<mixed>` to a key-preserving hash.
#[test]
fn test_array_map_promoted_mixed_array_preserves_dynamic_string_key() {
    let out = compile_and_run(
        r#"<?php
$source = $argc > 1 ? 'return "other";' : 'return "service";';
$key = eval($source);
$values = [];
$values[$key] = 41;
$mapped = array_map(static fn (mixed $value): int => $value + 1, $values);
echo $mapped[$key];
"#,
    );
    assert_eq!(out, "42");
}

/// Verifies a gradual source is runtime-validated, preserves indexed and associative keys, and
/// releases its normalized hash after transferring the mapped result into a Mixed cell.
#[test]
fn test_array_map_gradual_runtime_shapes_are_heap_clean() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function mapGradual(callable $callback, mixed $values): mixed {
    return array_map($callback, $values);
}
$callback = static fn (mixed $value): string => gettype($value);
foreach (mapGradual($callback, [1, "x"]) as $key => $value) {
    echo $key, "=", $value, ";";
}
echo "|";
foreach (mapGradual($callback, [2 => "a", "b" => 9]) as $key => $value) {
    echo $key, "=", $value, ";";
}
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "0=integer;1=string;|2=string;b=integer;");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// Verifies user sorting normalizes a Closure stored in a gradual property union.
#[test]
fn test_uasort_accepts_closure_from_gradual_property_union() {
    let out = compile_and_run(
        r#"<?php
class GradualSorter {
    private Closure|int $sort;
    public function __construct() {
        $this->sort = static fn (int $left, int $right): int => $left <=> $right;
    }
    public function sort(array $values): array {
        uasort($values, $this->sort);
        return $values;
    }
}
$sorted = (new GradualSorter())->sort([3, 1, 2]);
foreach ($sorted as $value) { echo $value, ','; }
"#,
    );
    assert_eq!(out, "1,2,3,");
}


/// `array_walk()` with a BY-REFERENCE callback writes back, whether the callback is written inline
/// or held in a variable. The native runtime refused both with `array_walk() callback parameter $v
/// must be passed a variable`; php 8.5.10 prints `2,4,6` for each.
#[test]
fn test_array_walk_by_reference_callback_writes_back() {
    let out = compile_and_run(
        r#"<?php
$a = [1, 2, 3];
array_walk($a, static function (&$v) { $v *= 2; });
echo implode(',', $a), '|';
$double = static function (&$v) { $v *= 2; };
$b = [1, 2, 3];
array_walk($b, $double);
echo implode(',', $b);
"#,
    );
    assert_eq!(out, "2,4,6|2,4,6");
}

/// `array_walk_recursive()` hands the callback the LEAF values and writes a by-reference callback
/// back into the nested arrays. The native runtime read every slot as an integer: the by-value
/// walk printed two box addresses, and the by-reference one left the array untouched.
#[test]
fn test_array_walk_recursive_visits_leaves_and_writes_back() {
    let out = compile_and_run(
        r#"<?php
$a = [1, [2, 3]];
array_walk_recursive($a, static function ($v) { echo $v; });
echo '|';
$b = [1, [2, 3]];
array_walk_recursive($b, static function (&$v) { $v *= 2; });
echo json_encode($b), '|';
$c = ['x' => 1, 'y' => ['z' => 3]];
array_walk_recursive($c, static function ($v, $k) { echo $k, '=', $v, ';'; });
"#,
    );
    assert_eq!(out, "123|[2,[4,6]]|x=1;z=3;");
}

/// The optional third argument reaches the callback as its third parameter, and both walks
/// answer `true`. The contract used to allow exactly two arguments and return `void`.
#[test]
fn test_array_walk_passes_the_extra_argument_and_returns_true() {
    let out = compile_and_run(
        r#"<?php
function withArg($v, $k, $prefix) { echo $prefix, $k, '=', $v, ' '; }
$e = ['x' => 1, 'y' => 2];
array_walk($e, 'withArg', '>');
$n = ['g' => ['a' => 1]];
array_walk_recursive($n, 'withArg', '#');
var_dump(array_walk($e, static function ($v) {}));
"#,
    );
    assert_eq!(out, ">x=1 >y=2 #a=1 bool(true)\n");
}

/// Symfony's `UrlGenerator::doGenerate()` shape: a self-capturing by-reference closure, defined in
/// a FUNCTION, that recurses into objects with a second `array_walk_recursive()` over a local.
/// It exercises three fixes at once -- the walk helper, the untyped by-reference parameter that
/// a narrowing guard re-assigns, and the self-capture read as a value (it used to fatal with
/// `Call to undefined function <dynamic>()`).
#[test]
fn test_array_walk_recursive_self_capturing_caster_in_a_function() {
    let out = compile_and_run(
        r#"<?php
class Holder { public string $a = 'x'; public int $b = 2; }
function run(array $extra): array {
    $out = [];
    $caster = static function (&$v) use (&$caster, &$out) {
        if (\is_object($v)) {
            $vars = get_object_vars($v);
            array_walk_recursive($vars, $caster);
            $v = $vars;
        }
        $out[] = $v;
    };
    array_walk_recursive($extra, $caster);
    return $out;
}
echo json_encode(run(['k' => 'v', 'o' => new Holder()]));
"#,
    );
    assert_eq!(out, r#"["v","x",2,{"a":"x","b":2}]"#);
}

/// Verifies php's user-comparator set functions in compiled code and in eval().
///
/// `array_udiff_assoc()` and its seven siblings did not exist at all, and the interpreter had
/// none of the family (nor `array_diff_assoc()`/`array_intersect_assoc()`). Symfony's
/// `UrlGenerator::doGenerate()` calls `array_udiff_assoc()` for every generated URL, so every
/// Twig page of the Symfony demo died on its first `path()`. Expected output is php 8.5.10's.
#[test]
fn test_user_comparator_set_functions_match_php() {
    let out = compile_and_run(
        r#"<?php
$a = ['a' => 'green', 'b' => 'brown', 'c' => 'blue', 'red', 10 => 'x'];
$b = ['a' => 'GREEN', 'B' => 'brown', 'yellow', 'red', 11 => 'x'];
$c = ['A' => 'green', 'c' => 'Blue'];
$vcmp = fn ($x, $y) => strcasecmp((string) $x, (string) $y);
$kcmp = fn ($x, $y) => strcasecmp((string) $x, (string) $y);
echo json_encode(array_udiff_assoc($a, $b, $vcmp)), "\n";
echo json_encode(array_udiff_uassoc($a, $b, $vcmp, $kcmp)), "\n";
echo json_encode(array_diff_ukey($a, $b, $kcmp)), "\n";
echo json_encode(array_diff_uassoc($a, $b, $c, $kcmp)), "\n";
echo json_encode(array_uintersect_assoc($a, $b, $vcmp)), "\n";
echo json_encode(array_uintersect_uassoc($a, $b, $vcmp, $kcmp)), "\n";
echo json_encode(array_intersect_ukey($a, $b, $c, $kcmp)), "\n";
echo json_encode(array_intersect_uassoc($a, $b, $kcmp)), "\n";
eval('
$a = ["a" => "green", "b" => "brown", "c" => "blue", "red", 10 => "x"];
$b = ["a" => "GREEN", "B" => "brown", "yellow", "red", 11 => "x"];
$c = ["A" => "green", "c" => "Blue"];
$vcmp = fn ($x, $y) => strcasecmp((string) $x, (string) $y);
echo json_encode(array_udiff_assoc($a, $b, $vcmp)), "\n";
echo json_encode(array_udiff_uassoc($a, $b, $vcmp, "strcasecmp")), "\n";
echo json_encode(array_diff_ukey($a, $b, "strcasecmp")), "\n";
echo json_encode(array_intersect_ukey($a, $b, $c, "strcasecmp")), "\n";
echo json_encode(array_diff_assoc($a, $b)), json_encode(array_intersect_assoc($a, $b)), "\n";
echo json_encode(array_udiff([1, 5, 3], [3], fn ($x, $y) => $x <=> $y)), "\n";
echo json_encode(array_uintersect([1, 5, 3], [3, 1], fn ($x, $y) => $x <=> $y)), "\n";
');
"#,
    );
    assert_eq!(
        out,
        concat!(
            "{\"b\":\"brown\",\"c\":\"blue\",\"0\":\"red\",\"10\":\"x\"}\n",
            "{\"c\":\"blue\",\"0\":\"red\",\"10\":\"x\"}\n",
            "{\"c\":\"blue\",\"10\":\"x\"}\n",
            "{\"c\":\"blue\",\"0\":\"red\",\"10\":\"x\"}\n",
            "{\"a\":\"green\"}\n",
            "{\"a\":\"green\",\"b\":\"brown\"}\n",
            "{\"a\":\"green\"}\n",
            "{\"b\":\"brown\"}\n",
            "{\"b\":\"brown\",\"c\":\"blue\",\"0\":\"red\",\"10\":\"x\"}\n",
            "{\"c\":\"blue\",\"0\":\"red\",\"10\":\"x\"}\n",
            "{\"c\":\"blue\",\"10\":\"x\"}\n",
            "{\"a\":\"green\"}\n",
            "{\"a\":\"green\",\"b\":\"brown\",\"c\":\"blue\",\"0\":\"red\",\"10\":\"x\"}[]\n",
            "[1,5]\n",
            "{\"0\":1,\"2\":3}\n",
        )
    );
}

/// `preg_quote` named by a string is an `array_map` callback like `trim`: Symfony's console
/// quotes each segment of an abbreviated command name this way, and the call fataled with
/// "callback string does not name a supported callable" on every unknown command.
#[test]
fn test_array_map_preg_quote_string_callback() {
    let out = compile_and_run(
        r#"<?php
class App {
    public function expr(string $name): string {
        return implode('[^:]*:', array_map('preg_quote', explode(':', $name))) . '[^:]*';
    }
}
echo (new App)->expr('no:such.command'), "|", implode(',', array_map('preg_quote', ['a.b', 'c'])), "\n";
"#,
    );
    assert_eq!(out, "no[^:]*:such\\.command[^:]*|a\\.b,c\n");
}

/// `ord` and `chr` named by a string: symfony/polyfill-intl-idn decodes punycode with
/// `array_map('ord', str_split($input))`, which fataled with "callback string does not name a
/// supported callable" and dragged the whole runtime-name table into that one site.
#[test]
fn test_array_map_ord_and_chr_string_callbacks() {
    let out = compile_and_run(
        r#"<?php
function dec(string $s): array { return array_map('ord', str_split($s)); }
function enc(array $a): string { return implode('', array_map('chr', $a)); }
$b = dec("héllo");
echo json_encode($b), "|", enc($b), "|";
$f = 'ord';
echo $f('A'), "|", implode('', array_map('chr', json_decode('[65, 66]'))), "\n";
"#,
    );
    assert_eq!(out, "[104,195,169,108,108,111]|héllo|65|AB\n");
}

/// A walk callback that declares fewer parameters than the synthesized three ignores the
/// surplus userdata argument, as php does, whatever the callback's shape (name, first-class
/// callable, variable).
#[test]
fn test_array_walk_extra_argument_ignored_by_short_named_callbacks() {
    let out = compile_and_run(
        r#"<?php
function two($v, $k) { echo $k, '=', $v, ' '; }
function one($v) { echo $v, ' '; }
$e = ['x' => 1, 'y' => 2];
array_walk($e, 'two', '>');
array_walk($e, 'one', '>');
array_walk($e, two(...), '>');
$cb = 'one';
array_walk($e, $cb, '>');
$n = ['g' => ['a' => 1]];
array_walk_recursive($n, 'two', '#');
"#,
    );
    assert_eq!(out, "x=1 y=2 1 2 x=1 y=2 1 2 a=1 ");
}

/// A pure `(int) -> bool` predicate filters a packed int array through the direct helper:
/// keys are preserved, values stay raw ints, and a capturing predicate falls back to the
/// generic descriptor path with the same answers.
#[test]
fn test_array_filter_direct_int_predicate_preserves_keys() {
    let out = compile_and_run(
        r#"<?php
$a = range(1, 10);
$b = array_filter($a, fn($x) => $x % 2 === 0);
echo count($b), "|", implode(",", $b), "|";
foreach ($b as $k => $v) { echo $k, ":", $v, ","; }
$k = 3;
$c = array_filter($a, fn($x) => $x % $k === 0);
echo count($c), "|", implode(",", $c), "\n";
"#,
    );
    assert_eq!(out, "5|2,4,6,8,10|1:2,3:4,5:6,7:8,9:10,3|3,6,9\n");
}

/// A typed `(int, int): int` reducer runs through the direct raw-accumulator helper, while an
/// untyped reducer and an empty source keep the generic path and the initial value.
#[test]
fn test_array_reduce_direct_typed_int_and_generic_fallback() {
    let out = compile_and_run(
        r#"<?php
$a = range(1, 10);
echo array_reduce($a, fn(int $c, int $x): int => $c + $x, 0), "|",
     array_reduce($a, fn(int $c, int $x): int => $c + $x, 100), "|",
     array_reduce([], fn(int $c, int $x): int => $c + $x, 7), "|",
     array_reduce($a, fn($c, $x) => $c + $x, 0), "|",
     array_reduce($a, fn(int $c, int $x): int => $c * $x, 1), "\n";
"#,
    );
    assert_eq!(out, "55|155|7|55|3628800\n");
}

/// The specialized reducer's overflow path still throws PHP's catchable TypeError, and the
/// thrown exception unwinds through the direct helper without leaking or swallowing it.
#[test]
fn test_array_reduce_typed_int_overflow_is_a_catchable_type_error() {
    let out = compile_and_run(
        r#"<?php
$f = fn(int $c, int $x): int => $c + $x;
try {
    $f(PHP_INT_MAX, 1);
} catch (TypeError $e) {
    echo str_contains($e->getMessage(), "float returned") ? "caught" : "wrong";
}
try {
    array_reduce([PHP_INT_MAX, 1], fn(int $c, int $x): int => $c + $x, 0);
} catch (TypeError $e) {
    echo "|caught";
}
echo "\n";
"#,
    );
    assert_eq!(out, "caught|caught\n");
}

/// A typed int callback makes `array_map` call the closure and its plain int map helper
/// directly, with no per-element descriptor invocation.
#[test]
fn test_array_map_typed_int_callback_uses_plain_runtime() {
    let source = r#"<?php
$a = [1, 2, 3];
echo implode(",", array_map(fn(int $x): int => $x + 1, $a));
"#;
    let out = compile_and_run(source);
    assert_eq!(out, "2,3,4");
    let dir = make_cli_test_dir("elephc_array_map_typed_direct");
    let (user_asm, _runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    assert!(
        user_asm.contains("__rt_array_map")
            && !user_asm.contains("__rt_callable_invoke_owned_args"),
        "typed int array_map callbacks should not use the descriptor invoker:\n{}",
        user_asm
    );
}

/// A zero-initialized untyped `$carry + $item` reducer over a packed int array lowers to the
/// typed int sum. Swapped operands fuse too; a nonzero initial value or an extra body term keeps
/// the generic reducer and must still match PHP.
#[test]
fn test_array_reduce_sum_fusion_matches_php() {
    let out = compile_and_run(
        r#"<?php
$a = range(1, 100);
echo array_reduce($a, fn($c, $x) => $c + $x, 0), "|",
     array_reduce($a, fn($c, $x) => $x + $c, 0), "|",
     array_reduce($a, fn($c, $x) => $c + $x, 100), "|",
     array_reduce($a, fn($c, $x) => $c + $x + 1, 0), "|",
     array_reduce([1, 2, 3], fn($c, $x) => $c + $x, 0), "\n";
"#,
    );
    assert_eq!(out, "5050|5050|5150|5150|6\n");
}

/// `count(explode($literal, $subject))` counts separator occurrences without building segment
/// strings. Empty subjects, repeated/trailing separators, multi-byte separators, and dynamic
/// subjects all match the array-building path; a limit keeps the generic explode.
#[test]
fn test_count_explode_fusion_matches_php() {
    let out = compile_and_run(
        r#"<?php
$s = "1,2,3,4,5";
echo count(explode(",", "a,b,c")), "|",
     count(explode(",", "")), "|",
     count(explode(",", "a,,b,")), "|",
     count(explode("XX", "aXXb")), "|",
     count(explode(",", "a")), "|",
     count(explode(",", $s)), "|",
     count(explode(",", "a,b,c", 2)), "\n";
"#,
    );
    assert_eq!(out, "3|1|4|2|1|5|2\n");
}

/// Fused packed-int kernels reproduce PHP map-then-sum promotion and filter remainder truth.
#[test]
fn test_keyed_array_kernels_match_php() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
$a = range(1, 100);
echo array_sum(array_map(fn($x) => $x + 1, $a)), '|';
echo array_sum(array_map(fn($x) => -50 + $x, $a)), '|';
$negative = [];
for ($i = 0; $i < 100; $i++) { $negative[] = -$i; }
echo array_sum(array_map(fn($x) => $x + 3, $negative)), '|';
$overflow = [PHP_INT_MAX];
for ($i = 0; $i < 99; $i++) { $overflow[] = PHP_INT_MAX; }
echo gettype(array_sum(array_map(fn($x) => $x + 1, $overflow))), ':', array_sum(array_map(fn($x) => $x + 1, $overflow)), '|';
$tail9 = array_fill(0, 8, 1); $tail9[] = PHP_INT_MAX - 1;
echo gettype(array_sum(array_map(fn($x) => $x + 1, $tail9))), ':', array_sum(array_map(fn($x) => $x + 1, $tail9)), '|';
$tail17 = array_fill(0, 16, 1); $tail17[] = PHP_INT_MAX - 1;
echo gettype(array_sum(array_map(fn($x) => $x + 1, $tail17))), ':', array_sum(array_map(fn($x) => $x + 1, $tail17)), '|';
echo count(array_filter($a, fn($x) => $x % 2 === 0)), '|';
echo count(array_filter($a, fn($x) => $x % 3 === 0)), '|';
echo count(array_filter($a, fn($x) => $x % -3 === 0)), '|';
echo count(array_filter($negative, fn($x) => $x % -2 === 0)), '|';
echo count(array_filter($a, fn($x) => $x % 1 === 0)), '|';
$mixed = [PHP_INT_MIN, PHP_INT_MAX, 0, 1, -1, 2, -2, 7];
echo count(array_filter($mixed, fn($x) => $x % -1 === 0)), "\n";
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        "5150|50|-4650|double:9.2233720368548E+20|double:9.2233720368548E+18|double:9.2233720368548E+18|50|33|33|50|100|8\n"
    );
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "{}",
        out.stderr
    );
}

/// Fused `is_*($a[$i])` predicates read the packed Mixed tag directly and keep PHP's warning
/// and null behavior on missing, negative and out-of-range keys.
#[test]
fn test_array_element_type_predicates_match_php() {
    let out = compile_and_run(
        r#"<?php
$a = [1, "x", [1], null, 1.5, true, ["k" => 1]];
for ($i = 0; $i < 7; $i++) {
    echo (int)is_int($a[$i]), (int)is_string($a[$i]), (int)is_array($a[$i]),
         (int)is_null($a[$i]), (int)is_float($a[$i]), (int)is_bool($a[$i]),
         (int)is_scalar($a[$i]), '|';
}
echo "\n";
set_error_handler(function (int $no, string $msg): bool { echo 'W[', $msg, ']'; return true; });
echo (int)is_int($a[7]), (int)is_array($a[7]), (int)is_null($a[7]), '|';
echo (int)is_null($a[-1]), '|';
echo (int)is_int($a[1 + 1]), "\n";
"#,
    );
    assert_eq!(
        out,
        "1000001|0100001|0010000|0001000|0000101|0000011|0010000|\n\
W[Undefined array key 7]0W[Undefined array key 7]0W[Undefined array key 7]1|W[Undefined array key -1]1|0\n"
    );
}

/// SIMD gates in the fused kernels keep the scalar fallback for wide, negative and
/// overflowing elements, and handle odd tails and power-of-two/non-power divisors.
#[test]
fn test_keyed_array_kernels_simd_boundaries_match_php() {
    let out = compile_and_run(
        r#"<?php
$odd = range(1, 101);
echo array_sum(array_map(fn($x) => $x + 1, $odd)), '|';
$eight = [1, 2, 3, 4, 5, 6, 7, 8];
echo array_sum(array_map(fn($x) => $x + 0, $eight)), '|';
$wide = [4294967296];
for ($i = 0; $i < 99; $i++) { $wide[] = 1; }
echo array_sum(array_map(fn($x) => $x + 1, $wide)), '|';
$neg = [];
for ($i = 0; $i < 100; $i++) { $neg[] = $i - 50; }
echo array_sum(array_map(fn($x) => $x + 3, $neg)), '|';
$ov = [PHP_INT_MAX, 1, 2, 3, 4, 5, 6, 7, 8];
echo gettype(array_sum(array_map(fn($x) => $x + 1, $ov))), ':', array_sum(array_map(fn($x) => $x + 1, $ov)), '|';
echo count(array_filter($odd, fn($x) => $x % 2 === 0)), '|';
echo count(array_filter($odd, fn($x) => $x % 4 === 0)), '|';
echo count(array_filter($odd, fn($x) => $x % 8 === 0)), '|';
echo count(array_filter($odd, fn($x) => $x % 3 === 0)), '|';
echo count(array_filter($neg, fn($x) => $x % -2 === 0)), '|';
echo count(array_filter($odd, fn($x) => $x % 1 === 0)), "\n";
"#,
    );
    assert_eq!(
        out,
        "5252|36|4294967495|250|double:9.2233720368548E+18|50|25|12|33|50|101\n"
    );
}

/// Declared-int map callbacks take the preflighted fused kernel when no value overflows and
/// fall back to the generic typed map when one does, preserving the catchable TypeError.
#[test]
fn test_typed_map_sum_preflight_matches_generic_path() {
    let out = compile_and_run(
        r#"<?php
$ok = range(1, $argc + 100);
$n = 0;
for ($i = 0; $i < 2001; $i++) { $n ^= array_sum(array_map(fn(int $x): int => $x + 1, $ok)); }
echo $n, '|';
$ov = [PHP_INT_MAX, 1, 2, 3, 4, 5, 6, 7, 8];
try {
    array_sum(array_map(fn(int $x): int => $x + 1, $ov));
    echo 'no-throw|';
} catch (TypeError $e) {
    echo str_contains($e->getMessage(), 'Return value must be of type int, float returned') ? 'typeerror|' : $e->getMessage();
}
$negative = [-3, 7, -11, 5];
echo array_sum(array_map(fn(int $x): int => $x + 1, $negative)), "\n";
"#,
    );
    assert_eq!(out, "5252|typeerror|2\n");
}

/// The safe and scalar-fallback preflight arms own their results without a heap leak.
#[test]
fn test_typed_map_sum_preflight_heap_ownership() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
$ok = range(1, $argc + 100);
$n = 0;
for ($i = 0; $i < 2001; $i++) { $n ^= array_sum(array_map(fn(int $x): int => $x + 1, $ok)); }
$negative = [-3, 7, -11, 5];
echo $n, '|', array_sum(array_map(fn(int $x): int => $x + 1, $negative)), "\n";
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "5252|2\n");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "{}",
        out.stderr
    );
}

/// Unsupported Stringable coercion keeps explode's diagnostic in the fused count shape.
#[test]
fn test_count_explode_fusion_preserves_diagnostic() {
    let source = r#"<?php
class CountExplodeStringable {
    public function __toString(): string { return "a,b"; }
}
echo count(explode(",", new CountExplodeStringable()));
"#;
    for mode in ["--ir-opt=on", "--ir-opt=off"] {
        let error = compile_cli_file_with_flags_expect_failure(source, &[mode]);
        assert!(error.contains("explode string coercion"), "{error}");
        assert!(!error.contains("substr_count"), "{error}");
    }
}

/// Refusing a mixed subject preserves its single evaluation and generic explode ownership.
#[test]
fn test_count_explode_fusion_mixed_subject_once() {
    let check = || {
        let out = compile_and_run_with_heap_debug(r#"<?php
function countExplodeSubject(mixed $value): mixed { echo "side|"; return $value; }
echo count(explode(",", countExplodeSubject("a,b,c"))), "\n";
"#);
        assert!(out.success, "{}", out.stderr);
        assert_eq!(out.stdout, "side|3\n");
        assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    };
    check();
    without_ir_opt(check);
}
/// `array_map()` accepts a boxed nullable source and validates it at run time.
///
/// PHP admits every value for `($array)` at compile time. A null source raises
/// `Argument #2 ($array) must be of type array, null given`; after PHP's autovivifying
/// append the box holds a real array and the call maps it. The old lowering answered a
/// bare zero and reported the type without naming it.
#[test]
fn test_array_map_boxed_source_reports_php_type_error_and_maps_autovivified_null() {
    let source = r#"<?php
function mapped(?array $value): array { return array_map(fn($item) => $item * 2, $value); }
function doubled(?array $value): array { $value[] = 2; return array_map(fn($item) => $item * 2, $value); }
function failed(): mixed { return null; }
try { $unused = mapped(null); } catch (TypeError $error) { echo $error->getMessage(), "|"; }
echo implode(",", doubled(null)), "|";
echo implode(",", array_map(fn($item) => $item, failed()));
"#;
    let check = || {
        let out = compile_and_run_capture_raw(source);
        assert!(!out.success, "the null source must raise php's TypeError: {}", out.stdout);
        assert!(
            out.stdout.starts_with(
                "array_map(): Argument #2 ($array) must be of type array, null given|4|\n\
                 Fatal error: Uncaught TypeError: array_map(): Argument #2 ($array) \
                 must be of type array, null given in "
            ),
            "stdout={:?} stderr={:?}",
            out.stdout,
            out.stderr
        );
    };
    check();
    without_ir_opt(check);
}
