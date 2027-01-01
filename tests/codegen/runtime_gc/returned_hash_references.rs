//! Purpose:
//! Verifies hash locals that take a reference entry (`$a["b"] = &$x;`): the values read back
//! correctly through builtins, inside and outside the function, and nothing leaks.
//!
//! Called from:
//! - The runtime GC codegen integration suite.
//!
//! Key details:
//! - Binding the entry boxes every value of the hash, so its checked type must carry boxed
//!   values. Under a concrete type, `array_map` printed an address and `in_array` missed values.
//! - `returned_array_references.rs` covers packed arrays, which also change storage at the bind.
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

/// The reported program: `array_map` and `in_array` read a returned hash with a reference entry.
#[test]
fn test_builtins_read_a_returned_hash_with_a_reference_entry() {
    assert_clean(
        r#"<?php function f() { $a = ["a" => 10, "b" => 20]; $x = 1; $a["b"] = &$x; return $a; }
$m = array_map(fn($v) => $v * 2, f()); echo $m["b"], "\n"; echo in_array(1, f()) ? "y" : "n", "\n";
"#,
        "2\ny\n",
    );
}

/// String values, new keys, integer keys and the untouched entries all read as boxed values.
#[test]
fn test_every_value_of_a_reference_bound_hash_is_read_boxed() {
    assert_clean(
        r#"<?php
function strs() { $x = "p"; $a = ["a" => "q", "b" => "r"]; $a["b"] = &$x; return $a; }
$k = strs(); $m = array_map(fn($v) => $v . "!", $k); echo $m["a"], $m["b"], array_search("p", $k), implode(",", $k), "\n";
function added() { $x = 1; $a = ["a" => 10]; $a["c"] = &$x; $a[-2] = &$x; $a["d"] = 7; $a["a"] += 5; return $a; }
$k = added(); $m = array_map(fn($v) => $v * 2, $k); echo $m["a"], $m["c"], $m[-2], $m["d"], "\n";
echo array_sum($k), json_encode($k), "\n"; $z = array_values($k); echo $z[0] + $z[1], "\n";
"#,
        "q!p!bq,p\n302214\n24{\"a\":15,\"c\":1,\"-2\":1,\"d\":7}\n16\n",
    );
}

/// The bind may run on some paths, in a loop that can run zero times, or after an early return.
#[test]
fn test_conditional_and_loop_binds_type_the_hash_on_every_path() {
    assert_clean(
        r#"<?php
function loop($n) { $x = 1; $a = ["a" => 10, "b" => 20]; for ($i = 0; $i < $n; $i++) { echo $a["b"], ","; $a["b"] = &$x; } return $a; }
$m = array_map(fn($v) => $v * 2, loop($argc + 1)); echo $m["b"], "\n";
$m = array_map(fn($v) => $v * 2, loop($argc - 1)); echo $m["b"], "\n";
function branch($n) { $x = 1; $a = ["a" => 10, "b" => 20]; if ($n > 0) { $a["b"] = &$x; } return $a; }
$m = array_map(fn($v) => $v * 2, branch($argc)); echo $m["b"], "\n";
$m = array_map(fn($v) => $v * 2, branch($argc - 1)); echo $m["b"], "\n";
function early($n) { $x = 1; $a = ["a" => 10, "b" => 20]; if ($n > 0) { return $a; } $a["b"] = &$x; return $a; }
$m = array_map(fn($v) => $v * 2, early($argc)); echo $m["b"], "\n";
$m = array_map(fn($v) => $v * 2, early($argc - 1)); echo $m["b"], "\n";
"#,
        "20,1,2\n40\n2\n40\n40\n2\n",
    );
}

/// The entry and its source stay one reference, in the binding scope and in the caller.
#[test]
fn test_reference_bound_hash_keeps_aliasing_its_source() {
    assert_clean(
        r#"<?php
$a = ["a" => 10, "b" => 20]; $x = 1; $a["b"] = &$x; $m = array_map(fn($v) => $v * 2, $a); echo $m["b"], "\n";
$x = 9; echo $a["b"], in_array(9, $a) ? "y" : "n", "\n"; $a["b"] = 4; echo $x, "\n";
function g(&$y) { $l = ["a" => 0]; $l["a"] = &$y; $l["a"] = 3; return $l; }
$v = $argc; $k = g($v); echo $v, $k["a"], "\n"; $k["a"] = 6; echo $v, in_array(6, $k) ? "y" : "n", "\n";
"#,
        "2\n9y\n4\n33\n6y\n",
    );
}

/// A declared `array<K, V>` local still accepts the bind, updates and reads of its values.
#[test]
fn test_declared_map_accepts_reference_entries() {
    assert_clean(
        r#"<?php
function f(): int { array<string, int> $a = ["a" => 10, "b" => 20]; $x = 1; $a["b"] = &$x; $x = 4; $a["a"] = 11; int $z = $a["b"]; return array_sum($a) + $z; }
echo f(), "\n";
function g() { array<string, int> $a = ["a" => 10, "b" => 20]; $x = 1; $a["b"] = &$x; return $a; }
$m = array_map(fn($v) => $v * 2, g()); echo $m["a"], $m["b"], "\n";
function h(int $n) { array<string, int> $a = ["a" => 10]; $x = 1; for ($i = 0; $i < $n; $i++) { $a["k" . $i] = (int) $i; $a["b"] = &$x; } return $a; }
$m = array_map(fn($v) => $v * 2, h($argc + 1)); echo $m["b"], $m["k1"], $m["a"], "\n";
function r(bool $c): array<string, int> { array<string, int> $a = ["a" => 10, "b" => 20]; if ($c) { return $a; } $x = 1; $a["b"] = &$x; return $a; }
$m = array_map(fn($v) => $v * 2, r($argc > 5)); echo $m["b"], in_array(1, r($argc > 5)) ? "y" : "n", "\n";
$m = array_map(fn($v) => $v * 2, r($argc > 0)); echo $m["b"], in_array(1, r($argc > 0)) ? "y" : "n", "\n";
"#,
        "19\n202\n2220\n2y\n40n\n",
    );
}

/// A hash that binds a typed by-reference parameter is boxed like any other, whether the write
/// creates the hash or finds it. `typed_parameter_references.rs` covers the parameter's side.
#[test]
fn test_typed_reference_parameter_binds_box_the_hash() {
    assert_clean(
        r#"<?php
function branch(int &$y) { $l = ["a" => 0, "b" => 3]; if ($y > 2) { $l["b"] = &$y; } echo $l["b"], $y, "\n"; return $l; }
$v = 7; $m = array_map(fn($v) => $v * 2, branch($v)); echo $m["b"], "\n";
$v = 1; $m = array_map(fn($v) => $v * 2, branch($v)); echo $m["b"], "\n";
function created(int &$y) { $l["b"] = &$y; return $l; }
$v = 4; $k = created($v); $m = array_map(fn($v) => $v * 2, $k); echo $m["b"], in_array(4, $k) ? "y" : "n", "\n";
function text(string &$y) { $l = ["a" => "a"]; $l["a"] = &$y; $l["a"] = "in"; return $l; }
$s = "q" . $argc; $m = array_map(fn($v) => $v . "!", text($s)); echo $m["a"], "\n";
"#,
        "77\n14\n31\n6\n8y\nin!\n",
    );
}
