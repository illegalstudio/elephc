//! Purpose:
//! Integration tests for integer arithmetic appended to a declared `array<int>` local.
//!
//! Called from:
//! - `cargo test` through Rust's test harness, via `arrays/mod.rs`.
//!
//! Key details:
//! - The checker types `int + int`, `int * int` and a running accumulator as `mixed`, because
//!   overflow promotes them to float. Appended to a declared `array<int>`, such a value used to
//!   widen the local to `array<mixed>`, so a declared `array<int>` return or property rejected
//!   the natural accumulator loop.
//! - The append now stores the integer, and an overflowed float violates the declaration: it
//!   throws the `TypeError` eval raises for the same write, as a declared `int` property does.
//! - The loop-storage fixed point and the body check judge an append with one test on the
//!   value's shape, so a local assigned in a condition, an operand or a nested loop header
//!   keeps the loop's `array<int>`. A read before the local's first store appends `null`,
//!   which throws the same `TypeError`, as in eval.
//! - Values that may be a real float, or that are not arithmetic at all, keep widening; the
//!   error suite covers those.

use crate::support::*;

/// The accumulator loop and the doubled value of the original report keep integer storage.
#[test]
fn test_declared_int_array_keeps_integer_arithmetic_appends() {
    let out = compile_and_run(r#"<?php
final class Boundaries
{
    private array<int> $offsets = [0];

    public function assign(array<string> $clusters): void
    {
        array<int> $offsets = [0];
        $offset = 0;
        foreach ($clusters as $cluster) {
            $offset += strlen($cluster);
            $offsets[] = $offset;
        }
        $this->offsets = $offsets;
    }

    public function describe(): string
    {
        return implode(',', $this->offsets);
    }
}

function doubled(int $value): array<int>
{
    array<int> $values = [0];
    $values[] = $value * 2;
    return $values;
}

$boundaries = new Boundaries();
$boundaries->assign(['e', "e\u{0301}", "\u{1F469}\u{200D}\u{1F4BB}"]);
echo $boundaries->describe(), "\n";
echo implode(',', doubled(4)), "\n";
"#);
    assert_eq!(out, "0,1,4,15\n0,8\n");
}

/// Counters, negations and locals assigned inside a loop body append as integers.
#[test]
fn test_declared_int_array_loop_integer_appends() {
    let out = compile_and_run(r#"<?php
function squares(int $n): array<int> {
    array<int> $values = [];
    for ($i = 0; $i < $n; $i++) {
        $sq = $i * $i;
        $values[] = $sq;
    }
    return $values;
}

function counted(int $n): array<int> {
    array<int> $values = [];
    $i = 0;
    while ($i < $n) {
        $i++;
        $values[] = $i;
        $values[] = -$i;
    }
    return $values;
}

function sums(array<int> $xs): array<int> {
    array<int> $out = [];
    $total = 0;
    foreach ($xs as $x) {
        $total = $total + strlen((string) $x) * 3 - 1;
        $out[] = $total;
    }
    return $out;
}

echo implode(',', squares(5)), "\n";
echo implode(',', counted(3)), "\n";
echo implode(',', sums([5, 12, 300])), "\n";
"#);
    assert_eq!(out, "0,1,4,9,16\n1,-1,2,-2,3,-3\n2,7,15\n");
}

/// An overflowed product is a float, which the declared `array<int>` refuses with the
/// `TypeError` eval raises for the same write; the array keeps its earlier elements.
#[test]
fn test_declared_int_array_append_overflow_throws_type_error() {
    let out = compile_and_run(r#"<?php
function overflow(int $value): array<int> {
    array<int> $values = [1];
    $values[] = $value * 2;
    return $values;
}

function running(array<int> $steps): array<int> {
    array<int> $totals = [];
    $total = 0;
    try {
        foreach ($steps as $step) {
            $total += $step;
            $totals[] = $total;
        }
    } catch (TypeError $e) {
        echo get_class($e), ": ", $e->getMessage(), "\n";
    }
    return $totals;
}

echo implode(',', overflow(4)), "\n";
try {
    overflow(PHP_INT_MAX);
    echo "stored\n";
} catch (TypeError $e) {
    echo get_class($e), ": ", $e->getMessage(), "\n";
}
echo implode(',', running([1, PHP_INT_MAX, 5])), "\n";
"#);
    assert_eq!(
        out,
        "1,8\nTypeError: Array write violates typed local array<int>\n\
         TypeError: Array write violates typed local array<int>\n1\n"
    );
}

/// The declaration is strict like eval's: `PHP_INT_MIN - 1` promotes to a float that rounds
/// to exactly -2^63, which a PHP `int` property would accept, and the append still refuses it.
#[test]
fn test_declared_int_array_append_refuses_every_overflowed_float() {
    let out = compile_and_run(r#"<?php
function below(int $one): array<int> {
    array<int> $values = [PHP_INT_MIN];
    try {
        $values[] = PHP_INT_MIN - $one;
    } catch (TypeError $e) {
        echo $e->getMessage(), "\n";
    }
    return $values;
}
function chained(int $one): array<int> {
    array<int> $values = [];
    try {
        $values[] = (PHP_INT_MAX + $one) - 1000000;
    } catch (TypeError $e) {
        echo $e->getMessage(), "\n";
    }
    return $values;
}
echo count(below($argc)), "\n";
echo count(chained($argc)), "\n";
"#);
    assert_eq!(
        out,
        "Array write violates typed local array<int>\n1\n\
         Array write violates typed local array<int>\n0\n"
    );
}

/// An append in a `for` loop's update converts like one in its body: the in-range products
/// keep `array<int>` storage (a declared `array<int>` return accepts them), an overflow throws,
/// and a nested loop's update is covered too. The update used to widen the local to
/// `array<mixed>` and store the overflowed float; a comma-separated init of a nested loop
/// binds its locals for that loop's body and update too.
#[test]
fn test_declared_int_array_for_update_appends() {
    let out = compile_and_run(r#"<?php
function multiples(int $n): array<int> {
    array<int> $out = [];
    for ($i = 0; $i < 3; $out[] = $i * $n) { $i++; }
    return $out;
}
function nested(int $n): array<int> {
    array<int> $out = [];
    for ($j = 0; $j < 2; $j++) {
        for ($i = 0; $i < 2; $out[] = $i + $j * $n) { $i++; }
    }
    return $out;
}
function overflow(int $n): array<int> {
    array<int> $out = [];
    try {
        for ($i = 0; $i < 1; $out[] = $i + $n) { $i++; }
    } catch (TypeError $e) {
        echo $e->getMessage(), "\n";
    }
    return $out;
}
function comma(int $n): array<int> {
    array<int> $out = [];
    for ($a = 0; $a < 1; $a++) {
        for ($i = 1, $j = $n; $i < 3; $out[] = $i * $j) {
            $out[] = $i * $j;
            $i++;
        }
    }
    return $out;
}
echo implode(',', multiples(2)), "\n";
echo implode(',', nested(10)), "\n";
echo count(overflow(PHP_INT_MAX)), "\n";
echo implode(',', comma(2)), "\n";
try { comma(PHP_INT_MAX); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#);
    assert_eq!(
        out,
        "2,4,6\n1,2,11,12\nArray write violates typed local array<int>\n0\n\
         2,4,4,6\nArray write violates typed local array<int>\n"
    );
}

/// A parenthesized assignment statement (`($i = $k + 1);`) binds its local for the appends
/// after it, in a loop body and as a nested loop's init, so the loop keeps `array<int>`
/// storage and an overflow throws. The scan used to see only plain assignment statements.
#[test]
fn test_declared_int_array_appends_after_parenthesized_assignments() {
    let out = compile_and_run(r#"<?php
function paren(int $n): array<int> {
    array<int> $out = [];
    for ($k = 0; $k < 2; $k++) {
        ($i = $k + 1);
        $out[] = $i + $n;
    }
    return $out;
}
function parenInit(int $n): array<int> {
    array<int> $out = [];
    for ($k = 0; $k < 1; $k++) {
        for (($i = 0); $i < 3; $i++) { $out[] = $i * $n; }
    }
    return $out;
}
function parenOverflow(int $n): void {
    array<int> $out = [];
    for ($k = 0; $k < 1; $k++) {
        ($i = $n * 4611686018427387904);
        try { $out[] = $i + $i; echo "stored\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    }
    echo count($out), "\n";
}
echo implode(',', paren(5)), "\n";
echo implode(',', parenInit(2)), "\n";
parenOverflow(1);
"#);
    assert_eq!(out, "6,7\n0,2,4\nArray write violates typed local array<int>\n0\n");
}

/// A chained assignment (`$i = $j = $k + 1`) binds and proves both locals for the appends
/// after it, in a loop body, as a top-level `for` init and as a nested one, and an overflow
/// still throws. The outer local used to lose its integer proof and the inner one its binding,
/// so the loop widened the array to `array<mixed>`.
#[test]
fn test_declared_int_array_appends_after_chained_assignments() {
    let out = compile_and_run(r#"<?php
function inner(int $n): array<int> {
    array<int> $out = [];
    for ($k = 0; $k < 2; $k++) { $i = $j = $k + 1; $out[] = $j * $n; }
    return $out;
}
function outer(int $n): array<int> {
    array<int> $out = [];
    for ($k = 0; $k < 2; $k++) { $i = $j = $k + 1; $out[] = $i * $n; }
    return $out;
}
function chainedInit(int $n): array<int> {
    array<int> $out = [];
    for ($i = $j = 0; $i < $n; $i++) { $out[] = $i * 3; }
    return $out;
}
function nestedInit(int $n): array<int> {
    array<int> $out = [];
    for ($k = 0; $k < 1; $k++) {
        for ($i = $j = 0; $i < 2; $i++) { $out[] = $j + $n; }
    }
    return $out;
}
function chainOverflow(int $n): void {
    array<int> $out = [];
    for ($k = 0; $k < 1; $k++) {
        $i = $j = $n * 4611686018427387904;
        try { $out[] = $i + $j; echo "stored\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    }
    echo count($out), "\n";
}
echo implode(',', inner(3)), "\n";
echo implode(',', outer(3)), "\n";
echo implode(',', chainedInit(3)), "\n";
echo implode(',', nestedInit(3)), "\n";
chainOverflow(1);
"#);
    assert_eq!(out, "3,6\n3,6\n0,3,6\n3,3\nArray write violates typed local array<int>\n0\n");
}

/// An assignment in a `for`, `while` or `if` condition binds its local for the appends the
/// condition guards, and an appended assignment (`$v[] = $i = $k + 1`) appends the integer it
/// stores; overflows still throw. Both used to widen the array to `array<mixed>`.
#[test]
fn test_declared_int_array_appends_from_condition_and_appended_assignments() {
    let out = compile_and_run(r#"<?php
function forCondition(int $n): array<int> {
    array<int> $v = [];
    for ($k = 0; ($i = $k + 1) <= $n; $k++) { $v[] = $i; }
    return $v;
}
function whileCondition(int $n): array<int> {
    array<int> $v = [];
    $k = 0;
    while (($i = $k + 1) <= $n) { $v[] = $i * 2; $k++; }
    return $v;
}
function ifCondition(int $n): array<int> {
    array<int> $v = [];
    for ($k = 0; $k < 2; $k++) { if (($i = $k + $n) > 0) { $v[] = $i; } }
    return $v;
}
function appended(int $k, int $n): array<int> {
    array<int> $v = [];
    $v[] = $i = $k + 1;
    for ($m = 0; $m < 2; $m++) { $v[] = $i = $j = $m * $n; $v[] = $j; }
    return $v;
}
function conditionOverflow(int $n): void {
    array<int> $v = [];
    try {
        for ($k = 0; ($i = $k + $n) > 0 && $k < 1; $k++) { $v[] = $i + $i; }
    } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    echo count($v), "\n";
}
function appendedOverflow(int $n): void {
    array<int> $v = [];
    try { $v[] = $i = $n * 2; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    echo count($v), "\n";
}
echo implode(',', forCondition(3)), "\n";
echo implode(',', whileCondition(2)), "\n";
echo implode(',', ifCondition(1)), "\n";
echo implode(',', appended(1, 3)), "\n";
conditionOverflow(4611686018427387904);
appendedOverflow(PHP_INT_MAX);
"#);
    let refused = "Array write violates typed local array<int>\n";
    assert_eq!(out, format!("1,2,3\n2,4\n1,2\n2,0,0,3,3\n{refused}0\n{refused}0\n"));
}

/// A local assigned in an `if` condition, an `echo`, a `switch` subject, a nested `for` header,
/// a short ternary, or the left operand of the appended product keeps the loop's `array<int>`:
/// the loop contract and the body check judge the append with the same test, wherever the
/// local is bound. An overflow still throws. Each of these used to widen to `array<mixed>`.
#[test]
fn test_declared_int_array_appends_after_assignments_anywhere_in_the_loop() {
    let out = compile_and_run(r#"<?php
function afterIf(int $n): array<int> {
    array<int> $v = [];
    for ($k = 0; $k < 2; $k++) {
        if ($i = $k + 1) {}
        $v[] = $i * $n;
    }
    return $v;
}
function afterEchoAndSwitch(int $n): array<int> {
    array<int> $v = [];
    for ($k = 0; $k < 2; $k++) {
        echo $i = $k + 1;
        $v[] = $i * $n;
        switch ($j = $k + 10) { default: break; }
        $v[] = $j;
    }
    echo "\n";
    return $v;
}
function afterNestedFor(int $n): array<int> {
    array<int> $v = [];
    for ($k = 0; $k < 2; $k++) {
        for ($i = $k + 1; $i < 2; $i++) {}
        $v[] = $i * $n;
    }
    return $v;
}
function fromOperands(int $n): array<int> {
    array<int> $v = [];
    for ($k = 0; $k < 2; $k++) {
        if (($j = $k + 1) ?: 0) { $v[] = $j * $n; }
        $v[] = ($m = $k + 1) * $m;
    }
    return $v;
}
function overflowAfterIf(int $n): void {
    array<int> $v = [];
    try {
        for ($k = 0; $k < 1; $k++) {
            if ($i = $k + $n) {}
            $v[] = $i + $i;
        }
    } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    echo count($v), "\n";
}
echo implode(',', afterIf(3)), "\n";
echo implode(',', afterEchoAndSwitch(3)), "\n";
echo implode(',', afterNestedFor(3)), "\n";
echo implode(',', fromOperands(3)), "\n";
overflowAfterIf(4611686018427387904);
"#);
    assert_eq!(
        out,
        "3,6\n12\n3,10,6,11\n6,6\n3,1,6,4\nArray write violates typed local array<int>\n0\n"
    );
}

/// A read of an integer-valued local before its first store appends `null`, which a declared
/// `array<int>` refuses with the `TypeError` eval raises for the same write, after PHP's
/// undefined-variable warning: for an arithmetic local (a `mixed` read) and for one whose
/// stores are all `int` (a `null` the append boxes before narrowing it).
#[test]
fn test_declared_int_array_append_of_unbound_read_throws_type_error() {
    let out = compile_and_run_capture(r#"<?php
function unboundRead(): void {
    array<int> $v = [];
    try {
        for ($k = 0; $k < 2; $k++) { $v[] = $i; $i = $k + 5; }
    } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    echo count($v), "\n";
}
function unboundIntRead(): void {
    array<int> $v = [];
    try {
        for ($k = 0; $k < 2; $k++) { $v[] = $j; $j = 7; }
    } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    echo count($v), "\n";
}
unboundRead();
unboundIntRead();
"#);
    let refused = "Array write violates typed local array<int>\n0\n";
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, format!("{refused}{refused}"));
    assert!(out.stderr.contains("Warning: Undefined variable $i"), "{}", out.stderr);
    assert!(out.stderr.contains("Warning: Undefined variable $j"), "{}", out.stderr);
}

/// A negated `PHP_INT_MIN` is the float `2^63`, which a declared `array<int>` refuses; the
/// raw negation used to wrap it back to `PHP_INT_MIN` and append that.
#[test]
fn test_declared_int_array_append_of_negated_int_min_throws() {
    let out = compile_and_run(r#"<?php
function append(int $i): void {
    array<int> $v = [];
    try { $v[] = -$i; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    echo implode(',', $v), "\n";
}
append(PHP_INT_MIN);
append(5);
"#);
    assert_eq!(out, "Array write violates typed local array<int>\n\n-5\n");
}

/// Converted appends release the boxed arithmetic results they replace, also when refused.
#[test]
fn test_declared_int_array_integer_appends_do_not_leak() {
    let out = compile_and_run_with_heap_debug(r#"<?php
function build(int $n): array<int> {
    array<int> $values = [];
    $total = 0;
    for ($i = 0; $i < $n; $i++) {
        $total += $i * 3;
        $values[] = $total;
        $values[] = $total - $i;
    }
    return $values;
}
function refused(int $value): array<int> {
    array<int> $values = [];
    $values[] = $value * 2;
    return $values;
}
echo implode(',', build(4)), "\n";
try { refused(PHP_INT_MAX); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "0,0,3,2,9,7,18,15\nArray write violates typed local array<int>\n",
        "{}", out.stderr
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
