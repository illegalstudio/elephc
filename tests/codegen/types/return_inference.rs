//! Purpose:
//! Integration or regression tests for end-to-end codegen coverage of types return type inference, including return type from foreach, return type mixed branches, and return type switch foreach.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP fixtures are compiled to native binaries and assertions compare stdout or expected failures.

use crate::support::*;

/// Verifies return type inference when a `foreach` carries a typed return out of a loop.
/// Fixture: `find()` uses `foreach` with an early `return "found"` and a fallback `return "not found"`.
/// Asserts that the returned string is correct when the target is found.
#[test]
fn test_return_type_from_foreach() {
    let out = compile_and_run(
        r#"<?php
function find($arr, $target) {
    foreach ($arr as $v) {
        if ($v === $target) { return "found"; }
    }
    return "not found";
}
echo find([1, 2, 3], 2);
"#,
    );
    assert_eq!(out, "found");
}

/// Verifies return type inference when branches return different types (`string` vs `int`).
/// The `describe()` function returns `"positive"` in the positive branch and `0` in the else branch.
/// Asserts that the branch that fires produces the correct output.
#[test]
fn test_return_type_mixed_branches() {
    let out = compile_and_run(
        r#"<?php
function describe($n) {
    if ($n > 0) { return "positive"; }
    return 0;
}
$r = describe(5);
echo $r;
"#,
    );
    assert_eq!(out, "positive");
}

/// Verifies return type inference when a `foreach` with a `switch` carries a typed return.
/// The `classify()` function returns `"zero"` or `"nonzero"` from inside a `switch` inside a `foreach`.
/// Asserts that the correct label is produced.
#[test]
fn test_return_type_switch_foreach() {
    let out = compile_and_run(
        r#"<?php
function classify($items) {
    foreach ($items as $item) {
        switch ($item) {
            case 0: return "zero";
            default: return "nonzero";
        }
    }
    return "empty";
}
echo classify([0]);
"#,
    );
    assert_eq!(out, "zero");
}

/// Verifies return type inference across an `if`/`else` with `string` returns in both branches.
/// The `check()` function returns `"big"` or `"small"` based on `$x > 10`.
/// Asserts both branches produce the correct concatenated output.
#[test]
fn test_return_string_from_else() {
    let out = compile_and_run(
        r#"<?php
function check($x) {
    if ($x > 10) {
        return "big";
    } else {
        return "small";
    }
}
echo check(5) . "|" . check(15);
"#,
    );
    assert_eq!(out, "small|big");
}

/// Verifies that a function with an `array` return type produces an array that is indexable.
/// The `getColor()` function returns `[255, 128, 0]` and the result is indexed with `$color[0]`.
/// Asserts that each array element is accessible and produces the correct values.
#[test]
fn test_array_return_type_survives_indexing() {
    let out = compile_and_run(
        r#"<?php
function getColor(): array {
    return [255, 128, 0];
}

$color = getColor();
echo $color[0] . "," . $color[1] . "," . $color[2];
"#,
    );
    assert_eq!(out, "255,128,0");
}

/// Verifies that `string` elements returned from a typed `array` parameter retain their `string` type
/// when passed to a function expecting `string`. The `pickSecond()` function takes an `array` and
/// passes `$names[1]` to `paint()` which expects `string`. Asserts that `bar` is echoed.
#[test]
fn test_string_array_element_keeps_string_type() {
    let out = compile_and_run(
        r#"<?php
function paint(string $name): string {
    return $name;
}

function pickSecond(array $names): string {
    return paint($names[1]);
}

echo pickSecond(["foo", "bar"]);
"#,
    );
    assert_eq!(out, "bar");
}

/// Verifies that `string` elements inside a `loadNames(): array` return value retain their type
/// when indexed and passed to a `string`-typed parameter. Asserts that `bar` is echoed.
#[test]
fn test_string_array_return_type_keeps_string_elements() {
    let out = compile_and_run(
        r#"<?php
function paint(string $name): string {
    return $name;
}

function loadNames(): array {
    return ["foo", "bar"];
}

$names = loadNames();
echo paint($names[1]);
"#,
    );
    assert_eq!(out, "bar");
}

