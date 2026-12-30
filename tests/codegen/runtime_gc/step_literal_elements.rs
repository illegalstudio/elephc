//! Purpose:
//! Verifies the type of `++`/`--` elements inside array literals.
//!
//! Called from:
//! - The runtime GC codegen integration suite.
//!
//! Key details:
//! - Every program asserts a clean heap summary along with PHP's output.
//! - A step was typed `int` whatever it stepped, so a float was cast or its bits reinterpreted.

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

/// Float steps keep their fraction in list and keyed literals, alone or beside an int.
#[test]
fn test_float_step_in_array_literal() {
    assert_clean(
        r#"<?php
function l1() { $x = 1.5; $a = [$x++]; return $a; }
function l3() { $x = 1.5; $a = [++$x, 2]; var_dump($a[0]); }
function keyed() { $x = 1.5; $a = ["k" => $x--, "j" => --$x]; var_dump($a["k"], $a["j"], $x); }
function pushed() { $x = 0.5; $o = []; for ($i = 0; $i < 3; $i++) { $o[] = [$x++, $i]; } var_dump($o[2][0], $o[2][1]); }
var_dump(l1()[0]); l3(); keyed(); pushed();
"#,
        "float(1.5)\nfloat(2.5)\nfloat(1.5)\nfloat(-0.5)\nfloat(-0.5)\nfloat(2.5)\nint(2)\n",
    );
}

/// Steps of an int, a numeric string and a null yield PHP's value.
#[test]
fn test_other_steps_in_array_literal() {
    assert_clean(
        r#"<?php
function ints() { $i = 0; $a = [$i++, $i++, ++$i]; return array_sum($a); }
function text() { $s = "9"; $a = [$s++]; var_dump($a[0]); $b = [++$s]; var_dump($b[0]); }
function none() { $n = null; $a = [$n++, ++$n]; var_dump($a[0], $a[1]); }
var_dump(ints()); text(); none();
"#,
        "int(4)\nstring(1) \"9\"\nint(11)\nNULL\nint(2)\n",
    );
}

/// `[++$k]` and `[--$k]` store the float an overflowing int step becomes.
#[test]
fn test_overflowing_int_step_in_array_literal() {
    assert_clean(
        r#"<?php
function up(int $k) { $a = [++$k]; var_dump($a); }
function down(int $k) { $a = ["d" => --$k, "k" => $k]; var_dump($a["d"], $a["k"]); }
function pair(int $k) { $a = [++$k, 1, $k++]; var_dump($a[0], $a[1], $a[2]); }
up(PHP_INT_MAX); down(PHP_INT_MIN); pair($argc);
"#,
        "array(1) {\n  [0]=>\n  float(9.223372036854776E+18)\n}\n\
         float(-9.223372036854776E+18)\nfloat(-9.223372036854776E+18)\nint(2)\nint(1)\nint(2)\n",
    );
}
