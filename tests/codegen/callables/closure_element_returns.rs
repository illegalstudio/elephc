//! Purpose:
//! Regression tests for closures and arrow functions that return an element read, a property,
//! a constant, an update or an operator result directly, without a declared return type.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every expected value is `php` output.
//! - The return type of a single `return <expr>;` body is inferred while lowering. An expression
//!   that inference did not know used to count as `int`, so `fn($r) => $r["b"]` returned `0` for
//!   a string and `1` for `1.5`, without any diagnostic.
//! - `$argc` seeds the values so constant propagation cannot fold the reads away.
//! - Each program must also end with a clean heap: the boxed result owns its payload.

use crate::support::*;

/// Runs a program under heap debug and asserts its output and a clean heap summary.
fn assert_clean(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, expected);
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap: {}",
        out.stderr
    );
}

/// Verifies element reads through every kind of array parameter keep the element's type.
#[test]
fn test_closure_returns_element_of_array_parameter() {
    assert_clean(
        r#"<?php
$h = ["b" => "B$argc", "f" => 1.5, "i" => 7, "l" => [["z" => "deep$argc"]]];
$typed = fn(array $r) => $r["b"];
$untyped = fn($r) => $r["f"];
$mixed = fn(mixed $r) => $r["i"];
$nullable = fn(?array $r) => $r["b"];
$nested = function ($r) { return $r["l"][0]["z"]; };
$whole = fn($r) => $r["l"];
var_dump($typed($h), $untyped($h), $mixed($h), $nullable($h), $nested($h), count($whole($h)));
var_dump(call_user_func($typed, $h));
"#,
        "string(2) \"B1\"\nfloat(1.5)\nint(7)\nstring(2) \"B1\"\nstring(5) \"deep1\"\nint(1)\nstring(2) \"B1\"\n",
    );
}

/// Verifies element reads of a variadic parameter, by position and by collected name.
#[test]
fn test_closure_returns_element_of_variadic() {
    assert_clean(
        r#"<?php
$second = fn(...$r) => $r[1];
$typed = fn(string ...$r) => $r[1];
$named = fn(...$r) => $r["b"];
var_dump($second(1, "two$argc"), $typed("x", "y$argc"), $named(a: 1, b: "Q$argc"));
"#,
        "string(4) \"two1\"\nstring(2) \"y1\"\nstring(2) \"Q1\"\n",
    );
}

/// Verifies element reads of captured arrays, by value and by reference, for each element type,
/// and that a parameter wins over an outer variable of the same name.
#[test]
fn test_closure_returns_element_of_capture() {
    assert_clean(
        r#"<?php
$strings = ["x$argc", "y"];
$floats = [1.5, 2.5];
$ints = [7, 8, 9];
$lists = [["p$argc"], ["q"]];
var_dump((fn() => $strings[0])(), (fn() => $floats[1])(), (fn() => $ints[1])(), (fn() => $lists[0])());
$ref = function () use (&$strings) { return $strings[1]; };
$strings[1] = "changed";
var_dump($ref());
$shadow = function ($ints) { return $ints[0]; };
var_dump($shadow(["shadow"]));
"#,
        "string(2) \"x1\"\nfloat(2.5)\nint(8)\narray(1) {\n  [0]=>\n  string(2) \"p1\"\n}\nstring(7) \"changed\"\nstring(6) \"shadow\"\n",
    );
}

/// Verifies string offsets, `ArrayAccess` objects, missing keys and `??` arms.
#[test]
fn test_closure_returns_offsets_and_missing_keys() {
    assert_clean(
        r#"<?php
class Box implements ArrayAccess {
    public function offsetGet(mixed $o): mixed { return "off" . $o; }
    public function offsetSet(mixed $o, mixed $v): void {}
    public function offsetExists(mixed $o): bool { return true; }
    public function offsetUnset(mixed $o): void {}
}
$s = "hey$argc";
$ints = [7, 8, 9];
$box = new Box;
var_dump((fn(string $r) => $r[1])($s), (fn() => $s[0])(), (fn() => $box["q"])());
var_dump(@(fn() => $ints[$argc + 8])(), (fn(array $r) => $r["zz"] ?? "def")($ints));
"#,
        "string(1) \"e\"\nstring(1) \"h\"\nstring(4) \"offq\"\nNULL\nstring(3) \"def\"\n",
    );
}