/// Verifies that assigning an overflow-promoted value to an undeclared local widens the local,
/// so the inferred return type carries the float instead of re-truncating it at the `return`.
///
/// Before the fix the assignment merge answered with `type_accepts`, which kept `$n` at `int`:
/// PHP's coercive mode lets an `int` accept a `mixed` value, but that acceptance is only paid
/// for by a runtime narrowing at a DECLARED boundary, and an inferred local has none. The
/// narrow local then inferred an `int` return type, and codegen inserted a float-to-int
/// conversion that truncated the promoted value. The seed arrives through a parameter so the
/// shape pins inference, not constant folding.
#[test]
fn test_undeclared_return_keeps_overflow_promotion_through_a_local() {
    let out = compile_and_run(
        r#"<?php
function f(int $seed) { $n = $seed; $n = $n + 1; return $n; }
$r = f(PHP_INT_MAX);
echo $r, "|", gettype($r);
"#,
    );
    assert_eq!(out, "9.2233720368548E+18|double");
}

/// A DECLARED `int` return receiving an overflow-promoted float throws PHP's TypeError
/// instead of silently wrapping to PHP_INT_MIN: the declared boundary runs coercive-mode
/// verification, and a float outside the int range is not coercible.
#[test]
fn test_declared_int_return_overflow_float_throws_type_error() {
    let out = compile_and_run(
        r#"<?php
function f(): int { $n = PHP_INT_MAX; $n = $n + 1; return $n; }
try {
    var_dump(f());
} catch (TypeError $e) {
    echo get_class($e), ":", $e->getMessage();
}
"#,
    );
    assert_eq!(
        out,
        "TypeError:f(): Return value must be of type int, float returned"
    );
}

/// The declared-int return boundary follows PHP's coercive-mode arms for a Mixed value:
/// bool and numeric strings coerce silently, while a non-numeric string, null, and any
/// array throw `TypeError` naming the runtime type. Expected output taken from php -n
/// 8.5.6, not authored.
#[test]
fn test_declared_int_return_mixed_coercion_arms() {
    let out = compile_and_run(
        r#"<?php
function mk(mixed $v) { return $v; }
function r(): int { global $probe; return mk($probe); }
foreach ([true, "5", "x", null, [1]] as $p) {
    $probe = $p;
    try { var_dump(r()); } catch (TypeError $e) { echo "TE: ", $e->getMessage(), "\n"; }
}
"#,
    );
    assert_eq!(
        out,
        "int(1)\nint(5)\nTE: r(): Return value must be of type int, string returned\nTE: r(): Return value must be of type int, null returned\nTE: r(): Return value must be of type int, array returned\n"
    );
}

/// An in-range integral float still passes a declared `int` return silently — the
/// boundary verification only rejects what PHP rejects.
#[test]
fn test_declared_int_return_integral_float_passes() {
    let out = compile_and_run(
        r#"<?php
function mk(mixed $v) { return $v; }
function g(): int { return mk(2.0); }
var_dump(g());
"#,
    );
    assert_eq!(out, "int(2)\n");
}

/// A heterogeneous scalar reassignment widens the local instead of keeping the first
/// type: `$x = 1; $x = 1.5;` really contains a float, and the inferred return must not
/// re-truncate it through an int-typed slot.
#[test]
fn test_heterogeneous_scalar_reassignment_int_then_float() {
    let out = compile_and_run(
        r#"<?php
function f() { $x = 1; $x = 1.5; return $x; }
var_dump(f());
"#,
    );
    assert_eq!(out, "float(1.5)\n");
}

/// The mirror direction: `$x = 1.5; $x = 2;` contains an int, and the inferred return
/// must not convert it back up to float through a float-typed slot. Before the widening
/// fix this direction only LOOKED green when constant propagation happened to bypass the
/// env type.
#[test]
fn test_heterogeneous_scalar_reassignment_float_then_int() {
    let out = compile_and_run(
        r#"<?php
function f() { $x = 1.5; $x = 2; return $x; }
var_dump(f());
"#,
    );
    assert_eq!(out, "int(2)\n");
}

