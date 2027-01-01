//! Purpose:
//! Integration or regression tests for end-to-end codegen coverage of indexed array array search, merge, and union builtins, including search, search not found is strict false, and search assigned not found is strict false.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP fixtures are compiled to native binaries and assertions compare stdout or expected failures.

use super::*;

/// Verifies `array_search` returns the 0-based integer index of the first match.
#[test]
fn test_array_search() {
    let out = compile_and_run(
        r#"<?php
$a = [10, 20, 30];
echo array_search(20, $a);
"#,
    );
    assert_eq!(out, "1");
}

/// Verifies `array_search` returns strict `false` (===) when the value is absent.
#[test]
fn test_array_search_not_found_is_strict_false() {
    let out = compile_and_run(
        r#"<?php
$a = [10, 20, 30];
echo array_search(99, $a) === false ? "miss" : "hit";
"#,
    );
    assert_eq!(out, "miss");
}

/// Regression: assigning the result of `array_search` to a variable before comparing
/// must still yield strict `false`, not a falsy zero or empty string.
#[test]
fn test_array_search_assigned_not_found_is_strict_false() {
    let out = compile_and_run(
        r#"<?php
$a = [10, 20, 30];
$result = array_search(99, $a);
echo $result === false ? "miss" : "hit";
"#,
    );
    assert_eq!(out, "miss");
}

/// Verifies that `array_search` returns index `0` (not `false`) when the target is
/// at the first position, and that `=== false` correctly distinguishes the two.
#[test]
fn test_array_search_zero_index_is_not_false() {
    let out = compile_and_run(
        r#"<?php
$a = [10, 20, 30];
echo array_search(10, $a) === false ? "miss" : "zero";
"#,
    );
    assert_eq!(out, "zero");
}

/// Verifies `array_key_exists` returns true for an existing integer key and false for a missing key.
#[test]
fn test_array_key_exists() {
    let out = compile_and_run(
        r#"<?php
$a = [10, 20, 30];
if (array_key_exists(1, $a)) { echo "yes"; }
if (!array_key_exists(5, $a)) { echo "no"; }
"#,
    );
    assert_eq!(out, "yesno");
}

/// Verifies `array_merge` concatenates two indexed arrays and preserves all elements.
#[test]
fn test_array_merge() {
    let out = compile_and_run(
        r#"<?php
$a = [1, 2];
$b = [3, 4];
$c = array_merge($a, $b);
echo count($c);
echo $c[0] . $c[1] . $c[2] . $c[3];
"#,
    );
    assert_eq!(out, "41234");
}

/// Verifies `array_merge` uses the right operand element type when the left array is empty.
#[test]
fn test_array_merge_empty_left_uses_right_element_type() {
    let out = compile_and_run(
        r#"<?php
$a = [];
$b = [3, 4];
$c = array_merge($a, $b);
echo count($c);
echo ":";
echo $c[0] . $c[1];
"#,
    );
    assert_eq!(out, "2:34");
}

/// Associative merges store boxed values; concrete readers such as `array_values()` must
/// unbox them instead of copying the box address as an integer.
#[test]
fn test_array_merge_associative_values_unbox_through_array_values() {
    let out = compile_and_run(
        r#"<?php
$merged = array_merge(["a" => 1], ["b" => 2]);
var_dump(array_values($merged));
echo $merged["a"], "|", $merged["b"], "|";
function typedAssocMerge(): array<string, int> {
    return array_merge(["a" => 1], ["b" => 2]);
}
$typed = typedAssocMerge();
echo $typed["a"], $typed["b"];
"#,
    );
    assert_eq!(
        out,
        "array(2) {\n  [0]=>\n  int(1)\n  [1]=>\n  int(2)\n}\n1|2|12"
    );
}

/// Verifies the `+` operator keeps the left operand's values when both arrays
/// have the same numeric key (left wins semantics).
#[test]
fn test_indexed_array_union_keeps_left_duplicate_numeric_keys() {
    let out = compile_and_run(
        r#"<?php
$left = [10, 20];
$right = [99, 88, 77];
$result = $left + $right;
echo count($result) . ":" . $result[0] . "," . $result[1] . "," . $result[2];
"#,
    );
    assert_eq!(out, "3:10,20,77");
}

/// Verifies the `+` operator appends right-side string-keyed values that do not
/// exist in the left array (right-side keys are preserved for non-conflicting entries).
#[test]
fn test_indexed_array_union_string_values_append_missing_suffix() {
    let out = compile_and_run(
        r#"<?php
$left = ["left"];
$right = ["ignored", "added"];
$result = $left + $right;
echo count($result) . ":" . $result[0] . "," . $result[1];
"#,
    );
    assert_eq!(out, "2:left,added");
}

/// Verifies that an empty left array combined with `+` produces a result whose
/// indices and count mirror the right operand.
#[test]
fn test_indexed_array_union_empty_left_copies_right_layout() {
    let out = compile_and_run(
        r#"<?php
$result = [] + ["first", "second"];
echo count($result) . ":" . $result[0] . "," . $result[1];
"#,
    );
    assert_eq!(out, "2:first,second");
}

