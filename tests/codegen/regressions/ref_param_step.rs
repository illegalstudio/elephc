//! Purpose:
//! A widened by-reference scalar parameter that is stepped with `++`/`--` keeps php's overflow
//! semantics while its reads and the stepped store skip the per-call cell lookups.
//!
//! Called from:
//! - `cargo test --test codegen_tests` through Rust's test harness.
//!
//! Key details:
//! - Every expected string is `php -n` 8.5's output on the same program.
//! - The cheap paths are asserted on the emitted assembly: a parameter cell the callee retained
//!   at entry reads through `__rt_reference_cell_canonical_retained`, and an in-place step drops
//!   its extra owner without an exception-preserving release.

use crate::support::*;

const STEP_PROGRAM: &str = r#"<?php
function inc(int &$x) { $x++; }
function dec(int &$x) { --$x; }
$n = PHP_INT_MAX;
inc($n);
var_dump($n);
$m = PHP_INT_MIN;
dec($m);
var_dump($m);
$k = 5;
for ($i = 0; $i < 10; $i++) { inc($k); dec($k); inc($k); }
var_dump($k);
echo $k, "\n";
"#;

/// php: overflow promotes to float, in-range steps stay int.
#[test]
fn test_ref_param_step_keeps_overflow_semantics() {
    let out = compile_and_run(STEP_PROGRAM);
    assert_eq!(
        out,
        "float(9.223372036854776E+18)\nfloat(-9.223372036854776E+18)\nint(15)\n15\n"
    );
}

const ADD_PROGRAM: &str = r#"<?php
function add(int &$x) { $x = $x + 5; }
function addf(float &$x) { $x += 2; }
function addm(&$x) { $x += 3; }
function addn(?int &$x) { $x = $x + 1; }
$a = PHP_INT_MAX - 2; add($a); var_dump($a);
$b = 10; add($b); add($b); var_dump($b);
$f = 1.5; addf($f); var_dump($f);
$s = "7"; addm($s); var_dump($s);
$t = "1.5"; addm($t); var_dump($t);
$n = null; addm($n); var_dump($n);
$bo = true; addm($bo); var_dump($bo);
$z = 4; $y = &$z; addm($z); var_dump($y, $z);
$m = null; addn($m); var_dump($m);
$arr = [1]; try { addm($arr); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
$x1 = 5; $copy = $x1; addm($x1); var_dump($x1, $copy);
for ($i = 0; $i < 3; $i++) { addm($x1); } var_dump($x1);
$big = PHP_INT_MAX; addm($big); addm($big); var_dump($big);
"#;

/// `$x = $x + k` and `$x += k` on a widened by-reference parameter: php's overflow, float,
/// numeric-string, null, bool and array semantics, and an aliased box that must not change.
#[test]
fn test_ref_param_add_literal_keeps_php_semantics() {
    let out = compile_and_run(ADD_PROGRAM);
    assert_eq!(
        out,
        "float(9.223372036854776E+18)\nint(20)\nfloat(3.5)\nint(10)\nfloat(4.5)\nint(3)\nint(4)\nint(7)\nint(7)\nint(1)\nUnsupported operand types: array + int\nint(8)\nint(5)\nint(17)\nfloat(9.223372036854776E+18)\n"
    );
}

/// The in-place add helper is what the widened parameter's literal addition calls.
#[test]
fn test_ref_param_add_literal_uses_the_in_place_helper() {
    let (out, assembly) = compile_and_run_with_heap_debug_and_asm(ADD_PROGRAM);
    assert!(out.success, "{}", out.stderr);
    assert!(out.stdout.starts_with("float(9.223372036854776E+18)\n"), "{}", out.stdout);
    assert!(assembly.contains("__rt_mixed_add_int"), "the literal add must use __rt_mixed_add_int");
}

const SUB_PROGRAM: &str = r#"<?php
function dec(int &$x) { $x -= 2; $x = $x - 1; }
function add(int &$x) { $x += 2; $x = $x + 1; $x++; }
$a = 10;
for ($i = 0; $i < 5; $i++) { dec($a); add($a); }
echo $a, "\n";
function big(int &$x) { $x -= 9223372036854775807; $x -= 10; }
$b = 5;
big($b);
var_dump($b);
function over(int &$x) { $x += 9223372036854775807; $x += 1; }
$c = 5;
over($c);
var_dump($c);
function fl(&$x) { $x -= 1; $x += 2; }
$d = 1.5; fl($d); var_dump($d);
$e = "7"; fl($e); var_dump($e);
$n = null; fl($n); var_dump($n);
$t = true; fl($t); var_dump($t);
$s = "abc";
try { fl($s); } catch (TypeError $ex) { echo $ex->getMessage(), "\n"; }
$arr = [1];
try { fl($arr); } catch (TypeError $ex) { echo $ex->getMessage(), "\n"; }
function sh(&$x) { $y = &$x; $x -= 3; $y -= 3; }
$f = 20; sh($f); echo $f, "\n";
"#;

/// `$x -= k` and `$x = $x - k` share the add helper's operator parameter: php's overflow, float,
/// numeric-string, null, bool results and the TypeError texts that name `-`.
#[test]
fn test_ref_param_sub_literal_keeps_php_semantics() {
    let out = compile_and_run(SUB_PROGRAM);
    assert_eq!(
        out,
        "15\nfloat(-9.223372036854776E+18)\nfloat(9.223372036854776E+18)\nfloat(2.5)\nint(8)\nint(1)\nint(2)\nUnsupported operand types: string - int\nUnsupported operand types: array - int\n14\n"
    );
}

/// The subtraction entry of the shared helper is what the widened parameter's literal subtraction calls.
#[test]
fn test_ref_param_sub_literal_uses_the_in_place_helper() {
    let (out, assembly) = compile_and_run_with_heap_debug_and_asm(SUB_PROGRAM);
    assert!(out.success, "{}", out.stderr);
    assert!(out.stdout.starts_with("15\n"), "{}", out.stdout);
    assert!(assembly.contains("__rt_mixed_sub_int"), "the literal subtraction must use __rt_mixed_sub_int");
}

/// The retained-cell read and the in-place count drop are emitted for the stepped parameter.
#[test]
fn test_ref_param_step_uses_the_retained_cell_paths() {
    let (out, assembly) = compile_and_run_with_heap_debug_and_asm(STEP_PROGRAM);
    assert!(out.success, "{}", out.stderr);
    assert!(
        assembly.contains("__rt_reference_cell_canonical_retained"),
        "a retained parameter cell must read through the retained lookup"
    );
    assert!(
        assembly.contains("ref_cell_store_incremented"),
        "an in-place step must drop its extra owner in place"
    );
}
