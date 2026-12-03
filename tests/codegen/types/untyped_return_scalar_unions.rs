//! Purpose:
//! End-to-end coverage for functions, methods and closures without a declared return type
//! whose `return` statements produce values of different types.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every expected value is verbatim `php` 8.5 stdout. PHP converts nothing at an unhinted
//!   `return`, so `return 1` beside `return "a"` must still yield `int(1)`.

use super::*;

/// Unhinted functions return `int`, `float` and `string` values as themselves: neither
/// `string` nor `float` absorbs the other returns of the same function.
#[test]
fn test_unhinted_function_returns_keep_each_scalar_type() {
    let out = compile_and_run(
        r#"<?php
function int_or_string($x) { if ($x) { return 1; } return "a"; }
function int_or_float($x) { if ($x) { return 1; } return 2.5; }
function float_or_string($x) { if ($x) { return 1.5; } return "b"; }
function three_scalars($x) {
    if ($x == 1) { return 7; }
    if ($x == 2) { return "seven"; }
    return 7.5;
}
var_dump(int_or_string(true), int_or_string(false));
var_dump(int_or_float(true), int_or_float(false));
var_dump(float_or_string(true), float_or_string(false));
var_dump(three_scalars(1), three_scalars(2), three_scalars(3));
echo int_or_string(true) + 1, " ", int_or_string(false) . "x", " ", gettype(int_or_string(true)), "\n";
var_dump([int_or_string(true), int_or_float(true)], int_or_string(true) === 1);
"#,
    );
    assert_eq!(
        out,
        r#"int(1)
string(1) "a"
int(1)
float(2.5)
float(1.5)
string(1) "b"
int(7)
string(5) "seven"
float(7.5)
2 ax integer
array(2) {
  [0]=>
  int(1)
  [1]=>
  int(1)
}
bool(true)
"#
    );
}

/// Instance and static methods without a return type keep each returned scalar's type.
#[test]
fn test_unhinted_method_returns_keep_each_scalar_type() {
    let out = compile_and_run(
        r#"<?php
class Box {
    public function pick($x) { if ($x) { return 1; } return "a"; }
    public static function make($x) { if ($x) { return 2; } return 2.5; }
}
$b = new Box();
var_dump($b->pick(true), $b->pick(false), Box::make(true), Box::make(false));
"#,
    );
    assert_eq!(
        out,
        r#"int(1)
string(1) "a"
int(2)
float(2.5)
"#
    );
}

/// Closures and arrow functions returning a ternary, a `match` or several `return`s of different
/// scalars (or a scalar beside an array) keep each value's type, including as an `array_map()`
/// callback.
#[test]
fn test_unhinted_closure_returns_keep_each_scalar_type() {
    let out = compile_and_run(
        r#"<?php
$arrow = fn($x) => $x ? 1 : "a";
$float = function ($x) { return $x ? 2 : 3.5; };
$match = fn($n) => match ($n) { 1 => 10, 2 => "two", default => 3.5 };
$early = function ($x) { if ($x) { return 4; } return "d"; };
$list = fn($x) => $x ? [1] : "s";
var_dump($arrow(true), $arrow(false), $float(true), $float(false));
var_dump($match(1), $match(2), $match(3), $early(true), $early(false));
var_dump($list(true), $list(false));
var_dump(array_map(fn($v) => $v > 1 ? "big" : $v, [1, 2]));
"#,
    );
    assert_eq!(
        out,
        r#"int(1)
string(1) "a"
int(2)
float(3.5)
int(10)
string(3) "two"
float(3.5)
int(4)
string(1) "d"
array(1) {
  [0]=>
  int(1)
}
string(1) "s"
array(2) {
  [0]=>
  int(1)
  [1]=>
  string(3) "big"
}
"#
    );
}

/// Recursive unhinted functions: a tail self-call adds no type of its own, and a base case of
/// a different scalar than the other returns keeps its own type.
#[test]
fn test_unhinted_recursive_returns_keep_each_scalar_type() {
    let out = compile_and_run(
        r#"<?php
function countdown($n) { if ($n <= 0) { return "done"; } return countdown($n - 1); }
function halve($n) { if ($n <= 0) { return 0.5; } return halve($n - 1) * 2; }
function bang($n) { if ($n <= 0) { return "s"; } return bang($n - 1) . "!"; }
function fact($n) { if ($n <= 1) { return 1; } return $n * fact($n - 1); }
function label($n) { if ($n <= 0) { return "zero"; } if ($n == 1) { return 1; } return label($n - 1); }
var_dump(countdown(3), halve(3), bang(2), fact(5), label(0), label(1), label(3));
"#,
    );
    assert_eq!(
        out,
        r#"string(4) "done"
float(4)
string(3) "s!!"
int(120)
string(4) "zero"
int(1)
int(1)
"#
    );
}

/// A scalar returned beside an array or an object is no longer converted to that scalar's type.
#[test]
fn test_unhinted_scalar_and_container_returns_keep_each_type() {
    let out = compile_and_run(
        r#"<?php
class Point { public $x = 3; }
function string_or_array($x) { if ($x) { return "s"; } return [1, 2]; }
function float_or_object($x) { if ($x) { return 1.5; } return new Point(); }
var_dump(string_or_array(true), string_or_array(false));
var_dump(float_or_object(true), float_or_object(false));
"#,
    );
    assert_eq!(
        out,
        r#"string(1) "s"
array(2) {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
float(1.5)
object(Point)#1 (1) {
  ["x"]=>
  int(3)
}
"#
    );
}