/// The boundary TypeError spells a method's name the way PHP does: `C::m(): Return
/// value must be of type int, float returned`.
#[test]
fn test_declared_int_return_boundary_names_the_method() {
    let out = compile_and_run(
        r#"<?php
class C {
    public function m(): int { $n = PHP_INT_MAX; $n = $n + 1; return $n; }
}
try {
    var_dump((new C())->m());
} catch (TypeError $e) {
    echo $e->getMessage();
}
"#,
    );
    assert_eq!(out, "C::m(): Return value must be of type int, float returned");
}

/// Verifies that an if/else merge keeps the possibly-float type of a branch-assigned local:
/// the promoted overflow survives the join instead of being re-truncated by the other
/// branch's narrower int.
#[test]
fn test_branch_merged_local_keeps_overflow_promotion() {
    let out = compile_and_run(
        r#"<?php
function f(int $a) {
    if ($a > 0) {
        $n = $a + 1;
    } else {
        $n = 0;
    }
    return $n;
}
$r = f(PHP_INT_MAX);
echo $r, "|", gettype($r);
"#,
    );
    assert_eq!(out, "9.2233720368548E+18|double");
}

/// Issue #398: a hint-less function that returns `false` on one path and a string on another
/// infers `string|false`, so the caller's `=== false` is right.
///
/// `Checker::wider_type` let `Str` absorb `False`, inferring plain `Str`, so the failure arm
/// was lowered as a string and came back as `""`. `int|false` never had the bug only because
/// it fell through to `Mixed`, which carries the value distinctly — the accident that made
/// the defect look specific to the image builtins that first surfaced it.
///
/// Measured against PHP 8.5.10.
#[test]
fn test_inferred_false_union_return_survives_the_other_arm() {
    let out = compile_and_run(
        r#"<?php
function pick(int $n) {
    if ($n === 0) { return false; }
    return "ok";
}
$r = pick(0);
var_dump($r === false);
var_dump($r);
var_dump(pick(1));
"#,
    );
    assert_eq!(out, "bool(true)\nbool(false)\nstring(2) \"ok\"\n");
}

/// Issue #398, the other absorbing widths: `float|false` collapsed to `0.0` and a `bool` arm
/// was stringified to `"1"`. Both are the same `Str`/`Float` absorb, and both are wrong for
/// the same reason — `false` and `true` are VALUES, not widths.
#[test]
fn test_inferred_float_and_bool_union_returns_keep_their_arms() {
    let out = compile_and_run(
        r#"<?php
function f(int $n) {
    if ($n === 0) { return false; }
    return 1.5;
}
function b(int $n) {
    if ($n === 0) { return true; }
    return "ok";
}
var_dump(f(0) === false);
var_dump(b(0) === true);
var_dump(f(1));
var_dump(b(1));
"#,
    );
    assert_eq!(out, "bool(true)\nbool(true)\nfloat(1.5)\nstring(2) \"ok\"\n");
}

/// Issue #398: the fold has to survive a THIRD return.
///
/// `wider_type` folds the returns pairwise, and `Str`/`Float` absorbed a union the earlier
/// pairs had correctly built — so the union only held for exactly two returns. The image
/// builtin that reported this has three (`false`, `"." . $ext`, `$ext`), which is why the
/// first two arms being right was not enough.
///
/// The `null` case is the same defect on the pre-existing `Void` arm, and was silently
/// broken the same way: `null`, `"one"`, `"two"` inferred plain `Str`.
#[test]
fn test_inferred_union_return_survives_a_third_return() {
    let out = compile_and_run(
        r#"<?php
function three_false(int $t) {
    if ($t === 0) { return false; }
    if ($t === 1) { return "one"; }
    return "two";
}
function three_null(int $t) {
    if ($t === 0) { return null; }
    if ($t === 1) { return "one"; }
    return "two";
}
var_dump(three_false(0) === false);
var_dump(three_null(0) === null);
var_dump(three_false(2));
var_dump(three_null(2));
"#,
    );
    assert_eq!(out, "bool(true)\nbool(true)\nstring(3) \"two\"\nstring(3) \"two\"\n");
}