/// Verifies property reads through a receiver that is not a plain variable, elements of a
/// property, dynamic names, static properties and constants.
#[test]
fn test_closure_returns_properties_and_constants() {
    assert_clean(
        r#"<?php
const LABELS = ["k" => "label"];
const NAME = "name";
class Node {
    const MAP = ["k" => "const"];
    public static $title = "static";
    public static array $table = ["k" => 2.5];
    public string $text = "text";
    public array $bag = ["k" => "bag"];
    public ?Node $next = null;
    public function reader() { return fn() => $this->bag["k"]; }
}
$o = new Node;
$o->next = new Node;
$list = [$o];
$p = $argc > 0 ? "text" : "bag";
var_dump((fn() => $o->bag["k"])(), (fn() => $o->next->text)(), (fn() => $list[0]->text)());
var_dump((fn() => $o->$p)(), ($o->reader())(), (fn() => Node::$title)(), (fn() => Node::$table["k"])());
var_dump((fn() => Node::MAP["k"])(), (fn() => LABELS["k"])(), (fn() => NAME)());
"#,
        "string(3) \"bag\"\nstring(4) \"text\"\nstring(4) \"text\"\nstring(4) \"text\"\nstring(3) \"bag\"\nstring(6) \"static\"\nfloat(2.5)\nstring(5) \"const\"\nstring(5) \"label\"\nstring(4) \"name\"\n",
    );
}

/// Verifies updates, negation, assignment expressions and casts keep floats, strings and
/// integer overflow.
#[test]
fn test_closure_returns_updates_and_operators() {
    assert_clean(
        r#"<?php
$f = 0.5 + $argc;
$h = ["b" => "B$argc", "f" => $f];
var_dump((fn(float $x) => -$x)($f), (fn($x) => -$x)($f), (fn($r) => -$r["f"])($h));
var_dump((fn(float $x) => ++$x)($f), (fn(float $x) => $x++)($f), (fn(int $x) => $x++)($argc));
var_dump((fn(int $x) => ++$x)(PHP_INT_MAX), (fn(int $x) => -$x)(PHP_INT_MIN));
var_dump((fn($r) => $r["b"] .= "!")($h), (fn($x) => $x *= 2)($f), (fn($r) => (array) $r["b"])($h));
"#,
        "float(-1.5)\nfloat(-1.5)\nfloat(-1.5)\nfloat(2.5)\nfloat(1.5)\nint(1)\nfloat(9.223372036854776E+18)\nfloat(9.223372036854776E+18)\nstring(3) \"B1!\"\nfloat(3)\narray(1) {\n  [0]=>\n  string(2) \"B1\"\n}\n",
    );
}

/// Verifies an array literal built out of element reads keeps each element's type.
#[test]
fn test_closure_returns_literal_of_elements() {
    assert_clean(
        r#"<?php
$h = ["b" => "B$argc", "f" => 1.5, "l" => ["x", "y"]];
echo json_encode((fn($r) => [$r["b"], $r["f"]])($h));
echo json_encode((fn() => ["k" => $h["f"]])());
echo json_encode((fn($r) => [...$r["l"], $r["b"]])($h));
"#,
        "[\"B1\",1.5]{\"k\":1.5}[\"x\",\"y\",\"B1\"]",
    );
}

/// Verifies element-returning closures used as `array_map`, `array_filter`, `array_reduce` and
/// `usort` callbacks.
#[test]
fn test_element_returning_closures_as_callbacks() {
    assert_clean(
        r#"<?php
$rows = json_decode('[{"id":3,"name":"c"},{"id":1,"name":"a"}]', true);
$names = ["x$argc", "y"];
$rank = [1 => 2, 2 => 0, 3 => 1];
echo json_encode(array_map(fn($r) => $r["name"], $rows));
echo array_sum(array_map(fn($r) => $r["id"], $rows));
echo json_encode(array_map(fn($i) => $names[$i], [1, 0]));
echo json_encode(array_filter([1, 2, 3], fn($i) => $rank[$i]));
echo array_reduce([0, 1], fn($c, $i) => $names[$i], "");
$q = [1, 2, 3];
usort($q, fn($a, $b) => $rank[$a] - $rank[$b]);
echo json_encode($q);
"#,
        "[\"c\",\"a\"]4[\"y\",\"x1\"]{\"0\":1,\"2\":3}y[2,3,1]",
    );
}
