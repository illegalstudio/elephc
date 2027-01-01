//! Purpose:
//! Regression tests for writes that widen the element type a local array returns or is read with.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Lowering converts the local to boxed elements at these writes. The checker used to keep
//!   `array<int>`, so a returned array printed heap pointers.
//! - Expected outputs are PHP's.

use crate::support::compile_and_run_with_heap_debug;

/// Runs one program under heap debug and checks its output and a clean leak summary.
fn check(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(&format!("<?php\n{source}\n"));
    assert!(out.success, "{source}\n{}", out.stderr);
    assert_eq!(out.stdout, expected, "{source}");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "{source}\n{}",
        out.stderr
    );
}

/// `array_push()` of another element type types the returned array like `$a[] =` does.
#[test]
fn test_array_push_widens_the_returned_element_type() {
    check(
        r#"function f() { $a = [3, 1, 2]; array_push($a, "x"); return $a; } echo json_encode(f());"#,
        r#"[3,1,2,"x"]"#,
    );
    check(
        r#"function f() { $a = [1]; Array_Push($a, 2, null, true, 2.5); return $a; } echo json_encode(f()), gettype(f()[2]);"#,
        r#"[1,2,null,true,2.5]NULL"#,
    );
    check(
        r#"class K { function m() { $a = [1]; array_push($a, "x"); return $a; } static function s() { $a = [1]; array_push($a, 2.5, "y"); return $a; } } echo json_encode((new K)->m()), json_encode(K::s());"#,
        r#"[1,"x"][1,2.5,"y"]"#,
    );
}

/// Values unpacked from an array or a generator widen the receiver like plain values.
#[test]
fn test_array_push_spread_widens_the_returned_element_type() {
    check(
        r#"function f() { $a = [3, 1, 2]; array_push($a, ...["x", 2.5]); return $a[3]; } echo json_encode(f());"#,
        r#""x""#,
    );
    check(
        r#"function g() { yield "p"; yield 4; } function f() { $a = [1]; array_push($a, ...g()); return $a; } echo json_encode(f());"#,
        r#"[1,"p",4]"#,
    );
}

/// A conditional or caught `array_push()` leaves one element type that fits every path.
#[test]
fn test_array_push_widens_on_a_path_that_may_not_run() {
    check(
        r#"function f($c) { $a = [1]; $c > 0 ? array_push($a, "x") : 0; return $a; }
function g() { $a = [1]; try { array_push($a, "x"); throw new Exception(); } catch (Exception $e) {} return $a; }
echo json_encode(f($argc)), json_encode(f(0)), json_encode(g());"#,
        r#"[1,"x"][1][1,"x"]"#,
    );
}

/// The replacement of `array_splice()` widens the receiver, as an array or a single value.
#[test]
fn test_array_splice_replacement_widens_the_returned_element_type() {
    check(
        r#"function f() { $a = [1, 2]; array_splice($a, 0, 1, ["x"]); return $a; } echo json_encode(f());"#,
        r#"["x",2]"#,
    );
    check(
        r#"function f() { $a = [1, 2]; array_splice($a, offset: 1, length: 0, replacement: "x"); return $a; } echo json_encode(f());"#,
        r#"[1,"x",2]"#,
    );
    check(
        r#"function f() { $a = [1, 2]; array_splice($a, 0, 1, null); return $a; } echo json_encode(f());"#,
        r#"[2]"#,
    );
}

/// Assigning an array of boxed elements over an `array<int>` local types it as the new array.
#[test]
fn test_rebinding_a_local_widens_the_returned_element_type() {
    check(
        r#"function f() { $a = [3, 1, 2]; $a = ["x", 2.5]; return $a; } echo json_encode(f());"#,
        r#"["x",2.5]"#,
    );
    check(
        r#"function f() { $a = [1, 2]; $a = array_map(fn($v) => $v > 1 ? "x" : 2.5, $a); return $a; } echo json_encode(f());"#,
        r#"[2.5,"x"]"#,
    );
}

/// A list that starts empty takes values of several types, and reads them after each push.
#[test]
fn test_array_push_into_a_list_that_started_empty() {
    check(
        r#"function f($n) { $a = []; for ($i = 0; $i < $n; $i++) { array_push($a, $i, "s"); } return $a; }
$r = f($argc + 1); echo $r[0], $r[1], json_encode($r), "|";
$a = []; array_push($a, 1); $x = $a[0] + 1; array_push($a, "x"); echo $x, $a[0], $a[1];"#,
        r#"0s[0,"s",1,"s"]|21x"#,
    );
}

/// A top-level list filled by a counter keeps its values when it is later read, captured,
/// passed on, or given a float.
#[test]
fn test_top_level_list_filled_by_counter_keeps_values() {
    check(
        r#"$v = []; for ($i = 0; $i < 4; $i++) { array_push($v, $i); }
function second($z) { return $z[1]; }
$c = function() use ($v) { return $v[3]; };
echo second($v), $v[2], $c(), json_encode($v), "|";
$v[] = PHP_INT_MAX + $argc; echo json_encode($v), "|";
$w = []; $s = 1; for ($i = 0; $i < 45; $i++) { $s = $s * 3; $w[] = $s; }
echo $w[1], ",", is_float($w[43]) ? "f" : "i";"#,
        "123[0,1,2,3]|[0,1,2,3,9.223372036854776e+18]|9,f",
    );
}
