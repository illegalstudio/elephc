//! Purpose:
//! Verifies the type of an array element returned directly by an arrow function or closure.
//!
//! Called from:
//! - The runtime GC codegen integration suite.
//!
//! Key details:
//! - Every program asserts a clean heap summary along with PHP's output.
//! - The return type of an undeclared single-`return` closure is derived again during lowering,
//!   which answered `int` for every element read: floats were truncated and strings became 0.

use crate::support::*;

/// Asserts the output of a program and that it releases every heap block.
fn assert_clean(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, expected, "wrong output for: {source}");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "leaked for: {source}\n{}",
        out.stderr
    );
}

/// Scalar elements keep their type, and a missing float or bool is `null`.
#[test]
fn test_closure_returns_scalar_elements() {
    assert_clean(
        r#"<?php
function go(int $n) {
    $f = [1.5, 2.5]; $b = [true, false]; $i = [4, 5]; $s = ["a", "bc"]; $text = "xyz"; $h = ["x" => 1, "y" => "t"];
    $float = fn($k) => $f[$k]; var_dump($float(1), @$float($n));
    $bool = fn($k) => $b[$k]; var_dump($bool(0), @$bool($n));
    $int = fn($k) => $i[$k]; var_dump($int(1) + 1);
    $string = function (int $k) use ($s) { return $s[$k]; }; var_dump($string(1));
    $char = fn($k) => $text[$k]; var_dump($char(1));
    $mixed = fn($k) => $h[$k]; var_dump($mixed("x"), $mixed("y"));
    $either = fn($k) => $k > 0 ? $f[0] : "none"; var_dump($either(1), $either(0));
}
go($argc + 6);
$p = [1.5, 2.5]; $names = ["a", "b"];
echo json_encode(array_map(fn($k) => $p[$k], [0, 1])), json_encode(array_map(fn($k) => [$p[$k], $names[$k]], [1, 0])), "\n";
"#,
        "float(2.5)\nNULL\nbool(true)\nNULL\nint(6)\nstring(2) \"bc\"\nstring(1) \"y\"\n\
         int(1)\nstring(1) \"t\"\nfloat(1.5)\nstring(4) \"none\"\n[1.5,2.5][[2.5,\"b\"],[1.5,\"a\"]]\n",
    );
}

/// Array and object elements are returned whole, and nested reads and property reads follow them.
#[test]
fn test_closure_returns_container_elements() {
    assert_clean(
        r#"<?php
class Item { public $w = 1.5; public string $name = "p"; public $v = [2.5]; function reader() { return fn($k) => $this->v[$k]; } }
function go(int $n) {
    $rows = [[1, 2], [3]]; $deep = [["n" => "z", "v" => 1.5]]; $items = [new Item, new Item];
    $row = fn($k) => $rows[$k]; $copy = $row(0); $copy[] = 5; echo json_encode([$copy, $rows, @$row($n)]);
    $name = fn($k) => $deep[$k]["n"]; $value = fn($k) => $deep[$k]["v"]; echo json_encode([$name(0), $value(0)]);
    $item = fn($k) => $items[$k]; $width = fn($k) => $items[$k]->w; $label = fn($k) => $items[$k]->name;
    var_dump($item(1)->w, $width(0), $label(1), @$item($n), $items[0]->reader()(0));
    $list = new ArrayObject([1.5, "s"]); $entry = fn($k) => $list[$k]; var_dump($entry(0), $entry(1));
}
go($argc + 6);
"#,
        "[[1,2,5],[[1,2],[3]],null][\"z\",1.5]float(1.5)\nfloat(1.5)\nstring(1) \"p\"\nNULL\nfloat(2.5)\n\
         float(1.5)\nstring(1) \"s\"\n",
    );
}
