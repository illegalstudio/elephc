//! Purpose:
//! Verifies array writes whose key decides or changes the storage of the array, and sorting of
//! rows by a user comparator.
//!
//! Called from:
//! - The runtime GC codegen integration suite.
//!
//! Key details:
//! - Every program asserts a clean heap summary along with PHP's output.
//! - A missing string element used as a key is PHP's empty-string key. Its null sentinel reached
//!   the hash bucket, and releasing the array dereferenced it.
//! - A string key written after a key known only at run time left a hash typed `array<int>`, so
//!   later reads printed the hash's internals.

use crate::support::*;

/// Asserts the output of a program and that it releases every heap block.
fn assert_clean(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, expected, "wrong output for: {source}");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "leaked for: {source}\n{}",
        out.stderr
    );
}

/// A missing string element is the empty-string key in locals, properties and literals.
#[test]
fn test_missing_string_element_as_array_key() {
    assert_clean(
        r#"<?php
class Box { public $a = []; public static $b = []; }
function go(int $n) {
    $s = ["x"]; $list = ["a", "b"]; $map = ["p" => 1.5]; $box = new Box;
    $list[@$s[$n]] = "c";
    $map[@$s[$n]] = 2.5;
    $box->a[@$s[$n]] = 1; Box::$b[@$s[$n]] = "z";
    echo json_encode([$list, $map, $box->a, Box::$b, [@$s[$n] => 5]]), "\n";
    $key = @$s[$n];
    var_dump(isset($map[$key]), $map[""]); unset($map[$key]); var_dump(count($map));
    foreach ($list as $k => $v) { var_dump($k); }
}
go($argc + 6);
"#,
        r#"[{"0":"a","1":"b","":"c"},{"p":1.5,"":2.5},{"":1},{"":"z"},{"":5}]
bool(true)
float(2.5)
int(1)
int(0)
int(1)
string(0) ""
"#,
    );
}

/// A string key after a run-time key keeps every element, in branches, loops and updates.
#[test]
fn test_string_key_after_dynamic_key() {
    assert_clean(
        r#"<?php
function tail(int $n) { $m = [1, 2]; $m[$n] = 9; echo json_encode($m), count($m); $m["k"] = 3; echo json_encode($m), $m["k"] + $m[0], "\n"; }
function branches(int $n) { $m = [1, 2]; $m[$n] = 9; if ($n > 1) { $m["k"] = 3; } else { $m[$n + 3] = 4; } $copy = $m; $copy["z"] = 1; $m["q"] = "s"; echo json_encode([$m, $copy]), "\n"; }
function looped(int $n) { $m = [1, 2]; for ($i = 0; $i < 3; $i++) { $m[$n + $i] = 9; $m["k"] = $i; } foreach ($m as $k => $v) { echo $k, "=", $v, ";"; } echo "\n"; }
function updates(int $n) { $m = [1, 2]; $m[$n] = 9; $m["k"] ??= 3; $m["k"]++; $m["k"] += 2; $m["5"] = 1.5; echo json_encode($m), "\n"; }
tail($argc - 1); tail($argc + 3); branches($argc); branches($argc + 1); looped($argc); updates($argc + 3);
"#,
        r#"[9,2]2{"0":9,"1":2,"k":3}12
{"0":1,"1":2,"4":9}3{"0":1,"1":2,"4":9,"k":3}4
[{"0":1,"1":9,"4":4,"q":"s"},{"0":1,"1":9,"4":4,"z":1}]
[{"0":1,"1":2,"2":9,"k":3,"q":"s"},{"0":1,"1":2,"2":9,"k":3,"z":1}]
0=1;1=9;k=2;2=9;3=9;
{"0":1,"1":2,"4":9,"k":6,"5":1.5}
"#,
    );
}

/// `usort` orders rows and nested lists, keeps copies apart and survives a throwing comparator.
#[test]
fn test_usort_of_array_rows() {
    assert_clean(
        r#"<?php
function byId($x, $y) { return $x["id"] <=> $y["id"]; }
function go(int $n) {
    $rows = [["id" => 3, "s" => "c"], ["id" => 1, "s" => "a"], ["id" => 2, "s" => "b"]]; $copy = $rows;
    usort($rows, "byId"); echo json_encode([$rows, $copy]), "\n";
    $key = "s"; usort($rows, function ($a, $b) use ($key) { return strcmp($b[$key], $a[$key]); }); echo json_encode($rows), "\n";
    $pairs = [[3, 1], [1, 2]]; usort($pairs, fn(array $a, array $b): int => $a[0] - $b[0]); echo json_encode($pairs), "\n";
    try { usort($rows, function ($a, $b) { throw new Exception("stop"); }); } catch (Exception $e) { echo $e->getMessage(), count($rows), "\n"; }
}
go($argc);
"#,
        r#"[[{"id":1,"s":"a"},{"id":2,"s":"b"},{"id":3,"s":"c"}],[{"id":3,"s":"c"},{"id":1,"s":"a"},{"id":2,"s":"b"}]]
[{"id":3,"s":"c"},{"id":2,"s":"b"},{"id":1,"s":"a"}]
[[1,2],[3,1]]
stop3
"#,
    );
}
