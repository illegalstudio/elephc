//! Purpose:
//! End-to-end coverage for binding a builtin's plain scalar arguments by PHP's internal-function
//! parameter rules: refusals, the null and precision deprecations, and evaluation order.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every expected value is verbatim `php` 8.5 stdout; diagnostics go through an error handler.
//! - Values are routed through a `mixed` helper so the checker cannot decide the binding.

use super::*;

/// Under `strict_types=1` a builtin's scalar parameter takes its exact type only (and `int` for
/// `float`), for a runtime-typed value, a statically typed one and a folded literal alike.
#[test]
fn test_strict_builtin_scalar_parameters_refuse_other_types() {
    let out = compile_and_run(
        r#"<?php
declare(strict_types=1);
class Name { public function __toString(): string { return "name"; } }
function v(mixed $v): mixed { return $v; }
function check(mixed $v): void {
    try { echo chr($v), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { echo strtoupper($v), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { echo sqrt($v), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { echo gettype(microtime($v)), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
foreach ([65, "65", 65.0, true, false, null, [1], new Name()] as $value) { check($value); }
function typed(string $s, float $f, bool $b, int $i, ?string $n): void {
    try { echo chr($s), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { echo chr($f), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { echo chr($b), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { echo strlen($i), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { echo strlen($n), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    echo sqrt($i), "\n";
}
typed("65", 65.0, true, 4, null);
typed("a", 1.5, false, 9, "abc");
try { echo chr('65'), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { echo str_repeat("a", true), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(out, "\
A\n\
strtoupper(): Argument #1 ($string) must be of type string, int given\n\
8.0622577482985\n\
microtime(): Argument #1 ($as_float) must be of type bool, int given\n\
chr(): Argument #1 ($codepoint) must be of type int, string given\n\
65\n\
sqrt(): Argument #1 ($num) must be of type float, string given\n\
microtime(): Argument #1 ($as_float) must be of type bool, string given\n\
chr(): Argument #1 ($codepoint) must be of type int, float given\n\
strtoupper(): Argument #1 ($string) must be of type string, float given\n\
8.0622577482985\n\
microtime(): Argument #1 ($as_float) must be of type bool, float given\n\
chr(): Argument #1 ($codepoint) must be of type int, true given\n\
strtoupper(): Argument #1 ($string) must be of type string, true given\n\
sqrt(): Argument #1 ($num) must be of type float, true given\n\
double\n\
chr(): Argument #1 ($codepoint) must be of type int, false given\n\
strtoupper(): Argument #1 ($string) must be of type string, false given\n\
sqrt(): Argument #1 ($num) must be of type float, false given\n\
string\n\
chr(): Argument #1 ($codepoint) must be of type int, null given\n\
strtoupper(): Argument #1 ($string) must be of type string, null given\n\
sqrt(): Argument #1 ($num) must be of type float, null given\n\
microtime(): Argument #1 ($as_float) must be of type bool, null given\n\
chr(): Argument #1 ($codepoint) must be of type int, array given\n\
strtoupper(): Argument #1 ($string) must be of type string, array given\n\
sqrt(): Argument #1 ($num) must be of type float, array given\n\
microtime(): Argument #1 ($as_float) must be of type bool, array given\n\
chr(): Argument #1 ($codepoint) must be of type int, Name given\n\
strtoupper(): Argument #1 ($string) must be of type string, Name given\n\
sqrt(): Argument #1 ($num) must be of type float, Name given\n\
microtime(): Argument #1 ($as_float) must be of type bool, Name given\n\
chr(): Argument #1 ($codepoint) must be of type int, string given\n\
chr(): Argument #1 ($codepoint) must be of type int, float given\n\
chr(): Argument #1 ($codepoint) must be of type int, true given\n\
strlen(): Argument #1 ($string) must be of type string, int given\n\
strlen(): Argument #1 ($string) must be of type string, null given\n\
2\n\
chr(): Argument #1 ($codepoint) must be of type int, string given\n\
chr(): Argument #1 ($codepoint) must be of type int, float given\n\
chr(): Argument #1 ($codepoint) must be of type int, false given\n\
strlen(): Argument #1 ($string) must be of type string, int given\n\
3\n\
3\n\
chr(): Argument #1 ($codepoint) must be of type int, string given\n\
str_repeat(): Argument #2 ($times) must be of type int, true given\n");
}

/// In coercive mode arrays, plain objects and non-numeric strings are refused, a `Stringable`
/// object binds to `string` only, and numeric strings and bools convert.
#[test]
fn test_coercive_builtin_scalar_parameters_refuse_non_scalars() {
    let out = compile_and_run(
        r#"<?php
class Name { public function __toString(): string { return " name "; } }
class Plain {}
function check(mixed $v): void {
    try { echo "[", chr($v), "]\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { echo "[", trim($v), "]\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { echo "[", sqrt($v), "]\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { echo "[", gettype(microtime($v)), "]\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
foreach ([65, "65", " 65", 65.0, true, "65 apples", "abc", [1], new Name(), new Plain()] as $value) { check($value); }
"#,
    );
    assert_eq!(out, "\
[A]\n\
[65]\n\
[8.0622577482985]\n\
[double]\n\
[A]\n\
[65]\n\
[8.0622577482985]\n\
[double]\n\
[A]\n\
[65]\n\
[8.0622577482985]\n\
[double]\n\
[A]\n\
[65]\n\
[8.0622577482985]\n\
[double]\n\
[]\n\
[1]\n\
[1]\n\
[double]\n\
[chr(): Argument #1 ($codepoint) must be of type int, string given\n\
[65 apples]\n\
[sqrt(): Argument #1 ($num) must be of type float, string given\n\
[double]\n\
[chr(): Argument #1 ($codepoint) must be of type int, string given\n\
[abc]\n\
[sqrt(): Argument #1 ($num) must be of type float, string given\n\
[double]\n\
[chr(): Argument #1 ($codepoint) must be of type int, array given\n\
[trim(): Argument #1 ($string) must be of type string, array given\n\
[sqrt(): Argument #1 ($num) must be of type float, array given\n\
[microtime(): Argument #1 ($as_float) must be of type bool, array given\n\
[chr(): Argument #1 ($codepoint) must be of type int, Name given\n\
[name]\n\
[sqrt(): Argument #1 ($num) must be of type float, Name given\n\
[microtime(): Argument #1 ($as_float) must be of type bool, Name given\n\
[chr(): Argument #1 ($codepoint) must be of type int, Plain given\n\
[trim(): Argument #1 ($string) must be of type string, Plain given\n\
[sqrt(): Argument #1 ($num) must be of type float, Plain given\n\
[microtime(): Argument #1 ($as_float) must be of type bool, Plain given\n");
}

/// `null` raises PHP's deprecation and binds as `0`, `""` or `false`; a fractional float raises the
/// precision deprecation. Both reach the user's error handler, which may itself call builtins.
#[test]
fn test_null_to_builtin_scalar_parameter_is_deprecated_and_bound_as_zero() {
    let out = compile_and_run(
        r#"<?php
function v(mixed $v): mixed { return $v; }
set_error_handler(function (int $no, string $message): bool {
    echo $no, ":", str_replace("deprecated", "DEPRECATED", trim(" " . $message)), "\n";
    return true;
});
echo strlen(strtoupper(v(null))), "\n";
echo ord(chr(v(null))), "\n";
echo sqrt(v(null)), "\n";
echo gettype(microtime(v(null))), "\n";
echo chr(v(65.5)), "\n";
echo str_pad(strtoupper("a" . v("b")), v(null), "x" . v("y")), "|\n";
function typed(?string $s, ?int $i): void { echo "[", trim($s), "][", str_repeat("a", $i), "]\n"; }
typed(null, null);
typed(" x ", 2);
"#,
    );
    assert_eq!(out, "\
8192:strtoupper(): Passing null to parameter #1 ($string) of type string is DEPRECATED\n\
0\n\
8192:chr(): Passing null to parameter #1 ($codepoint) of type int is DEPRECATED\n\
0\n\
8192:sqrt(): Passing null to parameter #1 ($num) of type float is DEPRECATED\n\
0\n\
8192:microtime(): Passing null to parameter #1 ($as_float) of type bool is DEPRECATED\n\
string\n\
8192:Implicit conversion from float 65.5 to int loses precision\n\
A\n\
8192:str_pad(): Passing null to parameter #2 ($length) of type int is DEPRECATED\n\
AB|\n\
[8192:trim(): Passing null to parameter #1 ($string) of type string is DEPRECATED\n\
][8192:str_repeat(): Passing null to parameter #2 ($times) of type int is DEPRECATED\n\
]\n\
[x][aa]\n");
}

/// PHP evaluates every argument, then binds the parameters left to right: a later argument's side
/// effect precedes an earlier `__toString()`, and the first refused parameter throws.
#[test]
fn test_builtin_arguments_are_all_evaluated_before_any_is_bound() {
    let out = compile_and_run(
        r#"<?php
class Name { public function __toString(): string { echo "[toString]"; return "abc"; } }
function t(string $label, mixed $v): mixed { echo "<", $label, ">"; return $v; }
function run(mixed $a, mixed $b, mixed $c): void {
    try { echo str_pad(t("1", $a), t("2", $b), t("3", $c)), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { echo str_pad(pad_string: t("3", $c), string: t("1", $a), length: t("2", $b)), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    $list = [$a, $b, $c];
    try { echo str_pad(...$list), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    $name = 'str_pad';
    try { echo $name($a, $b, $c), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    $callable = str_pad(...);
    try { echo $callable($a, $b, $c), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
run(new Name(), "5", "-");
run(new Name(), "x", new Name());
run([], "x", new Name());
run("a", 5, []);
run(12, 4, 7);
function late(mixed $m): void { echo str_pad($m, ($m = 5), "-"), $m, "\n"; }
late(str_repeat("q", 3));
late(12);
"#,
    );
    assert_eq!(out, "\
<1><2><3>[toString]abc--\n\
<3><1><2>[toString]abc--\n\
[toString]abc--\n\
[toString]abc--\n\
[toString]abc--\n\
<1><2><3>[toString]str_pad(): Argument #2 ($length) must be of type int, string given\n\
<3><1><2>[toString]str_pad(): Argument #2 ($length) must be of type int, string given\n\
[toString]str_pad(): Argument #2 ($length) must be of type int, string given\n\
[toString]str_pad(): Argument #2 ($length) must be of type int, string given\n\
[toString]str_pad(): Argument #2 ($length) must be of type int, string given\n\
<1><2><3>str_pad(): Argument #1 ($string) must be of type string, array given\n\
<3><1><2>str_pad(): Argument #1 ($string) must be of type string, array given\n\
str_pad(): Argument #1 ($string) must be of type string, array given\n\
str_pad(): Argument #1 ($string) must be of type string, array given\n\
str_pad(): Argument #1 ($string) must be of type string, array given\n\
<1><2><3>str_pad(): Argument #3 ($pad_string) must be of type string, array given\n\
<3><1><2>str_pad(): Argument #3 ($pad_string) must be of type string, array given\n\
str_pad(): Argument #3 ($pad_string) must be of type string, array given\n\
str_pad(): Argument #3 ($pad_string) must be of type string, array given\n\
str_pad(): Argument #3 ($pad_string) must be of type string, array given\n\
<1><2><3>1277\n\
<3><1><2>1277\n\
1277\n\
1277\n\
1277\n\
qqq--5\n\
12---5\n");
}

/// PHP declares these `int`; the contract says `mixed`, and a string literal used to pass its own
/// address as the integer.
#[test]
fn test_array_builtin_int_parameters_bind_like_declared_ints() {
    let out = compile_and_run(
        r#"<?php
function v(mixed $v): mixed { return $v; }
$a = [1, 2, 3];
foreach ([2, "2", 2.0, true, "x", [1]] as $value) {
    try { echo implode(",", array_keys(array_fill($value, 2, 0))), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { echo count(array_fill(0, $value, 0)), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { echo count(array_chunk($a, $value)), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { echo count(array_pad([1], $value, 0)), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { echo implode(",", array_slice($a, $value)), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
echo json_encode(array_fill("0", 1, 2)), json_encode(array_slice($a, "1")), "\n";
"#,
    );
    assert_eq!(out, "\
2,3\n\
2\n\
2\n\
2\n\
3\n\
2,3\n\
2\n\
2\n\
2\n\
3\n\
2,3\n\
2\n\
2\n\
2\n\
3\n\
1,2\n\
1\n\
3\n\
1\n\
2,3\n\
array_fill(): Argument #1 ($start_index) must be of type int, string given\n\
array_fill(): Argument #2 ($count) must be of type int, string given\n\
array_chunk(): Argument #2 ($length) must be of type int, string given\n\
array_pad(): Argument #2 ($length) must be of type int, string given\n\
array_slice(): Argument #2 ($offset) must be of type int, string given\n\
array_fill(): Argument #1 ($start_index) must be of type int, array given\n\
array_fill(): Argument #2 ($count) must be of type int, array given\n\
array_chunk(): Argument #2 ($length) must be of type int, array given\n\
array_pad(): Argument #2 ($length) must be of type int, array given\n\
array_slice(): Argument #2 ($offset) must be of type int, array given\n\
[2][2,3]\n");
}

/// The result of a refused call may be unused: neither the call nor its `catch` is removed, and an
/// error handler that throws replaces the null deprecation.
#[test]
fn test_unused_builtin_call_still_refuses_its_argument() {
    let out = compile_and_run(
        r#"<?php
function v(mixed $v): mixed { return $v; }
try { chr(v([])); echo "dropped\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { strlen(v([])); echo "dropped\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { echo v("x") |> chr(...), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
set_error_handler(function (int $no, string $message): bool { throw new Exception($message); });
try { chr(v(null)); echo "dropped\n"; } catch (Exception $e) { echo $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(out, "\
chr(): Argument #1 ($codepoint) must be of type int, array given\n\
strlen(): Argument #1 ($string) must be of type string, array given\n\
chr(): Argument #1 ($codepoint) must be of type int, string given\n\
chr(): Passing null to parameter #1 ($codepoint) of type int is deprecated\n");
}

/// PHP binds a builtin that an internal function calls back coercively, even in a strict file.
#[test]
fn test_builtin_called_as_an_internal_callback_binds_coercively() {
    let out = compile_and_run(
        r#"<?php
declare(strict_types=1);
echo implode(",", array_map('strtoupper', ["a", 1, 2.5])), "\n";
echo implode(",", array_map('chr', ["65", 66])), "\n";
"#,
    );
    assert_eq!(out, "\
A,1,2.5\n\
A,B\n");
}

/// A converted argument is released on every path: a normal return, a result that aliases it, a
/// refusal of a later parameter and a throwing error handler.
#[test]
fn test_bound_builtin_arguments_do_not_leak() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Name { public function __toString(): string { return " na" . "me "; } }
function v(mixed $v): mixed { return $v; }
set_error_handler(function (int $no, string $message): bool { throw new Exception("handler"); });
$out = "";
for ($i = 0; $i < 20; $i++) {
    $kept = trim(v(new Name()));
    $out = $kept . trim(v("p" . $i)) . strtoupper(v(12 + $i));
    try { str_pad(v(new Name()), v(8), v([$i])); } catch (TypeError $e) { $out .= "T"; }
    try { str_pad(v("s" . $i), v(null), v("x" . $i)); } catch (Exception $e) { $out .= "H"; }
    try { chr(v("n" . $i)); } catch (TypeError $e) { $out .= "N"; }
}
restore_error_handler();
echo $out, "\n";
"#,
    );
    assert!(out.success, "stderr={}", out.stderr);
    assert_eq!(out.stdout, "\
namep1931THN\n");
    assert!(out.stderr.contains("leak summary: clean"), "stderr={}", out.stderr);
}

/// The same holds for a builtin called through a callable value the call site resolves, and for a
/// lone numeric argument, which is checked without a cleanup root.
#[test]
fn test_dynamic_builtin_calls_do_not_leak_bound_arguments() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function v(mixed $v): mixed { return $v; }
function refused(int $i): string {
    $pad = str_pad(...);
    try { return $pad(v("d" . $i), v("x" . $i), v("-" . $i)); } catch (TypeError $e) { return "X"; }
}
function step(int $i): string {
    $upper = 'strtoupper';
    $pad = str_pad(...);
    $out = $upper(v("a" . $i)) . $pad(v("b" . $i), v("4"), v("-" . $i)) . chr(v("6" . ($i % 10)));
    try { $upper(v(["c" . $i])); } catch (TypeError $e) { $out .= "T"; }
    try { chr(v("n" . $i)); } catch (TypeError $e) { $out .= "N"; }
    $cell = v("s" . $i);
    try { dechex($cell); } catch (TypeError $e) { $out .= strlen($cell); }
    return $out;
}
$out = "";
for ($i = 0; $i < 20; $i++) { $out = step($i) . refused($i); }
echo $out, "\n";
"#,
    );
    assert!(out.success, "stderr={}", out.stderr);
    assert_eq!(out.stdout, "\
A19b19-ETN3X\n");
    assert!(out.stderr.contains("leak summary: clean"), "stderr={}", out.stderr);
}
