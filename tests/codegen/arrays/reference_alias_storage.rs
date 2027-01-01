//! Purpose:
//! Regression tests for `$a = &$x` where one name changes the element storage of the shared array.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every program used to print heap pointers: the other name still read the cell as `array<int>`.
//! - Expected outputs are PHP's. Programs elephc refuses are in
//!   `tests/error_tests/reference_array_storage.rs`.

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

/// An append of another element type through one name is read correctly through both names.
#[test]
fn test_append_through_reference_alias_widens_every_name() {
    check(
        r#"$x = [3, 1, 2]; $a = &$x; $a[] = "x"; echo json_encode($x), json_encode($a);"#,
        r#"[3,1,2,"x"][3,1,2,"x"]"#,
    );
    check(
        r#"function f() { $x = [3, 1, 2]; $a = &$x; $x[] = "x"; return $a; } echo json_encode(f());"#,
        r#"[3,1,2,"x"]"#,
    );
}

/// A whole-array assignment through one name replaces the array both names read.
#[test]
fn test_rebinding_through_reference_alias_widens_every_name() {
    check(
        r#"$x = [3, 1, 2]; $a = &$x; $a = ["x", 2.5]; echo json_encode($x);"#,
        r#"["x",2.5]"#,
    );
    check(
        r#"function f() {
    $x = [1, 2]; $a = &$x;
    if (count($x) > 1) { $a = ["x", 2.5]; } else { $a[] = 3; }
    foreach ($x as $k => $v) { echo $k, $v, "|"; }
    return $x;
}
echo json_encode(f());"#,
        r#"0x|12.5|["x",2.5]"#,
    );
}

/// The shared cell is boxed on every path that can reach the write, not only on the writing one.
#[test]
fn test_reference_alias_storage_change_in_control_flow() {
    check(
        r#"function f($n) {
    $x = [1]; $a = &$x;
    for ($i = 0; $i < $n; $i++) { $s = 0; foreach ($x as $v) { if (is_int($v)) { $s += $v; } } echo $s, "|"; $a[] = "s"; $a[] = $i; }
    return $x;
}
echo json_encode(f($argc + 1)), json_encode(f(0));"#,
        r#"1|1|[1,"s",0,"s",1][1]"#,
    );
}

/// Aliases of aliases and a write that turns the list into a hash follow the same cell.
#[test]
fn test_reference_alias_chain_and_key_write() {
    check(
        r#"function f() { $x = [1]; $a = &$x; $b = &$a; $b[] = "q"; return [$x, $a, $b]; } echo json_encode(f());"#,
        r#"[[1,"q"],[1,"q"],[1,"q"]]"#,
    );
    check(
        r#"function f() { $x = [3, 1]; $a = &$x; $a["k"] = 1; return $x; } echo json_encode(f());"#,
        r#"{"0":3,"1":1,"k":1}"#,
    );
}

/// After `unset` or a new `=&` the old name no longer shares the array.
#[test]
fn test_detached_reference_alias_keeps_its_own_storage() {
    check(
        r#"$x = [1, 2]; $a = &$x; unset($a); $a = ["x", 2.5]; echo json_encode($x), json_encode($a);"#,
        r#"[1,2]["x",2.5]"#,
    );
    check(
        r#"$x = [1, 2]; $y = [5]; $a = &$x; $a = &$y; $a[] = "q"; echo json_encode([$x, $y, $a]);"#,
        r#"[[1,2],[5,"q"],[5,"q"]]"#,
    );
}

/// An array literal element, a by-value capture and a plain copy keep the values from before the
/// append, for a boxed `=&` cell and for a by-reference `array` parameter.
#[test]
fn test_value_copies_do_not_follow_a_boxed_reference_append() {
    check(
        r#"function f() {
    $x = [1]; $a = &$x; $copy = $x; $literal = [$x, 5];
    $captured = function () use ($x) { return $x; };
    $a[] = "q";
    return [$copy, $literal, $captured(), $x];
}
echo json_encode(f());"#,
        r#"[[1],[[1],5],[1],[1,"q"]]"#,
    );
    check(
        r#"function f(array &$x) { $literal = [$x, 5]; $captured = function () use ($x) { return $x; }; $x[] = "q"; return [$literal, $captured()]; }
$z = [1]; echo json_encode(f($z)), json_encode($z);"#,
        r#"[[[1],5],[1]][1,"q"]"#,
    );
}

/// A closure that captures one alias by reference changes the array the other alias reads.
#[test]
fn test_closure_capture_changes_reference_alias_storage() {
    check(
        r#"function f() { $x = [1]; $a = &$x; $fn = function () use (&$a) { $a[] = "z"; }; $fn(); return $x; } echo json_encode(f());"#,
        r#"[1,"z"]"#,
    );
    check(
        r#"function f() { $x = [1]; $a = &$x; $fn = function () use (&$x) { $x = ["z", 2.5]; }; $fn(); return $a; } echo json_encode(f());"#,
        r#"["z",2.5]"#,
    );
}

/// An alias of an empty property accepts values of several types, and the property reads them.
#[test]
fn test_reference_alias_of_empty_property_accepts_mixed_values() {
    check(
        r#"class C { public $p = []; } $o = new C(); $a = &$o->p; $a[] = "x"; $a[] = 2; echo json_encode($o->p), json_encode($a);"#,
        r#"["x",2]["x",2]"#,
    );
}

/// An alias of a by-reference variadic keeps writing through the callers' references.
#[test]
fn test_reference_alias_of_by_ref_variadic_keeps_caller_references() {
    check(
        r#"class C { function z(&...$i) { $a = &$i; $a["0"] = 7; $a["k"] = "x"; echo json_encode($i), "|"; } }
$z = function (&...$i) { $a = &$i; $a["0"] = "q"; echo json_encode($i), "|"; };
$p = 1; $q = 2; (new C)->z($p, $q); $z($q, $p); echo json_encode([$p, $q]);"#,
        r#"{"0":7,"1":2,"k":"x"}|["q",7]|[7,"q"]"#,
    );
}

/// Writes nested in an expression, an inner list, or a by-reference call follow the same cell.
#[test]
fn test_indirect_writes_through_reference_alias_widen_every_name() {
    check(
        r#"function f() { $c = [3, 1]; $l = &$c; $n = count($c = ["x", 1.5]); return [$n, $l]; }
function g() { $c = [[3], [1]]; $l = &$c; $c[0][] = "x"; return [$l, $l[0][1]]; }
function add(array &$z) { $z[] = "q"; }
function h() { $c = [3, 1]; $l = &$c; add($c); return [$l, $l[2]]; }
echo json_encode(f()), json_encode(g()), json_encode(h());"#,
        r#"[2,["x",1.5]][[[3,"x"],[1]],"x"][[3,1,"q"],"q"]"#,
    );
}
