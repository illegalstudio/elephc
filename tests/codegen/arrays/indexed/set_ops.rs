//! Purpose:
//! Integration or regression tests for end-to-end codegen coverage of indexed array array set-operation builtins, including unique, diff, and intersect.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP fixtures are compiled to native binaries and assertions compare stdout or expected failures.

use super::*;

/// Verifies the set builtins that still compare raw slots refuse BOXED elements rather than
/// compare their addresses.
///
/// `array_unique` still compares slots as raw 8-byte words, so a boxed source would compare
/// cell addresses instead of PHP's string rendering. Keep its explicit refusal; `array_diff`
/// now shares the key-preserving value-comparison hash path.

#[test]
fn test_array_unique_refuses_boxed_elements() {
    let error = compile_source_expect_backend_error(
        r#"<?php $a = [1, "b", 1, 4]; $r = array_unique($a);"#,
    );
    assert!(
        error.contains("array_unique compares boxed elements by identity"),
        "expected the boxed-element refusal, got: {error}"
    );
}

/// Verifies `array_intersect()` compares boxed Mixed elements by their string rendering,
/// including a boxed first array against a concrete string second array. The assertion asks
/// only for values: key preservation is a separate gap shared with the typed helpers.
#[test]
fn test_array_intersect_compares_boxed_and_string_values() {
    let out = compile_and_run(
        r#"<?php
echo implode(",", array_values(array_intersect([1, "b", 3, 4], [3, "z"]))), "|";
echo implode(",", array_values(array_intersect([1, "2", 3], ["2", "x"])));
"#,
    );
    assert_eq!(out, "3|2");
}

/// Verifies the refusal of BOXED elements did not take the typed cases with it.
///
/// `array_diff` and `array_unique` refuse a boxed source because they would compare cell
/// addresses (see `test_value_comparing_builtins_refuse_boxed_elements`). The refusal has to
/// be narrow: an `array<int>` slot IS the value, so raw comparison is the right one, and these
/// two must keep working. `array_intersect` has its own Mixed helper and is covered below.
/// `array_reverse` and `array_merge` share the element gate but never compare, so they still
/// accept a boxed array — that is why the refusal sits at each comparing builtin rather than in
/// the gate.
#[test]
fn test_value_comparing_builtins_still_accept_typed_elements() {
    let out = compile_and_run(
        r#"<?php
echo implode(",", array_diff([1, 2, 3], [2])), "|";
echo implode(",", array_intersect([1, 2, 3], [2, 3])), "|";
echo implode(",", array_unique([1, 2, 2, 3])), "|";
$boxed = [1, "b", 3];
$more = [9, "z"];
echo implode(",", array_reverse($boxed)), "|";
echo implode(",", array_merge($boxed, $more));
"#,
    );
    assert_eq!(out, "1,3|2,3|1,2,3|3,b,1|1,b,3,9,z");
}

/// Verifies `array_unique()` removes duplicate values; count of `[1,2,2,3,3,3]` is 3.
#[test]
fn test_array_unique() {
    let out = compile_and_run(
        r#"<?php
$a = [1, 2, 2, 3, 3, 3];
$b = array_unique($a);
echo count($b);
"#,
    );
    assert_eq!(out, "3");
}

/// Verifies `array_diff()` returns values from `$a` not present in `$b`; count of `[1,2,3,4]` vs `[2,4]` is 2.
#[test]
fn test_array_diff() {
    let out = compile_and_run(
        r#"<?php
$a = [1, 2, 3, 4];
$b = [2, 4];
$c = array_diff($a, $b);
echo count($c);
"#,
    );
    assert_eq!(out, "2");
}

/// Verifies `array_intersect()` returns values present in both `$a` and `$b`; count of `[1,2,3,4]` vs `[2,4,6]` is 2.
#[test]
fn test_array_intersect() {
    let out = compile_and_run(
        r#"<?php
$a = [1, 2, 3, 4];
$b = [2, 4, 6];
$c = array_intersect($a, $b);
echo count($c);
"#,
    );
    assert_eq!(out, "2");
}

/// Verifies `array_rand()` returns a valid key/index within the array bounds `[0, 3)`.
#[test]
fn test_array_rand() {
    let out = compile_and_run(
        r#"<?php
$a = [10, 20, 30];
$i = array_rand($a);
if ($i >= 0 && $i < 3) { echo "ok"; }
"#,
    );
    assert_eq!(out, "ok");
}

/// Verifies `shuffle()` permutes all elements without losing any; count stays 5, sum stays 15.
#[test]
fn test_shuffle() {
    let out = compile_and_run(
        r#"<?php
$a = [1, 2, 3, 4, 5];
shuffle($a);
echo count($a);
echo array_sum($a);
"#,
    );
    assert_eq!(out, "515");
}

/// Verifies `array_diff_key()` removes entries by key; count of `["a"=>"1","b"=>"2"]` minus key "a" is 1.
#[test]
fn test_array_diff_key() {
    let out = compile_and_run(
        r#"<?php
$a = ["a" => "1", "b" => "2"];
$b = ["a" => "9"];
$c = array_diff_key($a, $b);
echo count($c);
"#,
    );
    assert_eq!(out, "1");
}

