//! Purpose:
//! Verifies typed by-reference parameters (`int &$y`) that a function binds into a hash entry
//! (`$l["b"] = &$y;`): entry, parameter and caller stay one reference, and nothing leaks.
//!
//! Called from:
//! - The runtime GC codegen integration suite.
//!
//! Key details:
//! - The entry owns a cell with a boxed payload. The parameter used to keep writing a raw value
//!   into it, which crashed, and the caller's variable was detached from it.
//! - The checker gives such a parameter `mixed` storage (`types::checker::boxed_ref_params`), so
//!   the declared type is checked and converted on entry.
//! - `returned_array_references.rs` covers packed arrays, which keep raw parameter storage.
//! - Every program runs with heap debugging and must end with a clean leak summary.

use crate::support::*;

/// Asserts the output of a program and that it releases every heap block.
fn assert_clean(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "program failed for: {source}\n{}", out.stderr);
    assert_eq!(out.stdout, expected, "wrong output for: {source}");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "leaked for: {source}\n{}",
        out.stderr
    );
}

/// The first reported program: a write through the parameter after the bind crashed.
#[test]
fn test_typed_parameter_write_after_a_hash_bind_reaches_the_entry() {
    assert_clean(
        r#"<?php function ri(int &$y) { $l = ["a" => 5, "b" => 6]; $l["b"] = &$y; $y = 9; echo $l["b"], "\n"; } $v = 4; ri($v);"#,
        "9\n",
    );
}

/// The second reported program: binding the same parameter again in a loop crashed.
#[test]
fn test_typed_parameter_can_be_bound_into_a_hash_repeatedly() {
    assert_clean(
        r#"<?php function repeat(int &$y) { $l = ["a" => 0, "b" => 3]; for ($i = 0; $i < 3; $i++) { $l["b"] = &$y; } echo $l["b"], $y, "\n"; } $v = 7; repeat($v);"#,
        "77\n",
    );
}

/// The third reported program: the bind detached the caller's variable and leaked.
#[test]
fn test_typed_parameter_write_after_a_hash_bind_reaches_the_caller() {
    assert_clean(
        r#"<?php function ri(int &$y) { $l = ["b" => 1]; $l["b"] = &$y; $y = 5; } $v = 4; ri($v); echo $v, "\n";"#,
        "5\n",
    );
}

/// The fourth reported program: a packed array promoted by a string-key bind leaked.
#[test]
fn test_typed_parameter_bind_that_promotes_a_packed_array_does_not_leak() {
    assert_clean(
        r#"<?php function ri(int &$y) { $l = [5, 6]; $l["b"] = &$y; return $l; } $v = 4; $k = ri($v); echo $k["b"], "\n";"#,
        "4\n",
    );
}

/// Every declared type shares its cell, in both directions and after the call returned.
#[test]
fn test_every_declared_type_aliases_the_entry_and_the_caller() {
    assert_clean(
        r#"<?php
function i(int &$y) { $l = ["b" => 1]; $l["b"] = &$y; $y++; return $l; }
$i = 4; $k = i($i); echo $i; $k["b"] = 8; echo $i; $i = 2; echo $k["b"], "\n";
function s(string &$y) { $l = ["b" => "x"]; $l["b"] = &$y; $y .= "!"; return $l; }
$s = "q" . $argc; $k = s($s); echo $s; $k["b"] .= "?"; echo $s, "\n";
function f(float &$y) { $l = ["b" => 1.5]; $l["b"] = &$y; $y *= 2; return $l; }
$f = 1.25; $k = f($f); echo $f, $k["b"], "\n";
function b(bool &$y) { $l = ["b" => true]; $l["b"] = &$y; $y = !$y; return $l; }
$b = true; $k = b($b); var_dump($b, $k["b"]);
function n(?int &$y) { $l = ["b" => 1]; $l["b"] = &$y; $y = null; return $l; }
$n = 3; $k = n($n); var_dump($n, $k["b"]);
class D { public $p = 1; }
function o(D &$y) { $l = ["b" => 1]; $l["b"] = &$y; $y->p = 2; $y = new D; $y->p = 3; return $l; }
$o = new D; $k = o($o); echo $o->p, $k["b"]->p, "\n";
"#,
        "582\nq1!q1!?\n2.52.5\nbool(false)\nbool(false)\nNULL\nNULL\n33\n",
    );
}

/// The bind may run on one path only, after writes, or with the parameter's own local alias.
#[test]
fn test_conditional_and_aliased_binds_keep_one_reference() {
    assert_clean(
        r#"<?php
function maybe(int &$y, $c) { $l = ["b" => 1]; if ($c) { $l["b"] = &$y; } $y = 9; echo $l["b"]; }
$v = 4; maybe($v, $argc > 0); echo $v; $v = 4; maybe($v, $argc > 9); echo $v, "\n";
function alias(int &$y) { $z = &$y; $l = ["b" => 1]; $l["b"] = &$z; $z = 6; echo $l["b"], $y; }
$w = 4; alias($w); echo $w, "\n";
function thrown(int &$y) { $l = ["b" => 1]; $l["b"] = &$y; $y = 5; throw new Exception("e"); }
$u = 4; try { thrown($u); } catch (Exception $e) { echo $e->getMessage(), $u, "\n"; }
"#,
        "9919\n666\ne5\n",
    );
}

