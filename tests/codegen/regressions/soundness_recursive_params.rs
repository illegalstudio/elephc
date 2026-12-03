//! Purpose:
//! Integration tests for the parameter types of a function that calls itself. A call inside the
//! function's own body bound its parameters too, but only the outer callers' argument types were
//! joined, so `walk([1, 3])` kept `$a` as `array<int>` while `walk($v)` passed an int: the call
//! read the int back as an array, `is_array($a)` was true for every element and a nested depth
//! count came out one too high (or crashed).
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Expected values are real `php` 8.5 output for the same fixtures.
//! - Runtime values come from `$argc`, so constant folding cannot hollow a probe.
//! - The last test pins the other direction: a declared `array` parameter whose recursive call
//!   passes the same type keeps its array contract.

use crate::support::*;

/// Emits the optimized EIR module text of `source`.
fn emitted_ir(source: &str) -> String {
    let dir = make_cli_test_dir("elephc_soundness_recursive_params_ir");
    let path = dir.join("main.php");
    std::fs::write(&path, source).unwrap();
    let output = elephc_cli_command(&dir).arg("--emit-ir").arg(&path).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    std::fs::remove_dir_all(dir).unwrap();
    String::from_utf8(output.stdout).unwrap()
}

/// A recursive call that passes an element of its own array parameter joins that type in.
#[test]
fn test_recursive_call_with_an_element_joins_the_parameter_type() {
    let out = compile_and_run(
        r#"<?php
function walk($a) { echo is_array($a) ? "arr " : "leaf "; if (is_array($a)) { foreach ($a as $v) { walk($v); } } }
walk([$argc, 3]);
echo "\n";
function depth($a): int { if (!is_array($a)) { return 0; } $m = 0; foreach ($a as $v) { $m = max($m, depth($v)); } return $m + 1; }
function g(int $n) { $v0 = ['a' => $n, [($n + 1), 'b' => 1000]]; echo depth($v0), "\n"; }
g($argc);
"#,
    );
    assert_eq!(out, "arr leaf leaf \n2\n");
}

/// Nested literals of mixed depth, with a second recursive function beside the first.
#[test]
fn test_nested_literals_of_mixed_depth_with_two_recursive_functions() {
    let out = compile_and_run(
        r#"<?php
function depth($a): int { if (!is_array($a)) { return 0; } $m = 0; foreach ($a as $v) { $m = max($m, depth($v)); } return $m + 1; }
function flat($a): array { $o = []; foreach ($a as $v) { if (is_array($v)) { $o = array_merge($o, flat($v)); } else { $o[] = $v; } } return $o; }
function sum($a) { if (is_array($a)) { $s = 0; foreach ($a as $v) { $s += sum($v); } return $s; } return is_int($a) ? $a : 0; }
function g(int $n) {
  $v0 = ['a' => $n, [($n + 1), 'b' => 1000]];
  echo depth($v0), " ", json_encode(flat($v0)), " ", sum($v0), "\n";
  $v1 = [[[$n]], [$n, [$n, [$n + 2]]], 'k' => ['z' => [1, 2, [3]]]];
  echo depth($v1), " ", json_encode(flat($v1)), " ", sum($v1), "\n";
  $v2 = [$n, "s", 2.5, null, [true, [false, "x"]]];
  echo depth($v2), " ", json_encode(flat($v2)), " ", sum($v2), "\n";
  $v3 = [];
  echo depth($v3), " ", json_encode(flat($v3)), " ", sum($v3), "\n";
  echo depth(5), " ", sum("str"), "\n";
}
g($argc);
g($argc + 3);
"#,
    );
    assert_eq!(
        out,
        "2 [1,2,1000] 1003\n4 [1,1,1,3,1,2,3] 12\n3 [1,\"s\",2.5,null,true,false,\"x\"] 1\n1 [] 0\n0 0\n\
         2 [4,5,1000] 1009\n4 [4,4,4,6,1,2,3] 24\n3 [4,\"s\",2.5,null,true,false,\"x\"] 4\n1 [] 0\n0 0\n"
    );
}

/// A recursive call whose arguments change type from one level to the next.
#[test]
fn test_recursive_arguments_that_change_type_per_level() {
    let out = compile_and_run(
        r#"<?php
function down($n) { if ($n <= 0) { return 0; } return 1 + down($n - 1); }
echo down($argc + 4), "\n";
function flip($x, $depth) { if ($depth > 2) { return $x; } return flip($depth % 2 ? "s$depth" : [$depth], $depth + 1); }
var_dump(flip($argc, 0));
function pair($a, $b) { if ($b > 3) { return $a; } return pair($b, $b + 1.5); }
var_dump(pair("p", $argc));
function total($a) { if (is_array($a)) { $s = 0; foreach ($a as $v) { $s += total($v); } return $s; } return is_int($a) ? $a : 0; }
echo total([$argc, [2, [3, "x"]], 'k' => [4]]), "\n";
"#,
    );
    assert_eq!(out, "5\narray(1) {\n  [0]=>\n  int(2)\n}\nfloat(2.5)\n10\n");
}

/// A declared `array` parameter keeps its array contract when the recursion passes the same type.
#[test]
fn test_declared_array_parameter_stays_typed_through_agreeing_recursion() {
    let source = r#"<?php
function cnt(array $a): int { if (count($a) <= 1) { return count($a); } return 1 + cnt(array_slice($a, 1)); }
echo cnt([1, 2, 3 + $argc]), "\n";
"#;
    assert_eq!(compile_and_run(source), "3\n");
    let ir = emitted_ir(source);
    let header = ir.lines().find(|line| line.contains("function cnt(")).expect("cnt header");
    assert!(header.contains("php=array") && header.contains("-> I64"), "{header}");
}