/// Regression: verifies borrowed arrays inside `$src` are not freed when `$src` is unset after `array_diff_key()`.
#[test]
fn test_gc_array_diff_key_borrowed_array_survives_source_unset() {
    let out = compile_and_run(
        r#"<?php
$src = ["keep" => [1, 2], "drop" => [3, 4]];
$mask = ["drop" => 1];
$filtered = array_diff_key($src, $mask);
unset($src);
$saved = $filtered["keep"];
echo $saved[1];
"#,
    );
    assert_eq!(out, "2");
}

/// Verifies `array_intersect_key()` keeps only entries with matching keys; count of `["a"=>"1","b"=>"2"]` intersecting key "a" is 1.
#[test]
fn test_array_intersect_key() {
    let out = compile_and_run(
        r#"<?php
$a = ["a" => "1", "b" => "2"];
$b = ["a" => "9"];
$c = array_intersect_key($a, $b);
echo count($c);
"#,
    );
    assert_eq!(out, "1");
}

/// Regression: verifies borrowed arrays inside `$src` are not freed when `$src` is unset after `array_intersect_key()`.
#[test]
fn test_gc_array_intersect_key_borrowed_array_survives_source_unset() {
    let out = compile_and_run(
        r#"<?php
$src = ["keep" => [5, 6], "drop" => [7, 8]];
$mask = ["keep" => 1];
$filtered = array_intersect_key($src, $mask);
unset($src);
$saved = $filtered["keep"];
echo $saved[0] . "|" . $saved[1];
"#,
    );
    assert_eq!(out, "5|6");
}

/// Regression for #2225: `array_intersect_key()` and `array_diff_key()` keep shared reference
/// elements as references in the result, so writes on either side stay visible, under heap-debug.
#[test]
fn test_key_set_results_keep_shared_reference_elements() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
$a = ["a" => 1, "b" => 2, "s" => "str" . str_repeat("1", 1)];
$x =& $a["a"];
$s =& $a["s"];
$r = array_intersect_key($a, ["a" => 0, "s" => 0]);
$x = 5;
echo $r["a"], "\n";
$r["a"] = 99;
echo $x, ",", $a["a"], "\n";
$d = array_diff_key($a, ["b" => 0]);
unset($r);
echo $d["a"], $d["s"], "\n";
$s = "changed";
echo $d["s"], "\n";
unset($d);
echo $x, $s, "\n";
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "5\n99,99\n99str1\nchanged\n99changed\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Regression for #2225: an element whose reference set has no other member is copied by value
/// into a key-set result, as in PHP, so writes to the result leave the source untouched.
#[test]
fn test_key_set_results_copy_unaliased_reference_elements() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function f(): void {
    $a = ["a" => 1, "b" => "x" . str_repeat("y", 2), "c" => 3];
    $x =& $a["b"];
    unset($x);
    $r = array_intersect_key($a, ["b" => 0, "c" => 0]);
    $r["b"] = "changed";
    echo $a["b"], ",", $r["b"], "|";
    $d = array_diff_key($a, ["a" => 0]);
    $d["b"] = "d";
    echo $a["b"], ",", $d["b"], "|";
    $y =& $a["c"];
    $d2 = array_diff_key($a, ["a" => 0]);
    unset($a);
    $y = 42;
    echo $d2["c"], "\n";
}
for ($i = 0; $i < 3; $i++) { f(); }
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "xyy,changed|xyy,d|42\n".repeat(3));
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies a literal `array_intersect()` preserves the first array's sparse keys at compile
/// time instead of renumbering the surviving values.
#[test]
fn test_array_intersect_preserves_sparse_literal_keys() {
    let out = compile_and_run(
        r#"<?php
var_dump(array_intersect(["x" => 1, 5 => "a", 9 => "b", 2], [1, "a", "b", 2]));
"#,
    );
    assert_eq!(
        out,
        "array(4) {\n  [\"x\"]=>\n  int(1)\n  [5]=>\n  string(1) \"a\"\n  [9]=>\n  string(1) \"b\"\n  [10]=>\n  int(2)\n}\n"
    );
}

/// Verifies dynamic associative `array_intersect()` preserves the first operand's string and
/// sparse integer keys while comparing every element by PHP's string cast.
#[test]
fn test_array_intersect_hash_operands_preserve_first_keys() {
    let out = compile_and_run(
        r#"<?php
$name = $argc > 1 ? "x" : "y";
$a = ["x" => 1, 5 => "two", "z" => 2.5, "n" => null, "b" => true];
$a[$name] = "arr";
$b = ["k1" => "1", "k2" => 2.5, "k3" => "", "k4" => "arr"];
var_dump(array_intersect($a, $b));
$empty = [];
var_dump(array_intersect(["q" => "a"], $empty));
"#,
    );
    assert_eq!(
        out,
        "array(5) {\n  [\"x\"]=>\n  int(1)\n  [\"z\"]=>\n  float(2.5)\n  [\"n\"]=>\n  NULL\n  [\"b\"]=>\n  bool(true)\n  [\"y\"]=>\n  string(3) \"arr\"\n}\narray(0) {\n}\n"
    );
}