/// A parameter that is only forwarded shares the boxed cell of the function that binds it.
#[test]
fn test_a_forwarding_typed_parameter_shares_the_bound_cell() {
    assert_clean(
        r#"<?php
function ri(int &$y) { $l = ["b" => 1]; $l["b"] = &$y; $y = 5; return $l; }
function outer(int &$a) { $k = ri($a); echo $a; $k["b"] = 7; echo $a; }
$v = 4; outer($v); echo $v, "\n";
"#,
        "577\n",
    );
}

/// Interface, trait and override dispatch reach every implementation with the same cell, also
/// those that do not bind the parameter themselves.
#[test]
fn test_method_families_agree_on_the_parameter_cell() {
    assert_clean(
        r#"<?php
interface I { function f(int &$y); }
trait T { function f(int &$y) { $l = ["b" => 1]; $l["b"] = &$y; $y = 5; } }
class A implements I { use T; }
class B implements I { function f(int &$y) { $y = 6; } }
class U { use T; }
class V extends U { function f(int &$y) { $y += 7; } }
function go(I $i) { $v = 1; $i->f($v); echo $v; }
go(new A); go(new B);
foreach ([new U, new V] as $o) { $v = 1; $o->f($v); echo $v; }
"#,
        "5658",
    );
}

/// Closures, first-class callables and `call_user_func_array` pass the caller's cell.
#[test]
fn test_closures_and_callables_share_the_bound_cell() {
    assert_clean(
        r#"<?php
$f = function (int &$y) { $l = ["b" => 1]; $l["b"] = &$y; $y = 9; return $l; };
$v = 4; $k = $f($v); echo $v; $k["b"] = 2; echo $v;
$w = 4; (function (int &$z) { $l = ["b" => 1]; $l["b"] = &$z; $z = 3; echo $l["b"]; })($w); echo $w;
function dbl(int &$y) { $l = ["b" => 1]; $l["b"] = &$y; $y *= 2; }
$g = dbl(...); $u = 4; $g($u); echo $u; $t = 5; call_user_func_array("dbl", [&$t]); echo $t, "\n";
"#,
        "9233810\n",
    );
}

/// Entry converts the argument in place and rejects a value the declaration does not accept.
#[test]
fn test_entry_checks_and_converts_against_the_declared_type() {
    assert_clean(
        r#"<?php
function i(int &$y) { $l = ["b" => 1]; $l["b"] = &$y; var_dump($l["b"]); }
function s(string &$y) { $l = ["b" => "a"]; $l["b"] = &$y; }
function n(?int &$y) { $l = ["b" => 1]; $l["b"] = &$y; }
$a = true; i($a); var_dump($a); $b = 12; s($b); var_dump($b); $c = "7"; n($c); var_dump($c);
$d = "no"; try { i($d); } catch (TypeError $e) { echo "TypeError\n"; } var_dump($d);
"#,
        "int(1)\nint(1)\nstring(2) \"12\"\nint(7)\nTypeError\nstring(2) \"no\"\n",
    );
}

/// The entry check follows the declaring file's `strict_types`, whose one conversion is
/// int to float.
#[test]
fn test_entry_conversion_follows_strict_types() {
    assert_clean(
        r#"<?php declare(strict_types=1);
function f(float &$y) { $l = ["b" => 1.5]; $l["b"] = &$y; $y += 0.5; }
function pick(mixed $v) { try { f($v); var_dump($v); } catch (TypeError $e) { echo "TypeError\n"; } }
pick(1); pick("1.5");
"#,
        "float(1.5)\nTypeError\n",
    );
}

/// A generator converts its argument when it is called, and shares the cell while it runs.
#[test]
fn test_generator_parameter_is_converted_at_the_call() {
    assert_clean(
        r#"<?php
function g(int &$y) { $l = ["b" => 1]; $l["b"] = &$y; yield $y; $y = 5; yield $l["b"]; }
$v = "4"; $g = g($v); var_dump($v); $v = 6; foreach ($g as $q) { echo $q; } echo $v, "\n";
$z = "no"; try { g($z); echo "bad"; } catch (TypeError $e) { echo "TypeError\n"; }
"#,
        "int(4)\n655\nTypeError\n",
    );
}

/// A call from a runtime `eval` stages the boxed cell the compiled parameter expects, not the raw
/// slot its declaration suggests. The result goes back to the caller's variable.
#[test]
fn test_dynamic_eval_passes_the_boxed_cell() {
    assert_clean(
        r#"<?php
function ri(int &$y) { $l = ["b" => 1]; $l["b"] = &$y; $y = 5; }
class A { function m(int &$y) { $l = ["b" => 1]; $l["b"] = &$y; $y = 6; } }
eval($argc > 0 ? '$v = 4; ri($v); echo $v; $s = "7"; ri($s); var_dump($s); $a = new A; $a->m($v); echo $v;' : '');
"#,
        "5int(5)\n6",
    );
}
