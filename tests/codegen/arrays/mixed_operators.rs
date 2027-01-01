//! Purpose:
//! Regression coverage for PHP's `+`, `-`, `*`, `/`, `%` and `**` over operands whose static type
//! is `mixed` and that hold arrays at run time: `array + array` is the union, any other array
//! operand raises `TypeError: Unsupported operand types`.
//!
//! Called from:
//! - The native codegen suite's array module.
//!
//! Key details:
//! - Expected output was produced by PHP 8.5 from the same source, operands passed in variables.
//! - The union fixtures mix element storage (ints beside strings, lists beside maps) because a
//!   `mixed` operand's array may store any element type; the operands must stay unchanged.
//! - A throwing operator inside `try`, and one whose result is unused, must reach the `catch`.

use crate::support::compile_and_run_with_heap_debug;

/// `+` on two `mixed` arrays is PHP's union for every pairing of lists and maps, and leaves
/// both operands as they were.
#[test]
fn test_mixed_plus_unites_two_arrays() {
    let output = compile_and_run_with_heap_debug(
        r#"<?php
function plus(mixed $a, mixed $b): mixed { return $a + $b; }
for ($i = 0; $i < 3; $i++) {
    $list = [1, 2];
    $words = ["a", "b", "c" . $i];
    $map = ["k" => 1, "n" => "w" . $i];
    $other = ["k" => "no", "z" => [$i]];
    echo json_encode(plus($map, $other)), json_encode(plus($list, [5, 6, 7])), json_encode(plus($list, $words)),
        json_encode(plus($map, $list)), json_encode(plus($list, $map)), json_encode(plus([], $words)),
        json_encode($list), json_encode($map), "\n";
}
"#,
    );
    assert!(output.success, "stdout={:?}\nstderr={}", output.stdout, output.stderr);
    let line = |i: u32| {
        format!(
            "{{\"k\":1,\"n\":\"w{i}\",\"z\":[{i}]}}[1,2,7][1,2,\"c{i}\"]{{\"k\":1,\"n\":\"w{i}\",\"0\":1,\"1\":2}}\
             {{\"0\":1,\"1\":2,\"k\":1,\"n\":\"w{i}\"}}[\"a\",\"b\",\"c{i}\"][1,2]{{\"k\":1,\"n\":\"w{i}\"}}\n"
        )
    };
    assert_eq!(output.stdout, format!("{}{}{}", line(0), line(1), line(2)), "{}", output.stderr);
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// An array beside any other operand, or two arrays under `-` or `*`, raises PHP's `TypeError`
/// naming both operands; numeric `mixed` arithmetic keeps its results, overflow included.
#[test]
fn test_mixed_operator_refuses_an_array_beside_another_operand() {
    let output = compile_and_run_with_heap_debug(
        r#"<?php
final class Point {}
function plus(mixed $a, mixed $b): mixed { return $a + $b; }
function minus(mixed $a, mixed $b): mixed { return $a - $b; }
function times(mixed $a, mixed $b): mixed { return $a * $b; }
function plusOne(mixed $a): mixed { return $a + 1; }
$cases = [
    fn () => plus([1], 2), fn () => plus(2, [1]), fn () => minus([1], [2]), fn () => times([1], 1.5),
    fn () => times("s", [1]), fn () => plus([1], new Point()), fn () => minus(null, ["k" => 1]),
    fn () => plus(true, [1]), fn () => plusOne([1]), fn () => plusOne(["k" => 1]),
];
foreach ($cases as $case) {
    try { $case(); echo "no error\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
echo json_encode(plus(2, 3)), json_encode(plus(1.5, 2)), json_encode(times("3", 4)), json_encode(plusOne(PHP_INT_MAX)), "\n";
"#,
    );
    assert!(output.success, "stdout={:?}\nstderr={}", output.stdout, output.stderr);
    assert_eq!(
        output.stdout,
        "Unsupported operand types: array + int\nUnsupported operand types: int + array\n\
         Unsupported operand types: array - array\nUnsupported operand types: array * float\n\
         Unsupported operand types: string * array\nUnsupported operand types: array + Point\n\
         Unsupported operand types: null - array\nUnsupported operand types: bool + array\n\
         Unsupported operand types: array + int\nUnsupported operand types: array + int\n\
         53.5129.223372036854776e+18\n",
        "{}",
        output.stderr
    );
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// The `TypeError` reaches a `try` around a direct call, also when the call's result is unused,
/// so the optimizer may neither drop the call nor the `catch`.
#[test]
fn test_mixed_operator_type_error_reaches_the_callers_catch() {
    let output = compile_and_run_with_heap_debug(
        r#"<?php
function u(mixed $a, mixed $b): mixed { return $a + $b; }
try { u([1], 2); echo "A: no error\n"; } catch (TypeError $e) { echo "A: ", $e->getMessage(), "\n"; }
try { $r = u([1], 2); echo "B: no error ", json_encode($r), "\n"; } catch (TypeError $e) { echo "B: ", $e->getMessage(), "\n"; }
try { echo json_encode(u([1], 2)), "\n"; } catch (TypeError $e) { echo "C: ", $e->getMessage(), "\n"; }
"#,
    );
    assert!(output.success, "stdout={:?}\nstderr={}", output.stdout, output.stderr);
    assert_eq!(
        output.stdout,
        "A: Unsupported operand types: array + int\nB: Unsupported operand types: array + int\n\
         C: Unsupported operand types: array + int\n",
        "{}",
        output.stderr
    );
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// A declared `array` operand of `+` (a method or function return, which is either storage
/// shape until run time) unites with a concrete array or another declared one, and `+=` takes
/// one too; the union keeps the left operand's keys and order (AIC #57).
#[test]
fn test_array_union_takes_a_declared_array_operand() {
    let output = compile_and_run_with_heap_debug(
        r#"<?php
declare(strict_types=1);
final class Source
{
    /** @return array<string, string> */
    public function pairs(): array { return ['b' => 'B', 'c' => 'C']; }
}
function left(): array { return ['a' => 'A', 'b' => 'x']; }
$fromMethod = (new Source())->pairs();
$left = ['a' => 'A'];
$sum = $fromMethod + $left;
echo implode(',', array_keys($sum)), "\n";
echo implode(',', $sum), "\n";
$both = left() + $fromMethod;
echo implode(',', array_keys($both)), ' ', implode(',', $both), "\n";
$acc = [];
$acc += left();
$acc += [5 => 'five'];
echo implode(',', array_keys($acc)), "\n";
"#,
    );
    assert!(output.success, "stdout={:?}\nstderr={}", output.stdout, output.stderr);
    assert_eq!(output.stdout, "b,c,a\nB,C,A\na,b,c A,x,C\na,b,5\n", "{}", output.stderr);
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// A `+=` accumulator whose other operand is an owned `max()` result keeps its integer fast path,
/// and a caught `TypeError` from an array winner still releases that pinned operand.
#[test]
fn test_mixed_accumulator_keeps_its_fast_path_beside_a_pinned_operand() {
    let output = compile_and_run_with_heap_debug(
        r#"<?php
function val(int $i): mixed { return $i % 3 === 0 ? [$i] : $i; }
function sum(int $n): array {
    $s = 0; $caught = 0;
    for ($i = 0; $i < $n; $i++) {
        try { $s += max(val($i), val($i + 1)); } catch (TypeError $e) { $caught++; }
    }
    return [$s, $caught];
}
function plain(mixed $a, mixed $b, int $n): mixed {
    $s = 0;
    for ($i = 0; $i < $n; $i++) { $s += max($a, $b); }
    return $s;
}
function overflow(int $n): mixed {
    $s = PHP_INT_MAX - 5;
    for ($i = 0; $i < $n; $i++) { $s += max($i, 1); }
    return $s;
}
echo json_encode(sum(30)), " ", plain(3, 2, 100), " ", plain(1.5, 2.5, 4), " ", plain("4", 2, 3), " ", overflow(5), "\n";
"#,
    );
    assert!(output.success, "stdout={:?}\nstderr={}", output.stdout, output.stderr);
    assert_eq!(output.stdout, "[155,20] 300 10 12 9.2233720368548E+18\n", "{}", output.stderr);
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// An unboxed operand (`int`, `bool`, `float`, `string`, `?int`, null, a concrete object) beside a
/// `mixed` array keeps its own name in the `TypeError`, on either side, and a caught error leaks
/// neither the operand nor an owned string computed for it.
#[test]
fn test_mixed_operator_refuses_an_array_beside_an_unboxed_operand() {
    let output = compile_and_run_with_heap_debug(
        r#"<?php
function addInt(mixed $a, int $n): mixed { return $a + $n; }
function subInt(mixed $a, int $n): mixed { return $a - $n; }
function mulInt(mixed $a, int $n): mixed { return $a * $n; }
function addBool(mixed $a, bool $b): mixed { return $a + $b; }
function mulBool(mixed $a, bool $b): mixed { return $b * $a; }
function intAdd(mixed $a, int $n): mixed { return $n + $a; }
function halfAdd(mixed $a): mixed { return 1.5 + $a; }
function mulFloat(mixed $a, float $f): mixed { return $a * $f; }
function addStr(mixed $a, string $s): mixed { return $a + $s; }
function strSub(mixed $a, int $n): mixed { return str_repeat("1", $n) - $a; }
function addMaybe(mixed $a, ?int $n): mixed { return $a + $n; }
function nullAdd(mixed $a): mixed { return null + $a; }
$n = $argc;
$cases = [
    fn (mixed $a) => addInt($a, $n), fn (mixed $a) => subInt($a, $n), fn (mixed $a) => mulInt($a, $n),
    fn (mixed $a) => addBool($a, $n > 0), fn (mixed $a) => mulBool($a, $n > 0), fn (mixed $a) => intAdd($a, $n),
    fn (mixed $a) => halfAdd($a), fn (mixed $a) => mulFloat($a, $n / 2), fn (mixed $a) => addStr($a, "4" . $n),
    fn (mixed $a) => strSub($a, $n + 1), fn (mixed $a) => addMaybe($a, $n),
    fn (mixed $a) => nullAdd($a),
];
foreach ($cases as $case) {
    for ($i = 0; $i < 3; $i++) {
        try { $case([1, 2]); echo "no error"; } catch (TypeError $e) { if ($i === 0) { echo $e->getMessage(); } }
    }
    echo " | ", json_encode([$case(7), $case(2.5), $case("3"), $case(true), $case(null)]), "\n";
}
"#,
    );
    assert!(output.success, "stdout={:?}\nstderr={}", output.stdout, output.stderr);
    assert_eq!(output.stdout, UNBOXED_OPERANDS, "{}", output.stderr);
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// PHP 8.5's output for the unboxed-operand program above.
const UNBOXED_OPERANDS: &str = "\
Unsupported operand types: array + int | [8,3.5,4,2,1]\n\
Unsupported operand types: array - int | [6,1.5,2,0,-1]\n\
Unsupported operand types: array * int | [7,2.5,3,1,0]\n\
Unsupported operand types: array + bool | [8,3.5,4,2,1]\n\
Unsupported operand types: bool * array | [7,2.5,3,1,0]\n\
Unsupported operand types: int + array | [8,3.5,4,2,1]\n\
Unsupported operand types: float + array | [8.5,4,4.5,2.5,1.5]\n\
Unsupported operand types: array * float | [3.5,1.25,1.5,0.5,0]\n\
Unsupported operand types: array + string | [48,43.5,44,42,41]\n\
Unsupported operand types: string - array | [4,8.5,8,10,11]\n\
Unsupported operand types: array + int | [8,3.5,4,2,1]\n\
Unsupported operand types: null + array | [7,2.5,3,1,0]\n\
";

/// An operand computed or read beside an array is released when the operator throws, and a null
/// `?int` is named `null`.
///
/// Covers inner arithmetic on either side, a product of two `mixed` values and a `catch` in the
/// same frame.
#[test]
fn test_mixed_operator_releases_a_computed_operand_and_names_a_null() {
    let source = r#"<?php
function addChecked(mixed $a, int $n): mixed { return $a + $n * 3; }
function checkedFirst(mixed $a, int $n): mixed { return ($n - 3) - $a; }
function both(mixed $a, mixed $b, int $n): mixed { return ($b * $n) - $a; }
function maybe(mixed $a, ?int $n): mixed { return $a + $n; }
function maybeFirst(mixed $a, ?int $n): mixed { return $n * $a; }
function casted(mixed $a, ?int $n): mixed { return $a + (int) $n; }
function inner(mixed $a, int $n): void {
    for ($i = 0; $i < 3; $i++) {
        try { $x = $a + $n * ($i + 1); echo $x, "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    }
}
function attempt(callable $call): void {
    for ($i = 0; $i < 2; $i++) {
        try { var_dump($call()); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    }
}
foreach ([[1, 2], 7, 2.5] as $a) {
    attempt(fn () => addChecked($a, $argc));
    attempt(fn () => checkedFirst($a, $argc));
    attempt(fn () => both(2, $a, $argc));
    attempt(fn () => maybe($a, null));
    attempt(fn () => maybe($a, $argc));
    attempt(fn () => maybeFirst($a, null));
    attempt(fn () => casted($a, null));
    inner($a, $argc);
}
"#;
    let array = [
        "array + int", "array + int", "int - array", "int - array", "array * int", "array * int",
        "array + null", "array + null", "array + int", "array + int", "null * array", "null * array",
        "array + int", "array + int", "array + int", "array + int", "array + int",
    ]
    .map(|operands| format!("Unsupported operand types: {operands}\n"))
    .concat();
    let int = "int(10)\nint(10)\nint(-9)\nint(-9)\nint(5)\nint(5)\nint(7)\nint(7)\nint(8)\nint(8)\nint(0)\nint(0)\nint(7)\nint(7)\n8\n9\n10\n";
    let float = "float(5.5)\nfloat(5.5)\nfloat(-4.5)\nfloat(-4.5)\nfloat(0.5)\nfloat(0.5)\nfloat(2.5)\nfloat(2.5)\nfloat(3.5)\nfloat(3.5)\nfloat(0)\nfloat(0)\nfloat(2.5)\nfloat(2.5)\n3.5\n4.5\n5.5\n";
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, format!("{array}{int}{float}"));
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// `/`, `%` and `**`, and their compound assignments, refuse an array operand with the same
/// `TypeError` as `+`, `-` and `*` (#2810) instead of casting it to a number, also when the
/// result is unused inside a `try`; numeric `mixed` operands keep their results.
#[test]
fn test_mixed_division_modulo_and_power_refuse_an_array_operand() {
    let output = compile_and_run_with_heap_debug(
        r#"<?php
final class Point {}
function d(mixed $a, mixed $b): mixed { return $a / $b; }
function m(mixed $a, mixed $b): mixed { return $a % $b; }
function p(mixed $a, mixed $b): mixed { return $a ** $b; }
function half(mixed $a): mixed { return $a / 2; }
function list3(): mixed { return [1, 2, 3]; }
$cases = [
    fn () => d([1], 2), fn () => d(4, [1]), fn () => m([1], 2), fn () => m(4, [1]),
    fn () => p([1], 2), fn () => p(2, [1]), fn () => d(new Point(), ["k" => 1]),
    fn () => m(null, [1]), fn () => p([1], [2]), fn () => half([1]), fn () => list3() % 2,
    function () { $x = 10; $x /= list3(); return $x; },
    function () { $x = list3(); $x %= 3; return $x; },
    function () { $x = 2; $x **= list3(); return $x; },
];
foreach ($cases as $case) {
    try { $case(); echo "no error\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
$a = $argc > 0 ? [1] : 1;
try { $a / 2; echo "unused: no error\n"; } catch (TypeError $e) { echo "unused: ", $e->getMessage(), "\n"; }
try { 2 ** $a; echo "unused: no error\n"; } catch (TypeError $e) { echo "unused: ", $e->getMessage(), "\n"; }
echo json_encode(d(7, 2)), json_encode(d("8", 4)), json_encode(m(7, 3)), json_encode(p(2, 10)), json_encode(p(2.0, -1)), "\n";
"#,
    );
    assert!(output.success, "stdout={:?}\nstderr={}", output.stdout, output.stderr);
    assert_eq!(
        output.stdout,
        "Unsupported operand types: array / int\n\
         Unsupported operand types: int / array\n\
         Unsupported operand types: array % int\n\
         Unsupported operand types: int % array\n\
         Unsupported operand types: array ** int\n\
         Unsupported operand types: int ** array\n\
         Unsupported operand types: Point / array\n\
         Unsupported operand types: null % array\n\
         Unsupported operand types: array ** array\n\
         Unsupported operand types: array / int\n\
         Unsupported operand types: array % int\n\
         Unsupported operand types: int / array\n\
         Unsupported operand types: array % int\n\
         Unsupported operand types: int ** array\n\
         unused: Unsupported operand types: array / int\n\
         unused: Unsupported operand types: int ** array\n\
         3.52110240.5\n",
        "{}",
        output.stderr
    );
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// An owned temporary on the side of an operator opposite the array is released when the
/// `TypeError` unwinds (#2810 review): `s() / $array` used to pin only the array-capable side,
/// so the fresh string leaked under `/`, `%`, `**`, `+`, `-` and `*` alike.
#[test]
fn test_array_operand_type_error_releases_the_other_operand_temporary() {
    let output = compile_and_run_with_heap_debug(
        r#"<?php
function s(): string { return str_repeat("1", 4000) . "2"; }
function t(): string { $a = "1"; $a .= "2"; return strtoupper($a); }
function sub(mixed $m) { return t() - $m; }
$m = $argc > 0 ? [1] : 1;
try { s() / $m; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { $m % t(); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { t() ** $m; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { t() + $m; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { $m * s(); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { sub([1]); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
    );
    assert!(output.success, "stdout={:?}\nstderr={}", output.stdout, output.stderr);
    assert_eq!(
        output.stdout,
        "Unsupported operand types: string / array\n\
         Unsupported operand types: array % string\n\
         Unsupported operand types: string ** array\n\
         Unsupported operand types: string + array\n\
         Unsupported operand types: array * string\n\
         Unsupported operand types: string - array\n",
        "{}",
        output.stderr
    );
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}