/// Issue #398 review follow-up: the inferred fold builds its unions through the SAME
/// normalizer declared types use, so `bool` absorbs a redundant `false` member.
///
/// Hand-rolled member pushing produced `string|false|bool`, which is structurally unequal to
/// the `string|bool` a declared spelling yields -- and `PhpType`/`FunctionSig` equality is
/// what callable-return metadata is keyed on, so equivalent signatures would stop matching.
#[test]
fn test_inferred_union_return_normalizes_bool_over_false() {
    let out = compile_and_run(
        r#"<?php
function mixed_bools(int $t) {
    if ($t === 0) { return false; }
    if ($t === 1) { return "s"; }
    return true;
}
var_dump(mixed_bools(0) === false);
var_dump(mixed_bools(1));
var_dump(mixed_bools(2) === true);
"#,
    );
    assert_eq!(out, "bool(true)\nstring(1) \"s\"\nbool(true)\n");
}

/// Issue #398 review follow-up: merging two INDEPENDENTLY inferred unions keeps every member.
///
/// The other regressions only fold a scalar into a union, so the union-to-union branch went
/// uncovered and a later change could drop or collapse one side unnoticed. `left()` infers
/// `string|null` and `right()` infers `float|false`; each arm below observes a different one
/// of the four members through the merged caller.
#[test]
fn test_inferred_union_return_merges_two_unions() {
    let out = compile_and_run(
        r#"<?php
function left(int $t) { if ($t === 0) { return null; } return "L"; }
function right(int $t) { if ($t === 0) { return false; } return 1.5; }
function merge(int $t) {
    if ($t === 0) { return left(0); }
    if ($t === 1) { return right(0); }
    if ($t === 2) { return left(1); }
    return right(1);
}
var_dump(merge(0) === null);
var_dump(merge(1) === false);
var_dump(merge(2));
var_dump(merge(3));
"#,
    );
    assert_eq!(out, "bool(true)\nbool(true)\nstring(1) \"L\"\nfloat(1.5)\n");
}

/// Verifies that a hint-less function converts no `return` arm to the type of another arm.
///
/// The join followed PHP's operator coercion order, so a string arm turned the int, float or array
/// arm into a string and a float arm turned the int arm into a float. Both orders of the
/// `return` statements and a third arm are covered. Expected output is what PHP prints.
#[test]
fn test_inferred_return_join_keeps_scalar_types_in_functions() {
    let out = compile_and_run(
        r#"<?php
function int_str(int $n) { if ($n > 1) { return "s$n"; } return $n; }
function str_int(int $n) { if ($n > 1) { return $n; } return "s$n"; }
function float_str(int $n) { if ($n > 1) { return "f$n"; } return $n + 0.5; }
function bool_str(int $n) { if ($n > 1) { return "b$n"; } return $n > 0; }
function int_float(int $n) { if ($n > 1) { return 2.5; } return $n; }
function int_bool(int $n) { if ($n > 1) { return $n; } return $n > 0; }
function float_bool(int $n) { if ($n > 1) { return 2.5; } return $n > 0; }
function int_float_str(int $n) { if ($n > 2) { return "x$n"; } if ($n > 1) { return 2.5; } return $n; }
function array_str(int $n) { if ($n > 1) { return "a$n"; } return [$n]; }
var_dump(int_str(1), int_str(2), str_int(1), str_int(2));
var_dump(float_str(1), float_str(2), bool_str(0), bool_str(1), bool_str(2));
var_dump(int_float(1), int_float(2), int_bool(1), int_bool(2), float_bool(1), float_bool(2));
var_dump(int_float_str(1), int_float_str(2), int_float_str(3));
var_dump(count(array_str(1)), array_str(2), int_str(1) === 1);
"#,
    );
    assert_eq!(
        out,
        r#"int(1)
string(2) "s2"
string(2) "s1"
int(2)
float(1.5)
string(2) "f2"
bool(false)
bool(true)
string(2) "b2"
int(1)
float(2.5)
bool(true)
int(2)
bool(true)
float(2.5)
int(1)
float(2.5)
string(2) "x3"
int(1)
string(2) "a2"
bool(true)
"#
    );
}

