//! Purpose:
//! PHP-differential tests for `array_splice()` replacements whose values do not fit the
//! receiver's inferred element type, across every receiver place.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - `["x", 2.5]` is an `array<mixed>`. Its boxed cells used to be read back into the receiver's
//!   integer slots, so `[[3,1,2]]` became `[[0,2,1,2]]` instead of `[["x",2.5,1,2]]`.
//! - Every fixture runs under heap debug and must leave a clean heap.
//! - Receivers that cannot be widened are covered by the every-target refusal test in
//!   `src/ir_lower/tests/arrays.rs`.

use crate::support::compile_and_run_with_heap_debug;

/// Runs a fixture under heap debug and checks its output and heap balance.
fn assert_splice_output(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, expected, "stderr: {}", out.stderr);
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected clean heap, got: {}",
        out.stderr
    );
}

/// Verifies the reported program: a nested row takes a replacement of other element types.
#[test]
fn test_array_splice_mixed_replacement_element() {
    assert_splice_output(
        r#"<?php
$rows = [[3,1,2]]; array_splice($rows[0], 0, 1, ["x", 2.5]); echo json_encode($rows), "\n";
$deep = [[[3,1,2]]]; array_splice($deep[0][0], 0, 1, ["x", 2.5]); echo json_encode($deep), "\n";
$map = ["k" => [3,1,2], "z" => [1]]; array_splice($map["k"], 0, 1, ["x", 2.5]); echo json_encode($map), "\n";
$floats = [[1.5,2.5],[0.5]]; array_splice($floats[1], 0, 1, ["x", 3]); echo json_encode($floats), "\n";
$words = [["a","b"]]; array_splice($words[0], 1, 0, [1, "z"]); echo json_encode($words), "\n";
$i = 0; $once = [[3,1,2]]; array_splice($once[$i++], 0, 1, ["x", 2.5]); echo $i, json_encode($once), "\n";
"#,
        r#"[["x",2.5,1,2]]
[[["x",2.5,1,2]]]
{"k":["x",2.5,1,2],"z":[1]}
[[1.5,2.5],["x",3]]
[["a",1,"z","b"]]
1[["x",2.5,1,2]]
"#,
    );
}

/// Verifies a plain local is widened by an `array<mixed>` replacement, in every argument form.
#[test]
fn test_array_splice_mixed_replacement_local() {
    assert_splice_output(
        r#"<?php
$a = [3,1,2]; array_splice($a, 0, 1, ["x", 2.5]); echo json_encode($a), "\n";
$b = [3,1,2]; array_splice(replacement: ["x", 2.5], length: 1, offset: 0, array: $b); echo json_encode($b), "\n";
$c = [3,1,2]; array_splice($c, ...[0, 1, ["x", 2.5]]); echo json_encode($c), "\n";
$d = [1.5,2.5]; array_splice($d, 0, 1, ["x", 3]); echo json_encode($d), "\n";
"#,
        r#"["x",2.5,1,2]
["x",2.5,1,2]
["x",2.5,1,2]
["x",3,2.5]
"#,
    );
}

/// Verifies declared, inferred and static property receivers, and elements stored in them.
#[test]
fn test_array_splice_mixed_replacement_property() {
    assert_splice_output(
        r#"<?php
class Box { public array $declared = [3,1,2]; public $inferred = [3,1,2]; public static $shared = [3,1,2];
    public $rows = [[3,1,2]]; public static $grid = [[3,1,2]]; }
$box = new Box();
array_splice($box->declared, 0, 1, ["x", 2.5]); echo json_encode($box->declared), "\n";
array_splice($box->inferred, 0, 1, ["x", 2.5]); echo json_encode($box->inferred), "\n";
array_splice(Box::$shared, 0, 1, ["x", 2.5]); echo json_encode(Box::$shared), "\n";
array_splice($box->rows[0], 0, 1, ["x", 2.5]); echo json_encode($box->rows), "\n";
array_splice(Box::$grid[0], 0, 1, ["x", 2.5]); echo json_encode(Box::$grid), "\n";
"#,
        r#"["x",2.5,1,2]
["x",2.5,1,2]
["x",2.5,1,2]
[["x",2.5,1,2]]
[["x",2.5,1,2]]
"#,
    );
}

