//! Purpose:
//! Integration tests for the return type of a function, method or closure whose returns have
//! different types. The inferred types were joined by absorption (a string absorbed an int, a
//! float absorbed an int, an array was absorbed by a string), so `return 1;` beside
//! `return "no";` printed `string(1) "1"` and `return 1;` beside `return 2.5;` printed
//! `float(1)`; a returned value must keep its own type.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Expected values are real `php` 8.5 output for the same fixtures.
//! - Runtime values come from `$argc`, so constant folding cannot hollow a probe.
//! - The last test pins the other direction: returns that agree keep an unboxed return type.

use crate::support::*;

/// Emits the optimized EIR module text of `source`.
fn emitted_ir(source: &str) -> String {
    let dir = make_cli_test_dir("elephc_soundness_return_joins_ir");
    let path = dir.join("main.php");
    std::fs::write(&path, source).unwrap();
    let output = elephc_cli_command(&dir).arg("--emit-ir").arg(&path).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    std::fs::remove_dir_all(dir).unwrap();
    String::from_utf8(output.stdout).unwrap()
}

/// Returns the return type the EIR header of the function `header` declares.
fn declared_return(ir: &str, header: &str) -> String {
    let line = ir
        .lines()
        .find(|line| line.contains(header))
        .unwrap_or_else(|| panic!("missing {header} in:\n{ir}"));
    line.split("->").nth(1).unwrap_or("").split_whitespace().next().unwrap_or("").to_string()
}

/// Hint-less returns of different types keep each value's type instead of one absorbing the others.
#[test]
fn test_returns_of_different_types_keep_their_own_type() {
    let out = compile_and_run(
        r#"<?php
function pick($x) { if ($x) return 1; return "no"; }
var_dump(pick($argc));
var_dump(pick($argc - 1));
function ie($x) { if ($x > 5) return 2.5; return 1; }
var_dump(ie($argc));
var_dump(ie($argc + 9));
function arrs($x) { if ($x) return [1]; return "s"; }
var_dump(arrs($argc));
var_dump(arrs($argc - 1));
function bs($x) { if ($x) return true; return "s"; }
var_dump(bs($argc));
function ia($x) { if ($x) return 1; return [1, 2]; }
var_dump(ia($argc));
var_dump(ia($argc - 1));
function s3($x) { if ($x == 1) return 1; if ($x == 2) return 2.5; return "t"; }
var_dump(s3($argc), s3($argc + 1), s3($argc + 2));
function fs($x) { if ($x) return 1.5; return "no"; }
var_dump(fs($argc), fs($argc - 1));
"#,
    );
    assert_eq!(
        out,
        r#"int(1)
string(2) "no"
int(1)
float(2.5)
array(1) {
  [0]=>
  int(1)
}
string(1) "s"
bool(true)
int(1)
array(2) {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
int(1)
float(2.5)
string(1) "t"
float(1.5)
string(2) "no"
"#
    );
}

/// The same fold for closures, arrow functions, methods and the array_map result.
#[test]
fn test_closure_method_and_array_map_returns_keep_their_own_type() {
    let out = compile_and_run(
        r#"<?php
$d = fn($x) => $x ? 1 : "no";
var_dump($d($argc));
var_dump(array_map(fn($x) => $x > 0 ? 1 : "neg", [$argc, -1]));
$c = function ($x) { if ($x) { return 1; } return "no"; };
var_dump($c($argc));
var_dump($c($argc - 1));
class M {
    function m($x) { if ($x) return 1; return "no"; }
    static function s($x) { if ($x > 3) return 1.5; return 2; }
}
var_dump((new M)->m($argc), (new M)->m($argc - 1), M::s($argc), M::s($argc + 9));
$e = fn($x) => $x > 5 ? 2.5 : 1;
var_dump($e($argc), $e($argc + 9));
var_dump(array_map(function ($x) { if ($x > 0) { return 1; } return 0.5; }, [$argc, -1]));
"#,
    );
    assert_eq!(
        out,
        r#"int(1)
array(2) {
  [0]=>
  int(1)
  [1]=>
  string(3) "neg"
}
int(1)
string(2) "no"
int(1)
string(2) "no"
int(2)
float(1.5)
int(1)
float(2.5)
array(2) {
  [0]=>
  int(1)
  [1]=>
  float(0.5)
}
"#
    );
}

/// Returns that agree keep their type, nullable returns keep the null arm.
#[test]
fn test_returns_of_one_type_stay_typed_and_correct() {
    let out = compile_and_run(
        r#"<?php
function same($x) { if ($x) return 1; return 2; }
function same_s($x) { if ($x) return "a"; return "b"; }
function nul($x) { if ($x) return "a"; return null; }
function flt($x) { if ($x) return 1.5; return 2.5; }
var_dump(same($argc) + 1, same_s($argc) . "!", nul($argc), flt($argc) * 2);
var_dump(nul($argc - 1));
"#,
    );
    assert_eq!(
        out,
        r#"int(2)
string(2) "a!"
string(1) "a"
float(3)
NULL
"#
    );
}

/// Returns of one type keep an unboxed return; returns of different types are boxed.
#[test]
fn test_return_representation_follows_whether_the_returns_agree() {
    let ir = emitted_ir(
        r#"<?php
function same($x) { if ($x) return 1; return 2; }
function same_s($x) { if ($x) return "a"; return "b"; }
function flt($x) { if ($x) return 1.5; return 2.5; }
function pick($x) { if ($x) return 1; return "no"; }
function ie($x) { if ($x > 5) return 2.5; return 1; }
echo same($argc), same_s($argc), flt($argc), pick($argc), ie($argc), "\n";
"#,
    );
    assert_eq!(declared_return(&ir, "function same("), "I64");
    assert_eq!(declared_return(&ir, "function same_s("), "Str");
    assert_eq!(declared_return(&ir, "function flt("), "F64");
    assert_eq!(declared_return(&ir, "function pick("), "Heap(Mixed)");
    assert_eq!(declared_return(&ir, "function ie("), "Heap(Mixed)");
}

/// A default whose untaken ternary arm is a lazy `parent::A` error is typed syntactically, and two
/// array arms of different shapes (a hash, a list, a list of another element type) join to an
/// array there instead of `mixed`, which an `array` parameter refuses.
#[test]
fn test_arrays_of_different_shapes_join_to_an_array() {
    let out = compile_and_run(
        r#"<?php
class D {
    const ON = true;
    public static function a(array $i = (self::ON ? [5 => 'max', ...['item']] : [parent::A])): array { return $i; }
    public static function b(array $i = (self::ON ? ['a' => 1] : [parent::A])): array { return $i; }
    public static function c(array $i = (self::ON ? [1, 2] : [parent::A])): array { return $i; }
}
echo json_encode(D::a()), json_encode(D::b()), json_encode(D::c()), "\n";
"#,
    );
    assert_eq!(out, "{\"5\":\"max\",\"6\":\"item\"}{\"a\":1}[1,2]\n");
}