/// Verifies the same join for hint-less instance and static methods, which are inferred by the
/// method pass (`update_method_return_type`) and not by function resolution.
#[test]
fn test_inferred_return_join_keeps_scalar_types_in_methods() {
    let out = compile_and_run(
        r#"<?php
class Pick {
    public string $label = "p";
    public function int_str(int $n) { if ($n > 1) { return $this->label . $n; } return $n; }
    public function float_str(int $n) { if ($n > 1) { return "f$n"; } return $n + 0.5; }
    public function bool_str(int $n) { if ($n > 1) { return "b$n"; } return $n > 0; }
    public static function int_float(int $n) { if ($n > 1) { return 2.5; } return $n; }
    public static function str_int(int $n) { if ($n > 1) { return $n; } return "s$n"; }
}
$p = new Pick();
var_dump($p->int_str(1), $p->int_str(2), $p->float_str(1), $p->float_str(2));
var_dump($p->bool_str(1), $p->bool_str(2), Pick::int_float(1), Pick::int_float(2));
var_dump(Pick::str_int(1), Pick::str_int(2));
"#,
    );
    assert_eq!(
        out,
        r#"int(1)
string(2) "p2"
float(1.5)
string(2) "f2"
bool(true)
string(2) "b2"
int(1)
float(2.5)
string(2) "s1"
int(2)
"#
    );
}

/// Verifies the same join for hint-less closures, whose result type the checker decides apart
/// from functions. A property store or an untyped parameter observes that type: `null` and
/// `false` arrived there as `""`, `1` as `"1"`, and `takes_int()` and the negation did not compile.
#[test]
fn test_inferred_return_join_keeps_scalar_types_in_closures() {
    let out = compile_and_run(
        r#"<?php
class Box { public $value; }
function show($v) { var_dump($v); }
function takes_int(int $n) { return $n + 1; }
$int_str = function (int $n) { if ($n > 1) { return "s$n"; } return $n; };
$float_str = function (int $n) { if ($n > 1) { return "f$n"; } return $n + 0.5; };
$bool_str = function (int $n) { if ($n > 1) { return "b$n"; } return $n > 0; };
$null_str = function (int $n) { if ($n > 1) { return "n$n"; } return null; };
$false_str = function (int $n) { if ($n > 1) { return "z$n"; } return false; };
$box = new Box();
foreach ([1, 2] as $n) {
    $box->value = $int_str($n);
    var_dump($box->value);
    show($int_str($n));
    show($float_str($n));
    show($bool_str($n));
    show($null_str($n));
    show($false_str($n));
}
var_dump(takes_int($int_str(1)), -$int_str(1), [$int_str(1), $int_str(2)]);
"#,
    );
    assert_eq!(
        out,
        r#"int(1)
int(1)
float(1.5)
bool(true)
NULL
bool(false)
string(2) "s2"
string(2) "s2"
string(2) "f2"
string(2) "b2"
string(2) "n2"
string(2) "z2"
int(2)
int(-1)
array(2) {
  [0]=>
  int(1)
  [1]=>
  string(2) "s2"
}
"#
    );
}

