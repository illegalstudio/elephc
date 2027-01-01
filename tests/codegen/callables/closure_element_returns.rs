//! Purpose:
//! Integration tests for a closure without a declared return type whose body is
//! `return $x[...];`. EIR re-derives that closure's return type, and an element read took the
//! syntactic `Int` default there, so a string element came back as `0` and a float truncated.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Fixtures run under `--heap-debug` and must report a clean leak summary, because the returned
//!   element crosses the closure boundary as an owned or boxed value. The `ArrayAccess` one is
//!   the exception, for the reason it documents.
//! - Expected values are real `php` output for the same fixtures.

use crate::support::*;

/// Runs `source` under heap debugging and asserts its stdout and a clean leak summary.
fn assert_clean_output(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, expected);
    assert!(
        out.stderr.contains("leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// The reported shapes: `array`, `mixed` and untyped parameters keep the element's own type.
#[test]
fn test_closure_returning_a_parameter_element_keeps_its_type() {
    assert_clean_output(
        r#"<?php
$a = function (array $r) { return $r["b"]; };
$b = fn(array $r) => $r[0];
$c = fn(mixed $r) => $r["b"];
$e = fn($r) => $r["b"];
echo json_encode($a(["b" => "B"])), json_encode($b(["B"])), json_encode($c(["b" => 1.5])), json_encode($e(["b" => "Q"])), "\n";
var_dump($b([7]), $b([true]), $b([null]), $b([[1, "z"]]));
"#,
        "\"B\"\"B\"1.5\"Q\"\nint(7)\nbool(true)\nNULL\narray(2) {\n  [0]=>\n  int(1)\n  [1]=>\n  string(1) \"z\"\n}\n",
    );
}

/// A variadic collector is read by string key, by position, and with a declared element type.
#[test]
fn test_closure_returning_a_variadic_element_keeps_its_type() {
    assert_clean_output(
        r#"<?php
$named = fn(...$r) => $r["b"];
$second = fn(...$r) => $r[1];
$strings = fn(string ...$r) => $r[0];
$ints = fn(int ...$r) => $r[0];
var_dump($named(b: "vv"), $second(1, "two"), $second(1, 2.5), $strings("s"), $ints(7));
"#,
        "string(2) \"vv\"\nstring(3) \"two\"\nfloat(2.5)\nstring(1) \"s\"\nint(7)\n",
    );
}

/// Captured containers with a concrete element type, by value, through `use`, and by reference.
///
/// A missing key still reads as `null`, so an `int` element cannot be returned as a plain int.
#[test]
fn test_closure_returning_a_captured_element_keeps_its_type() {
    assert_clean_output(
        r#"<?php
$strs = ["x", "y" . $argc]; $ints = [10, 20]; $floats = [1.5, 2.5]; $bools = [true, false];
$map = ["a" => "A", "b" => 2]; $names = ["a" => "A", "b" => "B" . $argc]; $lists = [[1, 2], [3, 4]];
$s = fn($i) => $strs[$i]; $n = fn($i) => $ints[$i]; $f = fn($i) => $floats[$i]; $b = fn($i) => $bools[$i];
$m = fn(string $k) => $map[$k]; $l = fn($i) => $lists[$i];
$u = function (string $k) use ($names) { return $names[$k]; };
$r = function (string $k) use (&$names) { return $names[$k]; };
$names["c"] = "late";
var_dump($s(1), $n(1), $f(0), $b(0), $b(1), $m("a"), $m("b"), $u("b"), $r("c"));
var_dump(@$s(9), @$n(9), @$u("c"));
$copy = $l(0); $copy[] = 9;
echo $n(0) + 5, "|", strlen($s(1)), "|", json_encode($copy), json_encode($lists), "\n";
"#,
        "string(2) \"y1\"\nint(20)\nfloat(1.5)\nbool(true)\nbool(false)\nstring(1) \"A\"\nint(2)\nstring(2) \"B1\"\nstring(4) \"late\"\nNULL\nNULL\nNULL\n15|2|[1,2,9][[1,2],[3,4]]\n",
    );
}

/// Nested reads and string offsets, including an offset into a string element.
#[test]
fn test_closure_returning_a_nested_element_or_string_offset_keeps_its_type() {
    assert_clean_output(
        r#"<?php
$deep = ["a" => ["b" => "c" . $argc]]; $word = "word" . $argc;
$n = fn(array $r) => $r["x"]["y"];
$n3 = fn($r) => $r[0][1][0];
$cap = fn() => $deep["a"]["b"];
$at = fn(string $s) => $s[1];
$last = fn(string $s) => $s[-1];
$mixed = fn(mixed $s) => $s[0];
$inner = fn(array $r) => $r["n"][0];
$capAt = fn(int $i) => $word[$i];
var_dump($n(["x" => ["y" => "deep"]]), $n(["x" => ["y" => 2.5]]), $n3([[1, ["k"]]]), $cap());
var_dump($at("abc"), $last("abc"), $mixed("hey"), $mixed(["arr"]), $inner(["n" => "name"]), $capAt(1));
"#,
        "string(4) \"deep\"\nfloat(2.5)\nstring(1) \"k\"\nstring(2) \"c1\"\nstring(1) \"b\"\nstring(1) \"c\"\nstring(1) \"h\"\nstring(3) \"arr\"\nstring(1) \"n\"\nstring(1) \"o\"\n",
    );
}

/// Property, `$this`, static property, constant and call receivers.
#[test]
fn test_closure_returning_an_element_of_a_member_or_call_keeps_its_type() {
    assert_clean_output(
        r#"<?php
class Bag {
    public array $d = ["k" => "prop"];
    public static array $st = ["k" => "stat"];
    const C = ["k" => "const"];
    public function arr(): array { return ["m" => "meth"]; }
    public function own() { return fn(string $k) => $this->d[$k]; }
}
function make(): array { return ["f" => "func"]; }
$bag = new Bag();
$own = $bag->own();
$prop = fn(Bag $b) => $b->d["k"];
$static = fn() => Bag::$st["k"];
$const = fn() => Bag::C["k"];
$call = fn() => make()["f"];
$method = fn() => $bag->arr()["m"];
var_dump($own("k"), $prop($bag), $static(), $const(), $call(), $method());
"#,
        "string(4) \"prop\"\nstring(4) \"prop\"\nstring(4) \"stat\"\nstring(5) \"const\"\nstring(4) \"func\"\nstring(4) \"meth\"\n",
    );
}

/// An `ArrayAccess` receiver returns what its `offsetGet()` declares.
///
/// Only stdout is asserted: reading `$bag["i"]` leaks the boxed offset outside closures too.
#[test]
fn test_closure_returning_an_array_access_object_element_keeps_its_type() {
    let out = compile_and_run(
        r#"<?php
class Bag implements ArrayAccess {
    public function offsetExists(mixed $o): bool { return true; }
    public function offsetGet(mixed $o): string { return "off-" . $o; }
    public function offsetSet(mixed $o, mixed $v): void {}
    public function offsetUnset(mixed $o): void {}
}
$off = fn(Bag $b) => $b["i"];
var_dump($off(new Bag()));
"#,
    );
    assert_eq!(out, "string(5) \"off-i\"\n");
}

/// A receiver whose static type is only a syntactic guess is read as a boxed value.
///
/// `(array) $r` is guessed `array<int>`, and trusting that returned the string's address.
#[test]
fn test_closure_returning_an_element_of_a_cast_union_or_literal_keeps_its_type() {
    assert_clean_output(
        r#"<?php
$cast = fn($r) => ((array) $r)[0];
$quiet = fn($r) => (@(array) $r)[0];
$typed = fn(string $r) => ((array) $r)[0];
$union = fn(array $r) => ($r + ["z" => "dz"])["z"];
$literal = fn(int $i) => ["l0", "l1"][$i];
$pick = fn(array $a, array $b, bool $k) => ($k ? $a : $b)["x"];
var_dump($cast("casted"), $quiet("quiet"), $typed("typed"), $union(["x" => 1]), $union(["z" => 2.5]));
var_dump($literal(1), $pick(["x" => "L"], ["x" => 2.5], true), $pick(["x" => "L"], ["x" => 2.5], false));
"#,
        "string(6) \"casted\"\nstring(5) \"quiet\"\nstring(5) \"typed\"\nstring(2) \"dz\"\nfloat(2.5)\nstring(2) \"l1\"\nstring(1) \"L\"\nfloat(2.5)\n",
    );
}

/// Element reads inside a returned merge or array literal, and closures used as callbacks.
#[test]
fn test_closure_element_return_inside_merges_literals_and_callbacks() {
    assert_clean_output(
        r#"<?php
$ints = [10, 20, 30]; $strs = ["x", "y" . $argc]; $flags = [true, false]; $order = [-1, 1];
$dflt = fn(array $r) => $r["x"] ?? "dflt";
$tern = fn(array $r, bool $z) => $z ? $r["x"] : 5;
$pair = fn(array $r) => [$r["x"], $r["y"]];
var_dump($dflt(["x" => "set"]), $dflt([]), $tern(["x" => "set"], true), $tern([], false));
echo json_encode($pair(["x" => "ex", "y" => 2.5])), "\n";
echo json_encode(array_map(fn(int $i) => $ints[$i], [2, 0])), json_encode(array_map(fn(int $i) => $strs[$i], [1, 0])), "\n";
echo json_encode(array_filter([0, 1], fn(int $i) => $flags[$i])), array_sum(array_map(fn(int $i) => $ints[$i], [1, 2])), "\n";
$z = [3, 1, 2];
usort($z, fn($a, $b) => $order[$a > $b ? 1 : 0]);
echo json_encode($z), call_user_func(fn($r) => $r[0], ["cuf"]), "\n";
"#,
        "string(3) \"set\"\nstring(4) \"dflt\"\nstring(3) \"set\"\nint(5)\n[\"ex\",2.5]\n[30,10][\"y1\",\"x\"]\n[0]50\n[1,2,3]cuf\n",
    );
}
