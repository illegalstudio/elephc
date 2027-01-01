//! Purpose:
//! Regression tests for arrays that hold PHP `null` at run time while their inferred type is a
//! plain array: writes create the array, and operations that need one throw PHP's error.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - `n()` has no return type and is inferred as an array, but returns `null` for `$argc`. Before
//!   the fix each of these programs read or wrote through the null word and crashed.
//! - Every fixture's expected output is PHP's, and every heap must be clean.

use crate::support::*;

/// A list and a string-keyed source, each `null` for a positive argument and live otherwise.
const SOURCES: &str = r#"<?php
function n(int $q) { $s = ["b" => [3, 1, 2]]; $k = $q > 0 ? "zz" : "b"; return $s[$k] ?? null; }
function h(int $q) { $s = ["b" => ["x" => 2, "y" => 1]]; $k = $q > 0 ? "zz" : "b"; return $s[$k] ?? null; }
function s(int $q) { $s = ["b" => ["q", "r"]]; $k = $q > 0 ? "zz" : "b"; return $s[$k] ?? null; }
function m(int $q) { $s = ["b" => [[1], [2]]]; $k = $q > 0 ? "zz" : "b"; return $s[$k] ?? null; }
"#;

/// Runs `body` after the sources with heap debugging and checks its output and its heap.
fn assert_clean(body: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(&format!("{SOURCES}{body}"));
    assert!(out.success, "program failed: {}\nbody: {body}", out.stderr);
    assert_eq!(out.stdout, expected, "body: {body}");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}\nbody: {body}",
        out.stderr
    );
}

/// Appends and keyed writes create the array, for every element layout.
#[test]
fn test_write_to_null_array_creates_it() {
    assert_clean(
        r#"
$a = n($argc); $a[] = 5; $a[] = 6; echo json_encode($a), "|";
$b = n($argc); $b[0] = 7; echo json_encode($b), "|";
$c = h($argc); $c["k"] = 8; echo json_encode($c), "|";
$d = s($argc); $d[] = "z" . $argc; echo json_encode($d), "|";
$e = m($argc); $e[] = [$argc]; $e[1][] = 9; echo json_encode($e), "|";
$f = h($argc); $f["k"] ??= 4; unset($f["none"]); echo json_encode($f);
"#,
        r#"[5,6]|[7]|{"k":8}|["z1"]|[[1],[9]]|{"k":4}"#,
    );
}

/// The created array is stored back wherever the null lived: a function local, a property, a
/// reference parameter, a static and an element passed by reference. A copy keeps its null.
#[test]
fn test_created_array_reaches_its_storage() {
    assert_clean(
        r#"
class H { public $p; }
function add(&$x) { $x[] = 7; }
function one(&$x) { $x = 3; }
function local(int $q) { $a = n($q); for ($i = 0; $i < 3; $i++) { $a[] = $i; } return $a; }
function kept(int $q) { static $s = [1]; if ($q > 0) { $s = n($q); } $s[] = $q; return json_encode($s); }
echo json_encode(local($argc)), "|";
$o = new H; $o->p = n($argc); $o->p[] = 4; echo json_encode($o->p), "|";
$a = n($argc); add($a); echo json_encode($a), "|";
kept($argc); echo kept(0), "|";
$e = n($argc); one($e[0]); echo json_encode($e), "|";
$c = n($argc); $d = $c; $c[] = 1; echo json_encode([$c, $d]);
"#,
        "[0,1,2]|[4]|[7]|[1,0]|[3]|[[1],null]",
    );
}

/// Builtins that need an array throw PHP's catchable `TypeError`, naming the right parameter.
#[test]
fn test_builtins_reject_null_arrays() {
    assert_clean(
        r#"
$a = n($argc);
try { echo implode(",", $a); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { echo implode($a); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { echo array_sum($a); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { echo max($a); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { echo min($a); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { echo in_array(1, $a); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { array_push($a, 7); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { sort($a); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { end($a); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { call_user_func_array("strlen", $a); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
echo json_encode($a);
"#,
        "implode(): Argument #1 ($array) must be of type array, string given\n\
         implode(): Argument #1 ($array) must be of type array, string given\n\
         array_sum(): Argument #1 ($array) must be of type array, null given\n\
         max(): Argument #1 ($value) must be of type array, null given\n\
         min(): Argument #1 ($value) must be of type array, null given\n\
         in_array(): Argument #2 ($haystack) must be of type array, null given\n\
         array_push(): Argument #1 ($array) must be of type array, null given\n\
         sort(): Argument #1 ($array) must be of type array, null given\n\
         end(): Argument #1 ($array) must be of type array, null given\n\
         call_user_func_array(): Argument #2 ($args) must be of type array, null given\n\
         null",
    );
}

/// A throwing array `+`, spread or builtin releases the temporary operands it abandons.
#[test]
fn test_abandoned_operands_are_released() {
    assert_clean(
        r#"
for ($i = 0; $i < 3; $i++) {
    try { $r = n($argc) + [$i, 2]; } catch (TypeError $e) { echo $e->getMessage(), "|"; }
    try { $r = ["k" => $i] + h($argc); } catch (TypeError $e) { echo $e->getMessage(), "|"; }
    try { $r = array_merge([4, 2], n($argc)); } catch (TypeError $e) { echo "merge|"; }
    try { $r = [$i, ...n($argc)]; } catch (Error $e) { echo get_class($e), "|"; }
    try { $r = ["a" => [$i], ...h($argc), "z" => 1]; } catch (Error $e) { echo $e->getMessage(), "|"; }
    try { $t = s($argc); array_push($t, str_repeat("x", $i + 2)); } catch (TypeError $e) { echo "push\n"; }
}
"#,
        &"Unsupported operand types: null + array|Unsupported operand types: array + null|merge|Error|Only arrays and Traversables can be unpacked, null given|push\n"
            .repeat(3),
    );
}

/// PHP checks a by-reference array after the later arguments ran, and a by-value one as it was.
#[test]
fn test_null_check_follows_argument_evaluation() {
    assert_clean(
        r#"
$a = n($argc); array_splice($a, 0, count($a = n(0)) - 2); echo json_encode($a), "|";
$b = n($argc);
try { echo in_array(3, $b, ($b = n(0)) === null); } catch (TypeError $e) { echo "by value|", count($b); }
"#,
        "[1,2]|by value|3",
    );
}

/// `(array)` turns the hidden null into an empty array, and the same code on live arrays still
/// reads and writes them.
#[test]
fn test_array_cast_and_live_arrays() {
    assert_clean(
        r#"
echo json_encode((array) n($argc)), json_encode((array) h($argc)), "|";
$a = n(0); $a[] = 5; array_push($a, 6); echo implode(",", $a), ":", max($a), ":", json_encode($a + [9]), "|";
$b = h(0); $b["z"] = 3; echo json_encode($b + ["w" => 4]), array_sum($b);
"#,
        r#"[][]|3,1,2,5,6:6:[3,1,2,5,6]|{"x":2,"y":1,"z":3,"w":4}6"#,
    );
}
