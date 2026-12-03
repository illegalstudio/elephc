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
//! - The boxed result must still reach typed sinks, builtins and vtable slots shared with an
//!   override, which is what the later fixtures cover.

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

/// An override whose returns differ from its parent's is read correctly through the parent type:
/// both members of a vtable slot keep one representation (a child returning `1` and `"c"`
/// beside a parent returning `"p"`, and float/int children of an abstract parent).
#[test]
fn test_unhinted_override_returns_share_one_slot_representation() {
    let out = compile_and_run(
        r#"<?php
class Pa { public function m($x) { return "p"; } }
class Ch extends Pa { public function m($x) { if ($x) { return 1; } return "c"; } }
function use_it(Pa $p, $x) { return $p->m($x); }
echo use_it(new Ch(), 1), " ", use_it(new Ch(), 0), " ", use_it(new Pa(), 1), "\n";
foreach ([new Pa(), new Ch()] as $o) { echo $o->m(1), "\n"; }
class Qa { public function m($x) { if ($x) { return 1; } return "q"; } }
class Qb extends Qa { public function m($x) { return "b"; } }
function use_q(Qa $q, $x) { return $q->m($x); }
echo use_q(new Qb(), 1), " ", use_q(new Qa(), 1), " ", use_q(new Qa(), 0), "\n";
abstract class Sh { abstract public function area($k); }
class Sq extends Sh { public function area($k) { return 2.5; } }
class Ci extends Sh { public function area($k) { if ($k) { return 3; } return 1.5; } }
foreach ([new Sq(), new Ci()] as $s) { echo $s->area(1), " ", $s->area(0), "\n"; }
"#,
    );
    assert_eq!(
        out,
        r#"1 c p
p
1
b 1 q
2.5 2.5
3 1.5
"#
    );
}

/// A recursive call reaching `return` through a local or a ternary does not widen a `string`
/// function, so its result still fits a typed `string` property.
#[test]
fn test_unhinted_recursive_return_via_local_or_ternary_feeds_string_property() {
    let out = compile_and_run(
        r#"<?php
function via_local($n) { if ($n <= 0) { return "x"; } $r = via_local($n - 1); return $r; }
function via_ternary($n) { if ($n <= 0) { return "y"; } return ($n > 5 ? via_ternary($n - 1) : via_ternary($n - 2)); }
class Holder { public string $p = ""; public string $q = ""; }
$o = new Holder();
$o->p = via_local(2);
$o->q = via_ternary(2);
var_dump($o->p, $o->q, strtoupper(via_local(3)));
"#,
    );
    assert_eq!(
        out,
        r#"string(1) "x"
string(1) "y"
string(1) "X"
"#
    );
}

/// `number_format()` converts a boxed `int|float` (or `int|string`) result to its `float`
/// parameter, from a function or an arrow function.
#[test]
fn test_number_format_accepts_unhinted_mixed_scalar_return() {
    let out = compile_and_run(
        r#"<?php
function int_or_float($x) { if ($x) { return 1; } return 2.5; }
function int_or_string($x) { if ($x) { return 1; } return "abc"; }
$arrow = fn(int $x) => $x > 1 ? $x : 1.5;
echo number_format(int_or_float(false), 2), " ", number_format(int_or_float(true), 1), "\n";
echo number_format(int_or_string(true)), " ", number_format($arrow(3), 2), " ", number_format($arrow(0), 2), "\n";
"#,
    );
    assert_eq!(
        out,
        r#"2.50 1.0
1 3.00 1.50
"#
    );
}

/// An unhinted function returning an `int` or a `string` feeds `string`/`?string` properties,
/// promoted parameters and declared returns, converted as PHP's coercive mode does.
#[test]
fn test_unhinted_mixed_scalar_return_feeds_string_typed_sinks() {
    let out = compile_and_run(
        r#"<?php
function int_or_string($x) { if ($x) { return 1; } return "abc"; }
class Props { public string $p = ""; public ?string $q = null; }
class Promoted { public function __construct(public string $p) {} }
class Returns { public function m($x): string { return int_or_string($x); } }
function ret_string($x): string { return int_or_string($x); }
function ret_nullable($x): ?string { return int_or_string($x); }
$closure = function ($x): string { return int_or_string($x); };
$o = new Props();
$o->p = int_or_string(0);
$o->q = int_or_string(1);
var_dump($o->p, $o->q, (new Promoted(int_or_string(1)))->p);
var_dump((new Returns())->m(1), ret_string(1), ret_nullable(0), $closure(1), $closure(0));
"#,
    );
    assert_eq!(
        out,
        r#"string(3) "abc"
string(1) "1"
string(1) "1"
string(1) "1"
string(1) "1"
string(3) "abc"
string(1) "1"
string(3) "abc"
"#
    );
}
