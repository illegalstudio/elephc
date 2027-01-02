//! Purpose:
//! End-to-end tests for by-reference array builtins whose other arguments replace the array.
//!
//! Called from:
//! - `cargo test --test codegen_tests_data` through Rust's test harness.
//!
//! Key details:
//! - PHP binds the array as a reference and reads it once every argument ran. Loading it first
//!   used released storage: `ksort()` printed garbage and `array_push()` crashed.
//! - Every expected output is that of PHP 8.5.

use crate::support::*;

/// Runs `source` under heap debugging and requires `expected` and a balanced heap.
fn assert_balanced(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
    assert_eq!(out.stdout, expected);
}

/// Verifies an argument that replaces the array is seen by the builtin, for local, captured,
/// declared, property and static property arrays.
#[test]
fn array_builtins_read_the_array_after_every_argument_ran() {
    assert_balanced(
        r###"<?php
class Gone { public function __construct(public int $id) {} public function __destruct() { echo "-", $this->id; } }
class Box { public static array $all = [3, 1]; public array $list = [3, 1, 2]; static function s(): int { self::$all = [8, 7]; return 2; } function f(int $v): int { $this->list = [4, 1]; return $v; } function go(): void { array_push($this->list, $this->f(5)); echo json_encode($this->list); array_unshift($this->list, $this->f(6)); echo json_encode($this->list); ksort($this->list, $this->f(0)); echo json_encode($this->list); array_push(self::$all, self::s()); echo json_encode(self::$all), "\n"; } }
function declared(array $p): void { array_push($p, (function () use (&$p) { $p = [6]; return 7; })()); echo json_encode($p), "\n"; }
function go(int $n): void {
    $e = ["y" => 1, "x" => $n]; ksort($e, (function () use (&$e) { $e = ["d" => 1, "c" => 2]; return SORT_STRING; })()); echo json_encode($e);
    $d = ["y" => 1, "x" => $n]; krsort(array: $d, flags: (function () use (&$d) { $d = ["c" => 1, "d" => 2]; return SORT_STRING; })()); echo json_encode($d);
    $f = [3, 1, $n + 1]; array_push($f, (function () use (&$f) { $f = [4, 1]; return 9; })()); echo json_encode($f);
    $g = [3, 1, $n + 1]; array_unshift($g, (function () use (&$g) { $g = [4, 1]; return 9; })()); echo json_encode($g);
    $h = [3, 1, $n + 1]; array_splice($h, (function () use (&$h) { $h = [4, 1, 7]; return 1; })(), 1); echo json_encode($h);
    $i = [3, 1, $n + 1]; $r = array_splice($i, (function () use (&$i) { $i = [4, 1, 7]; return 1; })(), 1, [(string) $n, 9]); echo json_encode($r), json_encode($i), count($r), $r[0], "\n";
    for ($k = 0; $k < 3; $k++) { $o = [$k]; array_push($o, strlen("bb" . $k)); array_unshift($o, strlen("c" . $k)); echo json_encode($o); }
    $l = [new Gone($n), new Gone(2), new Gone(3)]; array_splice($l, intdiv($n, 1), 1, [new Gone(4)]); echo "spliced", count($l), "\n";
}
go($argc); declared([3, 1]); (new Box)->go();
"###,
        r###"{"c":2,"d":1}{"d":2,"c":1}[4,1,9][9,4,1][4,7][1][4,"1",9,7]11
[2,0,3][2,1,3][2,2,3]-2spliced3
-1-4-3[6,7]
[4,1,5][6,4,1][4,1][8,7,2]
"###,
    );
}

/// Verifies arguments written before the array run first, and that a property receiver keeps the
/// object it selected while the value of its list is read last.
#[test]
fn array_builtins_evaluate_their_arguments_in_source_order() {
    assert_balanced(
        r###"<?php
class Inner { public array $items; function __construct(array $items) { $this->items = $items; } }
class Outer { public Inner $inner; function __construct(Inner $inner) { $this->inner = $inner; } }
function order(): void {
    $a = [1, 2, 3, 4]; $n = 0;
    array_splice(offset: (function () use (&$a, &$n) { $n = 1; $a = [9, 8, 7]; return 0; })(), array: $a, length: (function () use (&$a, &$n) { echo "n=$n "; $a[] = 6; return 1; })());
    echo json_encode($a); $i = 1; $b = [5, 6, 7];
    array_splice(offset: $i++, array: $b, length: (function () use (&$i) { echo " i=$i "; return 1; })()); echo json_encode($b), "\n";
}
function objects(): void {
    $obj = new Inner([3, 1, 2]); $old = $obj;
    array_push($obj->items, (function () use (&$obj) { $obj = new Inner([4, 1]); return 5; })()); echo json_encode([$old->items, $obj->items]);
    $outer = new Outer(new Inner([3, 1, 2])); $first = $outer->inner;
    array_push($outer->inner->items, (function () use ($outer) { $outer->inner->items = [1, 4]; return 5; })()); echo json_encode($outer->inner->items);
    array_unshift($outer->inner->items, (function () use ($outer) { $outer->inner = new Inner([8, 7]); return 6; })()); echo json_encode([$first->items, $outer->inner->items]), "\n";
}
order(); objects();
"###,
        r###"n=1 [8,7,6] i=2 [5,7]
[[3,1,2,5],[4,1]][1,4,5][[6,1,4,5],[8,7]]
"###,
    );
}

/// Verifies a call or `__clone()` nested in `print`, `clone`, a nullsafe property read,
/// `instanceof` or `match` still runs before the array is read.
#[test]
fn array_builtins_see_a_replacement_nested_in_any_expression() {
    assert_balanced(
        r###"<?php
class Hook { public int $n = 1; public function __clone() { global $a; $a = [9, 8, 7]; } }
function replacer(): int { global $a; $a = [9, 8]; return 0; }
function dep(int $i): array { return [3 + $i, 1]; }
$a = dep($argc); echo array_push($a, print(replacer())), json_encode($a), "\n";
$a = dep($argc); $o = new Hook; array_push($a, (clone $o)->n); echo json_encode($a), "\n";
$a = dep($argc); array_unshift($a, (clone $o)?->n); echo json_encode($a), "\n";
$a = dep($argc); array_push($a, (int)((clone $o) instanceof Hook)); echo json_encode($a), "\n";
$a = dep($argc); array_unshift($a, match (true) { replacer() === 0 => 1, default => 0 }); echo json_encode($a), "\n";
$a = dep($argc); array_splice($a, print(replacer()), 1); echo json_encode($a), "\n";
$a = dep($argc); $i = 0; array_push($a, $i++); echo json_encode($a), $i, "\n";
"###,
        r###"03[9,8,1]
[9,8,7,1]
[1,9,8,7]
[9,8,7,1]
[1,9,8]
0[9]
[4,1,0]1
"###,
    );
}

/// Verifies the same through `(clone $o)->$name`. Heap balance is not asserted: reading a property
/// through a variable name leaks its boxed value with or without a builtin call.
#[test]
fn array_builtins_see_a_replacement_under_a_dynamic_property_read() {
    let out = compile_and_run(
        r###"<?php
class Hook { public int $n = 1; public function __clone() { global $a; $a = [9, 8, 7]; } }
$a = [3, 1]; $o = new Hook; $p = "n"; array_push($a, (clone $o)->$p); echo json_encode($a), "\n";
"###,
    );
    assert_eq!(out, "[9,8,7,1]\n");
}