/// Verifies that the boxed results of joined scalar returns are released exactly once: discarded,
/// assigned, stored over an owned property value, kept in an array, concatenated and cast.
#[test]
fn test_inferred_return_join_is_heap_clean() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function label(int $n) { if ($n > 1) { return str_repeat("ab", $n); } return $n; }
class Row {
    public $v;
    public function get(int $n) { if ($n > 1) { return str_repeat("cd", $n); } return $n + 0.5; }
}
$c = function (int $n) { if ($n > 1) { return str_repeat("ef", $n); } return $n > 0; };
$row = new Row();
$seen = 0;
for ($i = 0; $i < 12; $i++) {
    $n = $i % 3;
    label($n);
    $x = label($n);
    $row->v = $x;
    $row->v = $row->get($n);
    $list = [$x, $row->v, $c($n)];
    $seen += count($list);
    $x = null;
}
echo $seen, "|", label(2) . $row->get(2) . $c(2), "|", label(1), "|", $row->get(1), "|", $c(1), "\n";
var_dump($row->v, $list);
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        r#"36|ababcdcdefef|1|1.5|1
string(4) "cdcd"
array(3) {
  [0]=>
  string(4) "abab"
  [1]=>
  string(4) "cdcd"
  [2]=>
  string(4) "efef"
}
"#
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies that an inferred `int|float` beside a third, non-numeric `return` becomes `mixed`.
///
/// Extending the union instead made a caller declared `: float` fail to compile, while the same
/// function with its `return` statements in another order compiled.
#[test]
fn test_inferred_numeric_union_beside_other_types_is_order_independent() {
    let out = compile_and_run(
        r#"<?php
class Tag { public int $id = 4; }
function num_array(int $n) { if ($n === 0) { return 1; } if ($n === 1) { return 2.5; } return [3]; }
function array_num(int $n) { if ($n === 2) { return [3]; } if ($n === 1) { return 2.5; } return 1; }
function num_object(int $n) { if ($n === 0) { return 1; } if ($n === 1) { return 2.5; } return new Tag(); }
function num_string(int $n) { if ($n === 0) { return 1; } if ($n === 1) { return 2.5; } return "s"; }
function num_bool(int $n) { if ($n === 0) { return 1; } if ($n === 1) { return 2.5; } return $n > 5; }
function from_array(): float { return num_array(1); }
function from_array_first(): float { return array_num(1); }
function from_object(): float { return num_object(1); }
function from_string(): float { return num_string(1); }
function from_bool(): float { return num_bool(1); }
var_dump(from_array(), from_array_first(), from_object(), from_string(), from_bool());
var_dump(num_array(0), num_array(2)[0], num_object(0), num_object(2)->id, num_string(2), num_bool(0), num_bool(2));
"#,
    );
    assert_eq!(
        out,
        r#"float(2.5)
float(2.5)
float(2.5)
float(2.5)
float(2.5)
int(1)
int(3)
int(1)
int(4)
string(1) "s"
int(1)
bool(false)
"#
    );
}

/// Runs `source` with heap diagnostics and asserts its stdout and a clean leak summary.
fn assert_output_and_clean_heap(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, expected);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Recursive self-calls nested in a returned ternary, `match` or `??` still return the base-case
/// value and stay heap-clean (#3322); `ir_lower::tests` pins the unboxed string storage.
#[test]
fn test_nested_recursive_self_call_returns_base_case() {
    assert_output_and_clean_heap(
        r#"<?php
function pick(int $n) { return $n == 0 ? "z" : pick($n - 1); }
function pickMatch(int $n) { return match ($n) { 0 => "z", default => pickMatch($n - 1) }; }
function pickCoalesce(int $n) { $base = [0 => "z"]; return $base[$n] ?? pickCoalesce(0); }
var_dump(pick(2), pickMatch(2), pickCoalesce(2));
"#,
        "string(1) \"z\"\nstring(1) \"z\"\nstring(1) \"z\"\n",
    );
}

/// An `int` base case in the default of `??` under a recursive self-call keeps its type:
/// the `?string` left side must not narrow the whole return to `string` (#3378 review).
#[test]
fn test_coalesce_default_keeps_the_int_base_case_under_a_self_call() {
    assert_output_and_clean_heap(
        r#"<?php
function c(int $n, ?string $s) { return $s ?? ($n > 0 ? c($n - 1, null) : 7); }
var_dump(c(2, null));
"#,
        "int(7)\n",
    );
}

/// A returned self-call adds no type of its own beside a string base case, in a function, a
/// method and a ternary. `ir_lower::tests` pins the unboxed storage.
#[test]
fn test_recursive_self_call_keeps_the_base_case_string() {
    assert_output_and_clean_heap(
        r#"<?php
function pad(string $x) { if (strlen($x) > 2) { return $x; } return pad($x . "a"); }
class R { public function m(int $n) { if ($n == 0) { return "s"; } return $this->m($n - 1); } }
function pick(int $n) { return $n == 0 ? "z" : pick($n - 1); }
echo implode(",", [pad("z"), pad("y")]), "\n";
var_dump((new R)->m(3), pick(2));
"#,
        "zaa,yaa\nstring(1) \"s\"\nstring(1) \"z\"\n",
    );
}
