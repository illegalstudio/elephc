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

/// `-$x`, `+$x`, `$x * 1`, `++$x` and `$x--` keep the float, string or overflowed value they give as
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
values(2.5, 1.25, "7", PHP_INT_MIN, true);
values("3", -0.5, "8.5", PHP_INT_MAX, false);
"#,
    );
    assert_eq!(
        out,
        concat!(
            "-2.5 2.5 1.25 7 1.25 -3 \n",
            "-2.5 9.223372036854776E+18 7 \n",
            "-9223372036854775807 1.25 2.5 1.25 '7' \n",
            "-3 3 -0.5 8.5 -0.5 -3 \n",
            "-3 -9223372036854775807 8.5 \n",
            "9.223372036854776E+18 -0.5 '3' -0.5 '8.5' \n",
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

/// An untyped property whose default is an int array takes a later `[-$n]`, `[$n + 1]` or `[$mixed]`,
/// and keeps the wider storage when another method stores ints again. The backend refused the first
/// store for want of a slot that fits.
#[test]
fn test_untyped_property_arrays_widen_to_hold_boxed_elements() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Slots {
    public $list = [0, 1];
    public $map = ["a" => 0];
    public static $shared = [0];
    public $empty = [];
    public function negate(int $n): void {
        $this->list = [$this->list[1] * 1, -$n];
        $this->map = ["a" => -$n, "b" => $n + 1];
        self::$shared = [$n--];
        $this->empty = [-$n];
    }
    public function plain() { $this->list = [7]; $this->map = ["a" => 8]; $this->empty = [9]; return $this->list; }
    public function all(): array { return [$this->list, $this->map, self::$shared, $this->empty]; }
    public function keep(mixed $value): array { $this->list = [$value]; return $this->list; }
}
class Child extends Slots { public $list = [5, 6]; }
foreach ([new Slots, new Child] as $slots) {
    echo json_encode($slots->all()), "\n";
    $slots->negate(4);
    echo json_encode($slots->all()), "\n";
    echo json_encode($slots->plain()), json_encode($slots->all()), "\n";
    echo json_encode($slots->keep(2.5)), json_encode($slots->keep("x")), json_encode($slots->plain()), "\n";
}
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        concat!(
            "[[0,1],{\"a\":0},[0],[]]\n",
            "[[1,-4],{\"a\":-4,\"b\":5},[4],[-3]]\n",
            "[7][[7],{\"a\":8},[4],[9]]\n",
            "[2.5][\"x\"][7]\n",
            "[[5,6],{\"a\":0},[4],[]]\n",
            "[[6,-4],{\"a\":-4,\"b\":5},[4],[-3]]\n",
            "[7][[7],{\"a\":8},[4],[9]]\n",
            "[2.5][\"x\"][7]\n",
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

/// The widened slot also takes nested element writes and other keys, and a subclass that redeclares
/// the property reads it the same way.
#[test]
fn test_widened_property_arrays_take_nested_writes_new_keys_and_redeclarations() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Shapes {
    public $list = [0];
    public $rows = [[0]];
    public static $map = ["a" => 1];
    public static $late = [0];
    public function negate(int $n): void { $this->list = [-$n]; }
    public function fill(mixed $row): void { $this->rows = [$row]; }
    public function nested(): string { $this->rows[0][1] = 7; $this->rows[0][0] += 5; return json_encode($this->rows); }
    public static function rekey(int $n): void { self::$map = [5 => -$n]; }
    public static function late(mixed $value): void { static::$late = [$value]; }
}
class Redeclared extends Shapes {
    public $list = [1.5];
    public static $late = ["s", "t"];
    public function first() { return $this->list[0]; }
    public static function own() { return self::$late[0]; }
}
$shapes = new Shapes;
echo $shapes->nested(), " ";
$shapes->fill([3, 4]);
echo $shapes->nested(), "\n";
Shapes::rekey(3);
echo json_encode(Shapes::$map), "\n";
$child = new Redeclared;
echo $child->first(), " ";
$child->negate(4);
echo $child->first(), "\n";
echo Redeclared::own(), " ";
Redeclared::late(7);
echo Redeclared::own(), " ";
Redeclared::late("x");
echo Redeclared::own(), " ", json_encode(Shapes::$late), "\n";
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        concat!(
            "[[5,7]] [[8,7]]\n",
            "{\"5\":-3}\n",
            "1.5 -4\n",
            "s 7 x [0]\n",
        )
    );
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// A boxed element inside a nested literal widens the property as one in the outer array does.
#[test]
fn test_nested_negated_elements_widen_untyped_property_arrays() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Grid {
    public $rows = [[0]];
    public static $shared = [[0]];
    public $map = ["a" => ["b" => 1]];
    public $empty;
    public function negate(int $n): void {
        $this->rows = [[-$n]];
        self::$shared = [[-$n], [1]];
        $this->map = ["a" => ["b" => -$n]];
        $this->empty = [[-$n]];
    }
    public function plain(): void {
        $this->rows = [[7]];
        $this->map = ["c" => ["d" => 5]];
        $this->empty = [[1]];
        $this->rows[0][0]++;
        $this->empty[0][] = 4;
    }
}
$grid = new Grid;
echo json_encode([$grid, Grid::$shared]), "\n";
$grid->negate(2);
echo json_encode([$grid, Grid::$shared]), "\n";
$grid->plain();
echo json_encode($grid), "\n";
$grid->negate(PHP_INT_MIN);
var_dump($grid->rows[0][0]);
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        concat!(
            "[{\"rows\":[[0]],\"map\":{\"a\":{\"b\":1}},\"empty\":null},[[0]]]\n",
            "[{\"rows\":[[-2]],\"map\":{\"a\":{\"b\":-2}},\"empty\":[[-2]]},[[-2],[1]]]\n",
            "{\"rows\":[[8]],\"map\":{\"c\":{\"d\":5}},\"empty\":[[1,4]]}\n",
            "float(9.223372036854776E+18)\n",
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
