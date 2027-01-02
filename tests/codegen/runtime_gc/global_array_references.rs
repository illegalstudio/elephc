//! Purpose:
//! Regression tests for `[&$x]` array elements whose variable is a program-wide global.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Another function declares `global $x`, so the variable's value lives in the global symbol
//!   instead of a frame slot. The element used to bind that unused slot, and the callee's write
//!   freed the value the symbol still pointed at.
//! - Expected output was cross-checked with PHP 8.3.

use crate::support::*;

/// Runs one fixture under heap debugging and requires PHP's output and a clean heap.
fn assert_clean(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={:?} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected, "stderr={}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A callee named at run time writes back into the global, whether or not it was unset first.
#[test]
fn test_global_reference_argument_array_updates_the_global() {
    for unset in ["", "unset($x);"] {
        assert_clean(&format!(r#"<?php function other() {{ global $x; return $x; }}
$x = $argc > 5 ? "s" : 1;
{unset}
$f = "s2";
function s2(mixed &$v) {{ $v = 42; }}
call_user_func_array($f, [&$x]);
echo $GLOBALS["x"], "|", $x, "|", other();
"#), "42|42|42");
    }
}

/// Closures, named and variadic arguments, stored arrays, throws and `global` aliases all bind it.
#[test]
fn test_global_reference_argument_array_call_forms() {
    assert_clean(r#"<?php function other() { global $x; return $x; }
$x = $argc > 5 ? "s" : 1;
$noop = function (mixed &$v) { };
call_user_func_array($noop, [&$x]);
echo $GLOBALS["x"], "|";
$append = function (mixed &$v) { $v = "abc" . $v; };
for ($i = 0; $i < 2; $i++) { call_user_func_array($append, [&$x]); }
echo $x, "|";
function set(mixed &$v) { $v = 42; }
$f = "set";
call_user_func_array($f, ["v" => &$x]);
echo other(), "|";
function variadic(&...$items) { $items[0] = "first"; $items[1] = "second"; }
$y = 3;
$f = "variadic";
call_user_func_array($f, [&$x, &$y]);
echo $x, $y, other(), "|";
function push(mixed &$v) { $v[] = 5; }
$x = [1];
$f = "push";
$args = [&$x];
call_user_func_array($f, $args);
$x[] = 6;
echo json_encode(other()), json_encode($args), "|";
function fail(mixed &$v) { $v = "kept"; throw new Exception("e"); }
$f = "fail";
try { call_user_func_array($f, [&$x]); } catch (Exception $e) { echo $e->getMessage(); }
echo $x, "|";
function viaAlias() { global $x; $f = "set"; call_user_func_array($f, [&$x]); echo $x; }
viaAlias();
echo $x;
"#, "1|abcabc1|42|firstsecondfirst|[1,5,6][[1,5,6]]|ekept|4242");
}

/// Writes through the element and through the global reach each other, and copies stay detached.
#[test]
fn test_global_reference_array_element_shares_the_global() {
    assert_clean(r#"<?php function other() { global $x; return $x; }
$x = $argc > 5 ? "s" : 1;
$a = [&$x];
$b = ["k" => &$x];
$a[0] = 5;
echo $x, $b["k"], other(), "|";
$b["k"] = "s" . $argc;
echo $x, $a[0], "|";
$x = 7;
$copy = $x;
$list = [$x];
$x = 8;
echo $copy, $list[0], $a[0], $b["k"], "|";
$x = [1];
$a[0][] = 2;
echo json_encode(other());
"#, "555|s1s1|7788|[1,2]");
}

/// `unset` ends only the global's own binding, and an undefined global is created silently.
#[test]
fn test_global_reference_array_element_survives_unset() {
    assert_clean(r#"<?php function other() { global $x; return $x; }
function undefined() { global $z; return $z; }
$x = $argc > 5 ? "s" : 1;
$a = [&$x];
unset($x);
$a[0] = 9;
echo $a[0], isset($x) ? "set" : "unset", "|";
$x = 5;
echo $x, other(), $a[0], "|";
function drop() { unset($GLOBALS["x"]); }
$b = [&$x];
drop();
echo $b[0], "|";
$c = [&$z];
echo $z ?? "null", "|";
$c[0] = 3;
echo $z, undefined(), "|";
class D { public function __destruct() { echo "d"; } }
$x = new D;
$c = [&$x];
unset($x);
echo "kept";
$c = null;
echo "end";
"#, "9unset|559|5|null|33|keptdend");
}

/// A superglobal shares its storage with the element too, and `unset` leaves the element alone.
#[test]
fn test_superglobal_reference_array_element_survives_unset() {
    assert_clean(r#"<?php
$_GET = ["a" => 1];
$a = [&$_GET];
$_GET["b"] = 2;
$a[0]["c"] = 3;
echo json_encode($_GET), "|";
unset($_GET);
echo json_encode($a), isset($_GET) ? "set" : "unset", "|";
function local() {
    $_POST = ["a" => 1];
    $a = [&$_POST];
    unset($_POST);
    echo json_encode($a), isset($_POST) ? "set" : "unset";
    $_POST = ["b" => 5];
    echo json_encode($a), json_encode($_POST);
}
local();
"#, r#"{"a":1,"b":2,"c":3}|[{"a":1,"b":2,"c":3}]unset|[{"a":1}]unset[{"a":1}]{"b":5}"#);
}

/// `$a[0] = &$x` binds the element to the global's value, whatever function writes it afterwards.
#[test]
fn test_global_reference_element_assignment_shares_the_global() {
    assert_clean(r#"<?php function set($v) { global $x; $x = $v; }
$x = "str" . $argc;
$a = [];
$a[0] = &$x;
set("other" . $argc);
echo $a[0], $x, "|";
$a[0] = 7;
echo $x, "|";
$b = ["k" => 1];
$b["k"] = &$x;
unset($x);
$a[0] = "z" . $argc;
echo $b["k"], isset($x) ? "set" : "unset", "|";
set("fresh");
echo $x, $a[0];
"#, "other1other1|7|z1unset|freshz1");
}

/// `$a[0] = &$_GET` shares the superglobal's storage, although no local is bound to it.
#[test]
fn test_superglobal_reference_element_assignment_shares_the_superglobal() {
    assert_clean(r#"<?php
$_GET = ["a" => 1];
$a = [0];
$a[0] = &$_GET;
$a[0]["c"] = 3;
echo json_encode($_GET), "|";
unset($_GET);
echo json_encode($a), isset($_GET) ? "set" : "unset";
"#, r#"{"a":1,"c":3}|[{"a":1,"c":3}]unset"#);
}
