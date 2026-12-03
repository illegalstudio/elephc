//! Purpose:
//! Integration tests for the element type of an untyped variadic parameter. The collected tail
//! is one array whose element type every call site shares, but the first call site's argument
//! type used to stand for all of them, so a later call passing a string or a float had its
//! value read back as the first call's integer (`va(1, 2)` then `va("a", 1.5)` printed the
//! strings' pointer and the float's bits as integers).
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Expected values are real `php` 8.5 output for the same fixtures.
//! - Runtime values come from `$argc`, so constant folding cannot hollow a probe.
//! - The last tests pin the other direction: call sites that agree keep a typed element, and
//!   a function with callers the checker cannot see is `mixed`.

use crate::support::*;

/// Emits the optimized EIR module text of `source`.
fn emitted_ir(source: &str) -> String {
    let dir = make_cli_test_dir("elephc_soundness_variadic_elements_ir");
    let path = dir.join("main.php");
    std::fs::write(&path, source).unwrap();
    let output = elephc_cli_command(&dir).arg("--emit-ir").arg(&path).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    std::fs::remove_dir_all(dir).unwrap();
    String::from_utf8(output.stdout).unwrap()
}

/// Returns the EIR header line of the function whose header starts with `header`.
fn function_header(ir: &str, header: &str) -> String {
    ir.lines()
        .find(|line| line.contains(header))
        .unwrap_or_else(|| panic!("missing {header} in:\n{ir}"))
        .trim()
        .to_string()
}

/// An untyped variadic's element type joins every call site instead of keeping the first.
#[test]
fn test_variadic_elements_of_different_types_stay_distinct() {
    let out = compile_and_run(
        r#"<?php
function va(...$xs) { return $xs; }
va(1, 2);
var_dump(va("a", 1.5));
function vb(...$xs) { return $xs[0]; }
vb("s");
var_dump(vb(2.5 + $argc));
function vc(...$xs) { return count($xs); }
var_dump(vc(1, "a", 2.5));
function vd(...$xs) { $t = ""; foreach ($xs as $x) { $t .= $x . ","; } return $t; }
var_dump(vd(1, "a"), vd(2.5));
function ve($a, ...$rest) { return $rest; }
var_dump(ve(1, "x", 2));
var_dump(ve(1, 2.5));
function vf(...$xs) { return $xs; }
var_dump(vf(1, 2), vf(3));
function vg(...$xs) { return $xs; }
var_dump(vg(), vg("s"));
"#,
    );
    assert_eq!(
        out,
        r#"array(2) {
  [0]=>
  string(1) "a"
  [1]=>
  float(1.5)
}
float(3.5)
int(3)
string(4) "1,a,"
string(4) "2.5,"
array(2) {
  [0]=>
  string(1) "x"
  [1]=>
  int(2)
}
array(1) {
  [0]=>
  float(2.5)
}
array(2) {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
array(1) {
  [0]=>
  int(3)
}
array(0) {
}
array(1) {
  [0]=>
  string(1) "s"
}
"#
    );
}

/// A function also reached through call_user_func has callers the checker cannot enumerate.
#[test]
fn test_variadic_of_a_function_with_unseen_callers() {
    let out = compile_and_run(
        r#"<?php
function vu(...$xs) { return $xs; }
var_dump(vu(1, 2));
var_dump(call_user_func('vu', "a", 2.5));
function vs(...$xs) { return array_sum($xs); }
var_dump(vs(1, 2, 3));
"#,
    );
    assert_eq!(
        out,
        r#"array(2) {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
array(2) {
  [0]=>
  string(1) "a"
  [1]=>
  float(2.5)
}
int(6)
"#
    );
}

/// Method variadics keep distinct element types across call sites.
#[test]
fn test_method_variadics_keep_their_element_types() {
    let out = compile_and_run(
        r#"<?php
class V {
    function f(...$xs) { return $xs; }
    static function g(...$xs) { return $xs[0]; }
}
$v = new V;
$v->f(1, 2);
var_dump($v->f("a", 1.5));
V::g("s");
var_dump(V::g(2.5 + $argc));
var_dump(V::g(7));
"#,
    );
    assert_eq!(
        out,
        r#"array(2) {
  [0]=>
  string(1) "a"
  [1]=>
  float(1.5)
}
float(3.5)
int(7)
"#
    );
}

/// Spreads of different element types, null elements and a declared variadic.
#[test]
fn test_variadic_spread_and_typed_variadic_call_sites() {
    let out = compile_and_run(
        r#"<?php
function sp(...$xs) { return $xs; }
$ints = [1, 2];
$strs = ["a", "b"];
var_dump(sp(...$ints));
var_dump(sp(...$strs));
var_dump(sp(1.5));
function nulls(...$xs) { return $xs; }
var_dump(nulls(1, null), nulls("s"));
function typed(int ...$xs) { return array_sum($xs); }
var_dump(typed(1, 2), typed());
"#,
    );
    assert_eq!(
        out,
        r#"array(2) {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
array(2) {
  [0]=>
  string(1) "a"
  [1]=>
  string(1) "b"
}
array(1) {
  [0]=>
  float(1.5)
}
array(2) {
  [0]=>
  int(1)
  [1]=>
  NULL
}
array(1) {
  [0]=>
  string(1) "s"
}
int(3)
int(0)
"#
    );
}

/// Call sites that agree keep the typed element; a disagreement or an unseen caller boxes it.
#[test]
fn test_variadic_element_is_typed_only_when_every_call_site_agrees() {
    let ir = emitted_ir(
        r#"<?php
function agree(...$xs) { return $xs; }
function differ(...$xs) { return $xs; }
function mixed_call(...$xs) { return $xs; }
function reached(...$xs) { return $xs; }
echo count(agree(1, 2)), count(agree(3)), count(differ(1)), count(differ("a"));
echo count(mixed_call(1, "a")), count(call_user_func('reached', 1, 2)), "\n";
"#,
    );
    assert!(function_header(&ir, "function agree(").contains("php=array<int>"));
    assert!(function_header(&ir, "function differ(").contains("php=array<mixed>"));
    assert!(function_header(&ir, "function mixed_call(").contains("php=array<mixed>"));
    assert!(function_header(&ir, "function reached(").contains("php=array<mixed>"));
}