/// Releases comparison owners after a match, a miss, or a throwing string conversion.
#[test]
fn test_array_intersect_hash_retires_comparison_owners() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
$key = $argc > 1 ? "alternate" : "match";
$first = [$key => str_repeat("m", 24), "miss" => str_repeat("z", 24)];
$second = ["probe" => str_repeat("q", 24), "value" => str_repeat("m", 24)];
$hits = array_intersect($first, $second);
$misses = array_diff($first, $second);
echo count($hits), ":", count($misses);
class ThrowingComparison {
    public function __toString(): string {
        throw new RuntimeException("comparison");
    }
}
try {
    array_intersect($first, [new ThrowingComparison()]);
} catch (RuntimeException $error) {
    echo ":caught";
}
try {
    array_diff([new ThrowingComparison()], $second);
} catch (RuntimeException $error) {
    echo ":caught";
}
"#,
    );
    assert!(out.success, "stdout: {}\nstderr: {}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "1:1:caught:caught");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies an indexed second operand is converted to hash storage before the associative
/// intersect walks its values, so the first operand's keys still survive.
#[test]
fn test_array_intersect_hash_first_with_indexed_second() {
    let out = compile_and_run(
        r#"<?php
$first = ["a" => "one", 9 => "two"];
$second = ["two", "three"];
var_dump(array_intersect($first, $second));
"#,
    );
    assert_eq!(
        out,
        "array(1) {\n  [9]=>\n  string(3) \"two\"\n}\n"
    );
}

/// Verifies `array_diff()` preserves the first array's sparse integer keys, like PHP.
#[test]
fn test_array_diff_preserves_sparse_indexed_keys() {
    let out = compile_and_run(
        r#"<?php
function pick(array<int> $a, array<int> $b): array<int, int> {
    return array_diff($a, $b);
}
var_dump(pick([10, 20, 30], [10]));
var_dump(array_diff([1.5, "x", 3], ["x"]));
"#,
    );
    assert_eq!(
        out,
        "array(2) {\n  [1]=>\n  int(20)\n  [2]=>\n  int(30)\n}\n\
array(2) {\n  [0]=>\n  float(1.5)\n  [2]=>\n  int(3)\n}\n"
    );
}

/// `array_diff_key()` and `array_intersect_key()` accept an indexed first operand of any element
/// type and keep each survivor's original key, as PHP does. They were refused at compile time
/// ("array_diff_key first argument PHP type Array(Int)").
#[test]
fn test_key_set_operations_accept_indexed_operands() {
    let out = compile_and_run(
        r#"<?php
echo json_encode(array_diff_key([10, 20, 30], [1 => 0])), "\n";
echo json_encode(array_intersect_key([10, 20, 30], [0 => 0, 2 => 0])), "\n";
echo json_encode(array_diff_key(["a", "b"], ["x" => 1])), json_encode(array_intersect_key(["a", "b"], ["x" => 1])), "\n";
echo json_encode(array_diff_key([1, 2, 3], [1 => 9])), "\n";
"#,
    );
    assert_eq!(out, "{\"0\":10,\"2\":30}\n{\"0\":10,\"2\":30}\n[\"a\",\"b\"][]\n{\"0\":1,\"2\":3}\n");
}

/// Verifies the key, pair and value set operations and `array_merge_recursive` release what they
/// are handed and what they render, run in a loop under `--heap-debug`.
///
/// Three leaks: the pair operations and `array_merge_recursive` sat in the default
/// `MayAliasArguments` ownership bucket, so the call-argument pin on a named first operand was
/// never released and `$a` leaked its whole table on every call; and `array_diff`,
/// `array_intersect`, `array_diff_assoc` and `array_intersect_assoc` never released the persisted
/// string each compared value renders to.
#[test]
fn test_set_operations_release_their_operands_and_renderings() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function run(): string {
    $out = [];
    for ($i = 0; $i < 30; $i++) {
        $a = ["x" => "k" . $i, "y" => "v", "z" => 3, "n" => 12.5];
        $b = ["y" => "v", "z" => "3", "w" => "k" . $i, "n" => 12];
        $out = [
            json_encode(array_diff_key($a, $b)),
            json_encode(array_intersect_key($a, $b)),
            json_encode(array_diff_assoc($a, $b)),
            json_encode(array_intersect_assoc($a, $b)),
            json_encode(array_merge_recursive($a, $b)),
            json_encode(array_diff(["a", "b" . $i, 1, 2.5], ["b" . $i, "1", "2.5"])),
            json_encode(array_intersect([1, "q", 3.5], ["q", 3.5])),
        ];
    }
    return implode("|", $out);
}
echo run();
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        r#"{"x":"k29"}|{"y":"v","z":3,"n":12.5}|{"x":"k29","n":12.5}|{"y":"v","z":3}|{"x":"k29","y":["v","v"],"z":[3,"3"],"n":[12.5,12],"w":"k29"}|["a"]|{"1":"q","2":3.5}"#,
        "{}",
        out.stderr
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
