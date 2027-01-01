//! Purpose:
//! End-to-end regressions for the storage of array literal elements, and of branch values, whose
//! type follows an operand: `-$x`, `+$x`, `$x * 1`, `++$x` and `$x--`.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every operand is a parameter, so constant folding cannot type the element.
//! - Expected output comes from PHP 8.5.

use crate::support::*;

/// `-$x`, `+$x`, `$x * 1`, `++$x` and `$x--` keep the float or string they give as
/// literal elements. The typers read the syntactic `int`, so `[-$n]` with 2.5 held `-2`.
#[test]
fn test_literal_elements_keep_the_type_of_unary_and_identity_arithmetic() {
    let out = compile_and_run(
        r#"<?php
function show(mixed ...$values): void {
    foreach ($values as $value) { echo var_export($value, true), " "; }
    echo "\n";
}
function values(mixed $n, float $f, string $s, int $i, bool $c): void {
    $list = [-$n, +$n, $f * 1, $s + 0, $f - 0, -3];
    show($list[0], $list[1], $list[2], $list[3], $list[4], $list[5]);
    $keyed = ["neg" => -$n, "int" => -$i, "pos" => +$s];
    show($keyed["neg"], $keyed["int"], $keyed["pos"]);
    show([++$i][0], [$f++][0], ["k" => $n--]["k"], [--$f][0], [$s++][0]);
}
values(2.5, 1.25, "7", 5, true);
values("3", -0.5, "8.5", -6, false);
"#,
    );
    assert_eq!(
        out,
        concat!(
            "-2.5 2.5 1.25 7 1.25 -3 \n",
            "-2.5 -5 7 \n",
            "6 1.25 2.5 1.25 '7' \n",
            "-3 3 -0.5 8.5 -0.5 -3 \n",
            "-3 6 8.5 \n",
            "-5 -0.5 '3' -0.5 '8.5' \n",
        )
    );
}

/// The same expressions as the arm of a ternary or a `match`, whose merge read the same `int`.
#[test]
fn test_branches_keep_the_type_of_unary_and_identity_arithmetic() {
    let out = compile_and_run(
        r#"<?php
function pick(mixed $n, float $f, bool $c): void {
    echo var_export($c ? -$n : 1, true), " ", var_export($c ? $f * 1 : 0, true), " ";
    echo var_export(match (true) { $c => +$n, default => 0 }, true), " ";
    echo var_export($c ? ++$n : 1, true), "\n";
}
pick(2.5, 1.25, true);
pick("3", 1.25, true);
pick(2.5, 1.25, false);
"#,
    );
    assert_eq!(
        out,
        concat!(
            "-2.5 1.25 2.5 3.5\n",
            "-3 1.25 3 4\n",
            "1 0 0 1\n",
        )
    );
}