/// Verifies by-reference parameters and captures publish the widened array to the caller.
#[test]
fn test_array_splice_mixed_replacement_by_reference() {
    assert_splice_output(
        r#"<?php
function typed(array &$a) { array_splice($a, 0, 1, ["x", 2.5]); }
function untyped(&$a) { array_splice($a, 0, 1, ["x", 2.5]); }
$a = [3,1,2]; typed($a); echo json_encode($a), "\n";
$b = [3,1,2]; untyped($b); echo json_encode($b), "\n";
$rows = [[3,1,2]]; typed($rows[0]); echo json_encode($rows), "\n";
$c = [3,1,2]; $edit = function () use (&$c) { array_splice($c, 0, 1, ["x", 2.5]); }; $edit(); echo json_encode($c), "\n";
"#,
        r#"["x",2.5,1,2]
["x",2.5,1,2]
[["x",2.5,1,2]]
["x",2.5,1,2]
"#,
    );
}

/// Verifies the removed elements and widened arrays keep their type across a return.
#[test]
fn test_array_splice_mixed_replacement_removed_elements() {
    assert_splice_output(
        r#"<?php
class Bag { public $items = [3,1,2]; public static $all = [3,1,2]; }
function local_result() { $a = [3,1,2]; array_splice($a, 0, 1, ["x", 2.5]); return $a; }
function removed_from_element() { $rows = [[3,1,2]]; return array_splice($rows[0], 0, 2, ["x", 2.5]); }
function removed_from_property(Bag $bag) { return array_splice($bag->items, 0, 2, ["x", 2.5]); }
function removed_from_static() { return array_splice(Bag::$all, 0, 2, ["x", 2.5]); }
echo json_encode(local_result()), "\n";
$r = removed_from_element(); echo json_encode($r), $r[0] + 1, "\n";
$bag = new Bag(); echo json_encode(removed_from_property($bag)), json_encode($bag->items), "\n";
echo json_encode(removed_from_static()), json_encode(Bag::$all), "\n";
"#,
        r#"["x",2.5,1,2]
[3,1]4
[3,1]["x",2.5,2]
[3,1]["x",2.5,2]
"#,
    );
}

/// Verifies copies taken before the call keep their values, and repeated or skipped calls agree.
#[test]
fn test_array_splice_mixed_replacement_copies_and_loops() {
    assert_splice_output(
        r#"<?php
$rows = [[3,1,2]]; $copy = $rows; array_splice($rows[0], 0, 1, ["x", 2.5]); echo json_encode($rows), json_encode($copy), "\n";
$loop = [[3,1,2]];
for ($k = 0; $k < 3; $k++) { echo json_encode(array_splice($loop[0], $k, 1, ["x$k", $k + 0.5])); }
echo json_encode($loop), count($loop[0]), "\n";
$skip = [[3,1,2]]; if ($argc > 5) { array_splice($skip[0], 0, 1, ["x", 2.5]); }
foreach ($skip as $row) { foreach ($row as $v) { echo $v + 1, ","; } } echo $skip[0][1] * 2, "\n";
"#,
        r#"[["x",2.5,1,2]][[3,1,2]]
[3][0.5][1.5][["x0","x1","x2",2.5,1,2]]6
4,2,3,2
"#,
    );
}

/// Verifies replacements only the run time can classify follow PHP's `(array)` cast.
#[test]
fn test_array_splice_mixed_replacement_unknown_replacement() {
    assert_splice_output(
        r#"<?php
function pick(int $k): mixed { return match ($k) { 0 => "x", 1 => null, 2 => 2.5, default => ["y", 7] }; }
for ($k = 0; $k < 4; $k++) { $a = [3,1,2]; array_splice($a, 0, 1, pick($k)); echo json_encode($a), "\n"; }
"#,
        r#"["x",1,2]
[1,2]
[2.5,1,2]
["y",7,1,2]
"#,
    );
}

/// Verifies `[$n + 1]` keeps the float PHP produces when the addition overflows.
#[test]
fn test_array_splice_mixed_replacement_overflow() {
    assert_splice_output(
        r#"<?php
$n = PHP_INT_MAX - 1 + $argc; $a = [3,1,2]; array_splice($a, 0, 1, [$n + 1]); var_dump($a[0]);
$rows = [[3,1,2]]; array_splice($rows[0], 0, 1, [$n + 1, $argc + 4]); var_dump($rows[0][0], $rows[0][1]);
"#,
        r#"float(9.223372036854776E+18)
float(9.223372036854776E+18)
int(5)
"#,
    );
}