/// Verifies `array_search` over mixed elements, a mixed-valued hash and a bare `array`.
///
/// Each was refused at compile time ("array_search needle PHP type Str for indexed-array element
/// PHP type Mixed", or "second argument must be array" for a bare `array`) although `in_array`
/// already scanned the same shapes. The search now uses `in_array`'s boxed scan, keeping each
/// element's key, so `$strict` is honoured at run time (`1` loosely matches `"1"` and `true`,
/// strictly neither) and a string key comes back as a string. The loop runs inside a function so
/// a leaked key box or result shows as live blocks at exit.
#[test]
fn test_array_search_over_mixed_elements_and_bare_arrays() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function show(mixed $r): string { return var_export($r, true); }
function bare(array $a, mixed $needle): string { return show(array_search($needle, $a)); }
function run(): string {
    $mixedList = [3, "a", 2.5, "1", true, null];
    $mixedMap = ["x" => 1, "y" => "b", "z" => 2.5];
    $out = [];
    for ($i = 0; $i < 40; $i++) {
        $out = [
            show(array_search("a", $mixedList)),
            show(array_search(1, $mixedList)),
            show(array_search(1, $mixedList, true)),
            show(array_search("1", $mixedList, true)),
            show(array_search(2.5, $mixedList)),
            show(array_search("b", $mixedMap)),
            show(array_search(2.5, $mixedMap, true)),
            show(array_search("q", $mixedMap)),
            bare(["k" => "v", "w" => 7], 7),
            bare([10, 20, 30], 30),
            bare(["s" => "t"], "nope"),
        ];
    }
    return implode("|", $out);
}
echo run();
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "1|3|false|3|2|'y'|'z'|false|'w'|2|false", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies a written `$strict` no longer leaks the haystack of `array_search` and `in_array`.
///
/// Evaluating a later argument roots the earlier ones, so with `$strict` written the call holds an
/// OWNED reference to the haystack. `array_search` sat in the default "may alias its arguments"
/// result bucket, which keeps such an operand alive, and nothing released it: one reference to the
/// whole haystack leaked per call, on typed arrays too.
#[test]
fn test_strict_array_search_and_in_array_release_their_haystack() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function run(): string {
    $l = [10, 20, 30];
    $m = ["x" => "a", "y" => "b"];
    $o = "";
    for ($i = 0; $i < 40; $i++) {
        $o = var_export(array_search(20, $l, true), true) . var_export(array_search("b", $m, true), true)
            . var_export(in_array(20, $l, true), true) . var_export(in_array("q", $m, true), true);
    }
    return $o;
}
echo run();
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "1'y'truefalse", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies `array_merge()` of lists whose element layouts differ (strings and ints, floats and
/// strings, objects of two classes, `mixed` and ints) builds one list and leaves both inputs alone.
#[test]
fn test_array_merge_lists_of_different_element_types() {
    let out = compile_and_run(
        r#"<?php
function m(): mixed { return "m"; }
class A { public function n() { return "A"; } }
class B { public function n() { return "B"; } }
$s = ["a"];
$i = [1];
echo json_encode(array_merge($s, $i)), json_encode($s), json_encode($i), "\n";
echo json_encode(array_merge([1.5], ["s"])), json_encode(array_merge([m()], [1])), "\n";
echo json_encode(array_merge([1], [m()])), json_encode(array_merge([true], [1])), "\n";
foreach (array_merge([new A], [new B]) as $o) { echo $o->n(); }
echo "\n";
$acc = [];
for ($k = 0; $k < 3; $k++) {
    $acc = array_merge($acc, [$k]);
    $acc = array_merge($acc, ["s$k"]);
}
echo json_encode($acc), "\n";
"#,
    );
    assert_eq!(
        out,
        "[\"a\",1][\"a\"][1]\n[1.5,\"s\"][\"m\",1]\n[1,\"m\"][true,1]\nAB\n[0,\"s0\",1,\"s1\",2,\"s2\"]\n"
    );
}

/// `array_merge()` takes any number of arrays, unpacked ones included, like PHP.
#[test]
fn test_array_merge_any_number_of_arrays() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function show(array $a) { echo json_encode($a), ";"; }
$a = [1, 2]; $b = ["x" => 3, 5 => 4]; $c = ["s"];
$x = [$a, $b];
show(array_merge());
show(array_merge($b));
show(array_merge($a, $b, $c));
show(array_merge(...$x));
show(array_merge($c, ...$x, ...[$c]));
show(array_merge(...array_map(fn($i) => [str_repeat("z", $i)], [1, 2])));
$f = array_merge(...);
show($f(...$x));
show($f($a, $c, $a));
show(call_user_func_array('array_merge', [[1], [2], [3]]));
$bad = [$a, 1];
try { array_merge(...$bad); } catch (TypeError $e) { echo "refused"; }
"#,
    );
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        r#"[];{"x":3,"0":4};{"0":1,"1":2,"x":3,"2":4,"3":"s"};{"0":1,"1":2,"x":3,"2":4};{"0":"s","1":1,"2":2,"x":3,"3":4,"4":"s"};["z","zz"];{"0":1,"1":2,"x":3,"2":4};[1,2,"s",1,2];[1,2,3];refused"#
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// An array literal that unpacks an inline builtin result keeps every element.
#[test]
fn test_array_literal_unpacks_inline_builtin_results() {
    let out = compile_and_run(
        r#"<?php
echo json_encode([...array_values([1, 2, 3])]);
echo json_encode([...array_map(fn($i) => [$i], [1, 2])]);
echo json_encode([0, ...explode(",", "a,b")]);
"#,
    );
    assert_eq!(out, r#"[1,2,3][[1],[2]][0,"a","b"]"#);
}

/// `eval()` merges any number of arrays too.
#[test]
fn test_eval_array_merge_any_number_of_arrays() {
    let out = compile_and_run(
        r#"<?php
$code = $argc > 0 ? 'echo json_encode([array_merge(), array_merge([5 => 1]), array_merge([1], [2], [3])]);
$f = "array_merge"; echo json_encode($f(...[[1], [2], [3]]));' : '';
eval($code);
"#,
    );
    assert_eq!(out, "[[],[1],[1,2,3]][1,2,3]");
}