/// A loop that rebuilds a literal from `-$n` or `+$n` widens the storage its first iteration reads,
/// alone and as a ternary arm, and releases every boxed element.
#[test]
fn test_loop_rebuilt_literals_keep_the_type_of_unary_arithmetic() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function rebuild(mixed $n, bool $c): void {
    $keyed = ["k" => 0];
    $list = [0];
    $branch = ["k" => 0];
    for ($i = 0; $i < 3; $i++) {
        echo var_export($keyed["k"], true), " ", var_export($list[0], true), " ";
        echo var_export($branch["k"], true), "\n";
        $keyed = ["k" => -$n];
        $list = [+$n];
        $branch = ["k" => $c ? -$n : 1];
        $n++;
    }
}
rebuild(2.5, true);
rebuild("4", false);
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        concat!(
            "0 0 0\n",
            "-2.5 2.5 -2.5\n",
            "-3.5 3.5 -3.5\n",
            "0 0 0\n",
            "-4 4 1\n",
            "-5 5 1\n",
        )
    );
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// A static array of ints is read with that type by the next call, so `[-$n]` stores ints there. A
/// loop that rebuilds a keyed or nested literal from `$n++` boxes it, since the step may overflow.
#[test]
fn test_static_and_loop_storage_of_negated_and_stepped_elements() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function next_value(int $n): int { static $last = [0]; $seen = $last[0]; $last = [-$n]; return $seen; }
echo next_value(3), " ", next_value(4), " ", next_value(5), "\n";
function flip(): int { static $map = ["a" => 1]; $map = ["a" => -$map["a"]]; return $map["a"]; }
echo flip(), " ", flip(), " ", flip(), "\n";
function in_loop(int $n): void {
    static $map = ["k" => 0];
    for ($i = 0; $i < 3; $i++) { echo $map["k"], " "; $map = ["k" => -$n]; $n++; }
    echo "\n";
}
in_loop(3);
in_loop(7);
function overflow(): void {
    $n = PHP_INT_MAX - 1;
    $m = PHP_INT_MIN + 1;
    $map = ["k" => 0];
    $nested = [[0]];
    for ($i = 0; $i < 4; $i++) {
        echo var_export($map["k"], true), " ", var_export($nested[0][0], true), "\n";
        $map = ["k" => $n++];
        $nested = [[$m--]];
    }
}
overflow();
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        concat!(
            "0 -3 -4\n",
            "-1 1 -1\n",
            "0 -3 -4 \n",
            "-5 -7 -8 \n",
            "0 0\n",
            "9223372036854775806 -9223372036854775807\n",
            "9223372036854775807 -9223372036854775807-1\n",
            "9.223372036854776E+18 -9.223372036854776E+18\n",
        )
    );
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// A static int array keeps its raw ints when the literal is nested, chained or assigned in a
/// condition; a literal in a call's argument is not one of its elements.
#[test]
fn test_static_int_arrays_take_nested_and_expression_assignments() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function rows(int $n) { static $q = [[0]]; $old = $q[0][0]; $q = [[-$n]]; return $old; }
function keyed(int $n) { static $q = ["x" => [0]]; $old = $q["x"][0]; $q = ["x" => [-$n]]; return $old; }
function loop(int $n) { static $q = [[0]]; for ($i = 0; $i < 3; $i++) { $q = [[-$i, $i]]; } return $q[0][0] + $n; }
function sizes(array $list) { return [count($list)]; }
function argument(int $n) { static $q = [[0]]; $q = [sizes([-$n, 1.5])]; return $q[0][0]; }
function chained(int $n) { static $q = [0]; $old = $q[0]; $w = $q = [-$n]; return $old . count($w) . $w[0]; }
function tested(int $n) { static $q = [0]; if (($q = [-$n]) && $n) { return $q[0]; } return "none"; }
echo rows(3), rows(4), rows(5), "\n";
echo keyed(3), keyed(4), keyed(5), "\n";
echo loop(1), loop(2), argument(1), argument(2), "\n";
echo chained(3), chained(4), "\n";
echo tested(3), tested(0), "\n";
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        concat!(
            "0-3-4\n",
            "0-3-4\n",
            "-1022\n",
            "01-3-31-4\n",
            "-3none\n",
        )
    );
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// Writing an element read from an `array<mixed>` into an int array releases the box that was read.
#[test]
fn test_int_array_writes_release_the_boxed_element_they_read() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Pair { public $list = [1, 2]; public static $shared = [1, 2]; }
function swap(int $n): string {
    $q = [1, 2];
    [$q[0], $q[1]] = [$q[1] + $n, -$q[0]];
    $boxed = [$n + 1, 5];
    $q[0] = $boxed[0];
    return json_encode([$q, $boxed]);
}
$pair = new Pair;
for ($i = 0; $i < 3; $i++) {
    echo swap($i);
    [$pair->list[1], Pair::$shared[0]] = [-$i, $i + 2];
    echo json_encode([$pair->list, Pair::$shared]), "\n";
}
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        concat!(
            "[[1,-1],[1,5]][[1,0],[2,2]]\n",
            "[[2,-1],[2,5]][[1,-1],[3,2]]\n",
            "[[3,-1],[3,5]][[1,-2],[4,2]]\n",
        )
    );
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// An int operand keeps the raw int slot, so such literals still fit int arrays: properties, static
/// rows, `array_merge()` and the sorts. A property without a default takes any operand's type.
#[test]
fn test_int_operands_keep_the_storage_of_int_arrays() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Slots {
    public $list = [0, 1];
    public $map = ["a" => [0]];
    public static $shared = [0];
    public $start = [];
    public $any;
    public function ints(int $n): array {
        $this->list = [$this->list[1] * 1, -$n];
        $this->map = ["a" => [-$n]];
        $step = $n; self::$shared = [$step--];
        $this->start = [-$n];
        return array_merge($this->list, [-$n, +$n]);
    }
    public function push(int $n): array {
        $this->list[] = $n;
        array_push($this->list, 5, 6);
        sort($this->list);
        sort($this->map["a"]);
        return $this->list;
    }
    public function any(mixed $n): void { $this->any = [-$n, [+$n]]; }
}
$slots = new Slots;
echo json_encode($slots->ints(4)), json_encode($slots->push(3)), "\n";
echo json_encode([$slots->list, $slots->map, $slots->start, Slots::$shared]), "\n";
foreach ([2.5, 3, "4.5"] as $value) {
    $slots->any($value);
    echo json_encode($slots->any), "\n";
}
function rows(int $n): string {
    static $q = [[1, 2]];
    $old = json_encode($q);
    foreach ($q as $i => $row) { $q[$i] = [$n++, -$row[0]]; }
    $q[] = [-$n];
    return $old;
}
echo rows(1), rows(2), rows(3), "\n";
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        concat!(
            "[1,-4,-4,4][-4,1,3,5,6]\n",
            "[[-4,1,3,5,6],{\"a\":[-4]},[-4],[4]]\n",
            "[-2.5,[2.5]]\n",
            "[-3,[3]]\n",
            "[-4.5,[4.5]]\n",
            "[[1,2]][[1,-1],[-2]][[2,-1],[3,2],[-4]]\n",
        )
    );
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// A static int array that a loop replaces with a mixed array keeps the elements readable.
///
/// The literal rules for raw int slots must not change how other values are stored: the first draft
/// printed the address of a boxed string here.
#[test]
fn test_static_int_array_replaced_by_a_mixed_array_in_a_loop() {
    let out = compile_and_run(
        r#"<?php
function rows() { static $q = [0]; foreach ([[1], ["b"], [2.5]] as $r) { echo json_encode($q); $q = $r; } echo "\n"; }
rows(); rows();
function dedupe($l) { static $prev = ["id" => 0]; foreach ($l as $row) { if ($row["id"] !== $prev["id"]) echo $row["id"], ";"; $prev = $row; } }
dedupe([["id" => 1], ["id" => "x"], ["id" => "x"]]); dedupe([["id" => "x"]]); echo "\n";
function mix(mixed $m, array $a) { static $q = [0]; for ($i = 0; $i < 3; $i++) { if ($i % 2) $q = [-$m]; else $q = $a; echo json_encode($q); } echo "\n"; }
mix(3, ["x"]); mix(4, [2.5]);
"#,
    );
    assert_eq!(
        out,
        concat!(
            "[0][1][\"b\"]\n",
            "[2.5][1][\"b\"]\n",
            "1;x;\n",
            "[\"x\"][-3][\"x\"]\n",
            "[2.5][-4][2.5]\n",
        )
    );
}

/// Statements that only read a boxed branch result release it.
#[test]
fn test_consumers_release_a_boxed_branch_result() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class O { public static $s = ["s"]; }
function f(mixed $m, int $i, bool $c, array $g) {
    print($c ? -$m : 1);
    O::$s[] = $c ? -$m : 1;
    echo substr("abcd", $c ? -$m : 1), substr("abcd", 0, $c ? -$m : 1);
    for ($j = 0; $j < 2; $j++) { $l = $g; $l[] = $c ? -$i : 1; $i++; }
    echo json_encode($l), "\n";
}
f(1, 1, true, ["s"]); f(2, 1, false, [1]); f(3, 4, true, ["a" => 1]);
echo json_encode(O::$s), "\n";
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        concat!(
            "-1dabc[\"s\",-2]\n",
            "1bcda[1,1]\n",
            "-3bcda{\"a\":1,\"0\":-5}\n",
            "[\"s\",-1,1,-3]\n",
        )
    );
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}
