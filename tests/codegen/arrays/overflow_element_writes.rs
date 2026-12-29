//! Purpose:
//! Integration tests for keyed writes of integer arithmetic into `array<int>` storage.
//!
//! Called from:
//! - `cargo test` through Rust's test harness, via `arrays/mod.rs`.
//!
//! Key details:
//! - PHP promotes an overflowing `+`, `-` or `*` to float. The element write used to cast
//!   that boxed result to `int`, which stored `PHP_INT_MIN` where PHP stores `9.2233720368547758E+18`.
//! - Arithmetic a literal operand or a `for` counter bounds stays raw `int` storage, so the
//!   negative cases (a reassigned or aliased counter, an inclusive bound at `PHP_INT_MAX`) matter
//!   as much as the positive ones: a wrong proof clamps the value again.
//! - Expected outputs are PHP's. Overflowing operands come from `$argc`, so nothing folds.

use crate::support::*;

/// Runs a program under the heap debugger and returns its output once the leak summary is clean.
fn run_clean(source: &str) -> String {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}\n{}", out.stdout, out.stderr);
    out.stdout
}

/// The original report: `$a[0] = $n + 1` stores the float the addition overflowed to.
#[test]
fn test_overflowed_addition_written_to_int_element() {
    let out = run_clean(r#"<?php
function f(int $n){ $a=[3,1,2]; $a[0]=$n+1; return $a; }
echo json_encode(f(PHP_INT_MAX-1+$argc)), json_encode(f($argc));
"#);
    assert_eq!(out, "[9.223372036854776e+18,1,2][2,1,2]");
}

/// Compound writes, stored locals, branches and assignment results keep the float.
#[test]
fn test_overflowed_arithmetic_forms_written_to_int_elements() {
    let out = run_clean(r#"<?php
$big = PHP_INT_MAX - 1 + $argc;
function compound(int $n) { $a = [$n, 1, 2]; $a[0] += 1; return $a; }
function decrement(int $n) { $a = [0 - $n, 1, 2]; $a[0] -= $n; return $a; }
function through_local(int $n) { $a = [3, 1, 2]; $x = $n + 1; $a[0] = $x; return $a; }
function branch(int $n) { $a = [3, 1, 2]; if ($n > 1) { $a[0] = $n + 1; } return $a; }
function ternary(int $n) { $a = [3, 1, 2]; $a[0] = $n > 5 ? $n + 1 : 0; return $a; }
function result(int $n) { $a = [3, 1, 2]; $x = ($a[0] = $n + 1); return [$x, $a]; }
function product(int $n) { $a = [3, 1, 2]; $a[0] = $n * 2; $a[0] = $n * 3; return $a; }
function in_loop(int $n) { $a = [3, 1, 2]; for ($i = 0; $i < 3; $i++) { $a[$i] = $n + $i; } return $a; }
function kept(int $n) { static $a = [3, 1, 2]; $a[0] = $n + 1; return $a; }
$closure = function (int $n) { $a = [3, 1, 2]; $a[0] = $n + 1; return $a; };
foreach ([compound($big), decrement($big), through_local($big), branch($big),
    ternary($big), result($big), product($big), in_loop($big), kept($big), $closure($big)] as $row) {
    echo json_encode($row), "\n";
}
"#);
    assert_eq!(out, "[9.223372036854776e+18,1,2]\n\
        [-1.8446744073709552e+19,1,2]\n[9.223372036854776e+18,1,2]\n[9.223372036854776e+18,1,2]\n\
        [9.223372036854776e+18,1,2]\n[9.223372036854776e+18,[9.223372036854776e+18,1,2]]\n\
        [2.7670116110564327e+19,1,2]\n\
        [9223372036854775807,9.223372036854776e+18,9.223372036854776e+18]\n\
        [9.223372036854776e+18,1,2]\n[9.223372036854776e+18,1,2]\n");
}

/// The widened local stays usable: copies are untouched, and builtins, iteration, aliases,
/// later integer writes and appends read the mixed elements.
#[test]
fn test_widened_int_array_copies_aliases_and_consumers() {
    let out = run_clean(r#"<?php
$big = PHP_INT_MAX - 1 + $argc;
function copied(int $n) { $a = [3, 1, 2]; $b = $a; $a[0] = $n + 1; return [$a, $b]; }
function aliased(int $n) { $a = [3, 1, 2]; $r = &$a; $a[0] = $n + 1; return $r; }
function through_alias(int $n) { $a = [3, 1, 2]; $r = &$a; $r[0] = $n + 1; $r[] = 4; return [$a, count($r)]; }
function consumed(int $n) {
    $a = [3, 1, 2];
    $a[0] = $n + 1;
    sort($a);
    $s = '';
    foreach ($a as $k => $v) { $s .= $k . '=' . $v . ','; }
    $a[] = 5;
    $a[1] = 7;
    return [$s, count($a), array_sum([$a[0], $a[1]]), max($a), $a];
}
for ($round = 0; $round < 2; $round++) {
    echo json_encode(copied($big)), "\n", json_encode(aliased($big)), "\n";
    echo json_encode(through_alias($big)), "\n", json_encode(consumed($big)), "\n";
}
"#);
    let round = "[[9.223372036854776e+18,1,2],[3,1,2]]\n[9.223372036854776e+18,1,2]\n\
        [[9.223372036854776e+18,1,2,4],4]\n\
        [\"0=1,1=2,2=9.2233720368548E+18,\",4,8,9.223372036854776e+18,[1,7,9.223372036854776e+18,5]]\n";
    assert_eq!(out, round.repeat(2));
}

/// A local whose storage may already be a hash at run time widens without losing its keys.
#[test]
fn test_overflow_written_to_promotable_int_array() {
    let out = run_clean(r#"<?php
$big = PHP_INT_MAX - 1 + $argc;
function direct(int $n, int $k) { $a = [1, 2]; $a[$k] = 7; $a[0] = $n + 1; $a[$k + 1] = 8; return $a; }
function looped(int $n, int $k) {
    $a = [1, 2];
    for ($i = 0; $i < 3; $i++) { $a[$k + $i] = $i; }
    $a[$k] = $n + 1;
    return $a;
}
function same_key(int $n, int $k) { $a = [1, 2]; $a[$k] = 5; $a[$k] = $n + 1; return $a; }
function named(int $n, int $k) { $a = [1, 2]; $a[$k] = 7; $b = $a; $a["x"] = $n + 1; return [$a, $b]; }
echo json_encode(direct($big, 1)), json_encode(direct($big, 5)), "\n";
echo json_encode(looped($big, 0)), json_encode(looped($big, 6)), "\n";
echo json_encode(same_key($big, 1)), json_encode(same_key($big, 3)), "\n";
echo json_encode(named($big, 4)), "\n";
"#);
    assert_eq!(out, "[9.223372036854776e+18,7,8]{\"0\":9.223372036854776e+18,\"1\":2,\"5\":7,\"6\":8}\n\
        [9.223372036854776e+18,1,2]{\"0\":1,\"1\":2,\"6\":9.223372036854776e+18,\"7\":1,\"8\":2}\n\
        [1,9.223372036854776e+18]{\"0\":1,\"1\":2,\"3\":9.223372036854776e+18}\n\
        [{\"0\":1,\"1\":2,\"4\":7,\"x\":9.223372036854776e+18},{\"0\":1,\"1\":2,\"4\":7}]\n");
}

/// Bounded arithmetic, which keeps `int` storage, stores the values PHP does.
#[test]
fn test_bounded_arithmetic_element_writes() {
    let out = run_clean(r#"<?php
$big = PHP_INT_MAX - 1 + $argc;
function masks(int $n) { $a = [0, 0, 0]; $a[0] = $n % 10 + 1; $a[1] = ($n & 255) * 2 - 5; $a[2] = -($n >> 1); return $a; }
function counter(int $n) { $a = array_fill(0, 5, 0); for ($i = 0; $i < $n; $i++) { $a[$i] = $i + 1; } return $a; }
function down() { $a = [0, 0, 0]; for ($i = 2; $i >= 0; $i--) { $a[$i] = $i - 5; } return $a; }
function nested() { $a = [0, 0, 0]; for ($r = 0; $r < 2; $r++) { for ($j = 0; $j < 3; $j++) { $a[$j] = $j * $r + 1; } } return $a; }
function built(int $n) { $a = []; for ($i = 0; $i < $n; $i++) { $a[$i] = $i + 1; } return $a; }
function letters(string $s) { $c = [0, 0, 0]; for ($i = 0; $i < strlen($s); $i++) { $c[$i % 3] = ord($s[$i]) - 97; } return $c; }
function mixed_loop(int $n) { $a = [0, 0, 0]; for ($i = 0; $i < 3; $i++) { $a[0] = $i; $a[1] = $n + $i; $a[2] = $i + 1; } return $a; }
function hashed() { $h = ["a" => 0]; for ($i = 0; $i < 3; $i++) { $h["k" . $i] = $i % 2; $h["z"] = $i; } return $h; }
echo json_encode([masks($big), counter(5), down(), nested(), built(4), letters("hello"), mixed_loop($big), hashed()]);
"#);
    assert_eq!(out, "[[8,505,-4611686018427387903],[1,2,3,4,5],[-5,-4,-3],[1,2,3],[1,2,3,4],[11,14,11],\
        [2,9.223372036854776e+18,3],{\"a\":0,\"k0\":0,\"z\":2,\"k1\":1,\"k2\":0}]");
}

/// A counter that the loop can move out of its header's range bounds nothing.
#[test]
fn test_unbounded_counters_keep_overflowed_elements() {
    let out = run_clean(r#"<?php
$big = PHP_INT_MAX - 1 + $argc;
function set_ref(&$x, $v) { $x = $v; }
function near_max(int $n) { $a = [0, 0]; for ($i = 9223372036854775805; $i < $n; $i++) { $a[0] = $i + 1; $a[1] = $i + 2; } return $a; }
function inclusive(int $n) { $a = [0, 0]; for ($i = 9223372036854775805; $i <= $n; $i++) { $a[0] = $i + 1; if (is_float($i)) { break; } } return $a; }
function big_step(int $n) { $a = [0, 0]; for ($i = 0; $i < $n; $i += 4611686018427387904) { $a[0] = $i + 4611686018427387904; } return $a; }
function reassigned(int $n) { $a = [0, 0, 0]; for ($i = 0; $i < 3; $i++) { if ($i == 1) { $i = $n; $a[2] = $i + 1; } } return $a; }
function by_reference(int $n) { $a = [0, 0]; for ($i = 0; $i < 3; $i++) { set_ref($i, $n); $a[0] = $i + 1; break; } return $a; }
function in_condition() { $a = [0, 0]; for ($i = 0; $i < 3 && ($a[1] = $i * 4611686018427387904) >= 0; $i++) { $a[0] = $i + 1; } return $a; }
function shadowed(int $n) {
    $a = [0, 0];
    for ($i = 0; $i < 2; $i++) {
        $f = function () use ($n) { $i = $n; $b = [0]; $b[0] = $i + 1; return $b; };
        $a[$i] = $f()[0];
    }
    return $a;
}
foreach ([near_max($big), inclusive($big), big_step($big), reassigned($big), by_reference($big),
    in_condition(), shadowed($big)] as $row) {
    echo json_encode($row), "\n";
}
"#);
    let f = "9.223372036854776e+18";
    assert_eq!(out, format!("[9223372036854775807,{f}]\n[{f},0]\n[{f},0]\n[0,0,{f}]\n[{f},0]\n\
        [3,{f}]\n[{f},{f}]\n"));
}

/// Storage that cannot widen (a by-reference `array<int>`, an `array<int>` property) refuses
/// the float with a `TypeError` and stays unchanged; a declared local is refused when compiled
/// (`error_tests`), unless the arithmetic is bounded.
#[test]
fn test_fixed_int_array_storage_refuses_overflow() {
    let out = run_clean(r#"<?php
class Holder { public array<int> $items = [3, 1, 2]; public static array<int> $shared = [3, 1, 2]; }
function write(array<int> &$a, int $n): void { $a[0] = $n + 1; }
function bounded(int $n): array<int> {
    array<int> $a = [3, 1, 2];
    for ($i = 0; $i < 3; $i++) { $a[$i] = $i + 4; }
    $a[0] = $n % 10 + 1;
    return $a;
}
$big = PHP_INT_MAX - 1 + $argc;
$h = new Holder();
$x = [3, 1, 2];
foreach ([1, $big] as $v) {
    try { $h->items[0] = $v + 1; echo "ok\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { Holder::$shared[0] = $v + 1; echo "ok\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { write($x, $v); echo "ok\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
echo json_encode([$h->items, Holder::$shared, $x, bounded($big)]);
"#);
    assert_eq!(out, "ok\nok\nok\nArray write violates typed property array<int>\n\
        Array write violates typed property array<int>\nArray write violates typed local array<int>\n\
        [[2,1,2],[2,1,2],[2,1,2],[8,5,6]]");
}

/// A static outlives the call, so it holds boxed elements from its declaration when the body
/// writes one: the reads before the write see what an earlier call stored.
#[test]
fn test_overflow_written_to_static_int_array() {
    let out = run_clean(r#"<?php
function overflow(int $n) { static $a = [3, 1, 2]; $before = $a[0]; $a[0] = $n + 1; return [$before, $a]; }
function counter(int $by) { static $a = [0, 0]; $a[0] = $a[0] + 1; $a[1] += $by; return $a; }
function raw(int $n) { static $a = [3, 1, 2]; $a[$n] = $n; $a[0] = $n % 4 + 1; return $a; }
$big = PHP_INT_MAX - 1 + $argc;
echo json_encode([overflow($big), overflow($big), overflow(1)]), "\n";
echo json_encode([counter(1), counter($big), counter(2)]), "\n";
echo json_encode([raw(1), raw(2)]), "\n";
"#);
    assert_eq!(out, "[[3,[9.223372036854776e+18,1,2]],[9.223372036854776e+18,[9.223372036854776e+18,1,2]],[9.223372036854776e+18,[2,1,2]]]\n[[1,1],[2,9.223372036854776e+18],[3,9.223372036854776e+18]]\n[[2,1,2],[3,1,2]]\n");
}
