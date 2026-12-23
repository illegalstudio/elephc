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

/// Unhinted functions return `int`, `float` and `string` values as themselves: `string` does
/// not absorb the other returns of the same function.
#[test]
fn test_unhinted_function_returns_keep_each_scalar_type() {
    let out = compile_and_run(
        r#"<?php
function int_or_string($x) { if ($x) { return 1; } return "a"; }
function float_or_string($x) { if ($x) { return 1.5; } return "b"; }
function bool_or_string($x) { if ($x) { return true; } return "c"; }
function three_scalars($x) {
    if ($x == 1) { return 7; }
    if ($x == 2) { return "seven"; }
    return 7.5;
}
var_dump(int_or_string(true), int_or_string(false));
var_dump(float_or_string(true), float_or_string(false));
var_dump(bool_or_string(true), bool_or_string(false));
var_dump(three_scalars(1), three_scalars(2), three_scalars(3));
echo int_or_string(true) + 1, " ", int_or_string(false) . "x", " ", gettype(int_or_string(true)), "\n";
var_dump([int_or_string(true), float_or_string(true)], int_or_string(true) === 1);
"#,
    );
    assert_eq!(
        out,
        r#"int(1)
string(1) "a"
float(1.5)
string(1) "b"
bool(true)
string(1) "c"
int(7)
string(5) "seven"
float(7.5)
2 ax integer
array(2) {
  [0]=>
  int(1)
  [1]=>
  float(1.5)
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
    public static function make($x) { if ($x) { return 2.5; } return "m"; }
}
$b = new Box();
var_dump($b->pick(true), $b->pick(false), Box::make(true), Box::make(false));
"#,
    );
    assert_eq!(
        out,
        r#"int(1)
string(1) "a"
float(2.5)
string(1) "m"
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
$float = function ($x) { return $x ? 2.5 : "c"; };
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
float(2.5)
string(1) "c"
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

/// An `int` beside a `float` keeps the coercing `float` fold: the value stays numerically equal,
/// and the result is returned in a float register instead of a boxed cell, so a hot numeric
/// helper does not allocate on every call.
#[test]
fn test_unhinted_int_or_float_return_stays_unboxed_float() {
    let source = r#"<?php
function myclamp(float $x) { if ($x > 1000.0) { return 1000; } return $x * 0.5; }
$t = 0.0;
for ($i = 0; $i < 3000; $i++) { $t += myclamp($i * 1.0); }
echo $t, " ", myclamp(5000.0) + 1, "\n";
"#;
    assert_eq!(compile_and_run(source), "2249250 1001\n");
    let dir = make_cli_test_dir("elephc_untyped_int_float_return");
    let (user_asm, _runtime_asm, _libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    let _ = std::fs::remove_dir_all(&dir);
    let start = user_asm.find("fn_myclamp:").expect("myclamp body label");
    let end = user_asm[start..].find("fn_myclamp_epilogue:").expect("myclamp epilogue label");
    let body = &user_asm[start..start + end];
    assert!(!body.contains("__rt_mixed_from_value"), "int/float return was boxed:\n{body}");
}

/// Conditionally included variants of one unhinted function whose inferred returns differ
/// (`"b"` beside `1` or `"a"`) share the joined return type instead of failing to compile.
#[test]
fn test_unhinted_function_variants_join_their_inferred_returns() {
    let out = compile_and_run_files(
        &[
            (
                "main.php",
                r#"<?php
$pick = count($argv) > 5 ? 1 : 0;
if ($pick) { include 'left.php'; } else { include 'right.php'; }
var_dump(pick(true), pick(false));
"#,
            ),
            ("left.php", r#"<?php function pick($x) { return "b"; }"#),
            ("right.php", r#"<?php function pick($x) { if ($x) { return 1; } return "a"; }"#),
        ],
        "main.php",
    );
    assert_eq!(out, "int(1)\nstring(1) \"a\"\n");
}

/// A variant whose inferred return is refreshed after the join (`pack()` later collects other
/// types, so `g()` and then the left `pick()` are walked again) keeps the return type it shares
/// with its sibling. Callers of `pick()` read that shared type.
#[test]
fn test_unhinted_function_variants_stay_joined_after_a_return_refresh() {
    let out = compile_and_run_files(
        &[
            (
                "main.php",
                r#"<?php
function pack2(...$v) { return $v; }
function g($n) { return pack2($n); }
if (count($argv) > 5) { include 'right.php'; } else { include 'left.php'; }
function show($n) { return pick($n); }
echo json_encode(show(3)), json_encode(pick(4));
echo json_encode(pack2("a", 1.5, [2]));
echo json_encode(show(5)), json_encode(pick(6));
"#,
            ),
            ("left.php", r#"<?php function pick($n) { return g($n); }"#),
            ("right.php", r#"<?php function pick($n) { return "r" . $n; }"#),
        ],
        "main.php",
    );
    assert_eq!(out, "[3][4][\"a\",1.5,[2]][5][6]");
}

/// `array_search()`, `array_unique()`, `array_flip()`, `array_fill_keys()` and `array_combine()`
/// accept a list built from an unhinted `int|string|bool` function: its elements are boxed, and
/// each builtin compares or keys them by value, as PHP does.
#[test]
fn test_array_builtins_accept_list_of_unhinted_mixed_scalar_returns() {
    let out = compile_and_run(
        r#"<?php
function f($x) { if ($x == 1) { return 1; } if ($x == 7) { return true; } return "s$x"; }
$a = [f(0), f(1), f(2), f(0), f(7)];
var_dump(array_search("s2", $a), array_search(1, $a), array_search("1", $a, true), array_search("zz", $a), array_search(true, $a, true));
var_dump(array_unique($a), array_flip([f(0), f(1), f(2)]), array_fill_keys($a, 0));
var_dump(array_combine([f(1), f(2), f(7)], [10, 20, 30]));
"#,
    );
    assert_eq!(
        out,
        r#"int(2)
int(1)
bool(false)
int(4)
int(4)
array(3) {
  [0]=>
  string(2) "s0"
  [1]=>
  int(1)
  [2]=>
  string(2) "s2"
}
array(3) {
  ["s0"]=>
  int(0)
  [1]=>
  int(1)
  ["s2"]=>
  int(2)
}
array(3) {
  ["s0"]=>
  int(0)
  [1]=>
  int(0)
  ["s2"]=>
  int(0)
}
array(2) {
  [1]=>
  int(30)
  ["s2"]=>
  int(20)
}
"#
    );
}

/// A recursive call whose result is discarded (`walk($n - 1);`) reaches no `return`, so it does
/// not make the function fall back to the coercing fold: `walk(1)` is still `int(1)`.
#[test]
fn test_discarded_recursive_call_keeps_each_scalar_return() {
    let out = compile_and_run(
        r#"<?php
function walk($n) { if ($n > 0) { walk($n - 1); } if ($n % 2) { return 1; } return "even"; }
function fact($n) { return $n <= 1 ? 1 : $n * fact($n - 1); }
function outer($x) { $f = fact(3); if ($x) { return $f; } return "none"; }
var_dump(walk(1), walk(2), outer(true), outer(false));
"#,
    );
    assert_eq!(out, "int(1)\nstring(4) \"even\"\nint(6)\nstring(4) \"none\"\n");
}

/// A discarded recursive call whose argument is another user call (`r(w($n - 1));`, or an
/// array of one) is still discarded: the eager argument pass checks `w` first, and that check
/// must not disarm the statement's own call. Expected output copied from `php` 8.5.
#[test]
fn test_discarded_recursive_call_wrapping_a_user_call_keeps_each_scalar_return() {
    let out = compile_and_run(
        r#"<?php
function w($n) { return $n; }
function r($n) { if ($n <= 0) { return 1; } r(w($n - 1)); return "s"; }
var_dump(r(0), r(2));
function r4($n, $a = []) { if ($n <= 0) { return 1; } r4($n - 1, [w(1)]); return "s"; }
var_dump(r4(0), r4(2));
"#,
    );
    assert_eq!(out, "int(1)\nstring(1) \"s\"\nint(1)\nstring(1) \"s\"\n");
}

/// `array_combine()` over boxed keys (from an unhinted `int|string` function) throws PHP's
/// `ValueError` on a length mismatch before `__rt_array_fill_keys_mixed` reads any value, with
/// scalar and object values, and the throw releases both owned operands (heap debug, three
/// rounds). Expected output copied from `php` 8.5.
#[test]
fn test_array_combine_with_boxed_keys_rejects_mismatched_lengths_heap_clean() {
    let out = crate::support::compile_and_run_with_heap_debug(
        r#"<?php
class P { public function __construct(public int $n) {} }
function f($x) { if ($x > 1) { return "s$x"; } return $x; }
for ($round = 0; $round < 3; $round++) {
    try { var_dump(array_combine([f(1), f(2), f(3)], [10, 20])); } catch (ValueError $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
    try { var_dump(array_combine([f(1)], [10, 20, 30])); } catch (ValueError $e) { echo $e->getMessage(), "\n"; }
    try { var_dump(array_combine([f(1), f(2)], [new P(1)])); } catch (ValueError $e) { echo $e->getMessage(), "\n"; }
}
$ok = array_combine([f(1), f(2)], [new P(5), new P(6)]);
echo count($ok), " ", $ok["s2"]->n, "\n";
var_dump(array_combine([f(1), f(2)], [5, 6]));
"#,
    );
    assert_eq!(out.stdout, r#"ValueError: array_combine(): Argument #1 ($keys) and argument #2 ($values) must have the same number of elements
array_combine(): Argument #1 ($keys) and argument #2 ($values) must have the same number of elements
array_combine(): Argument #1 ($keys) and argument #2 ($values) must have the same number of elements
ValueError: array_combine(): Argument #1 ($keys) and argument #2 ($values) must have the same number of elements
array_combine(): Argument #1 ($keys) and argument #2 ($values) must have the same number of elements
array_combine(): Argument #1 ($keys) and argument #2 ($values) must have the same number of elements
ValueError: array_combine(): Argument #1 ($keys) and argument #2 ($values) must have the same number of elements
array_combine(): Argument #1 ($keys) and argument #2 ($values) must have the same number of elements
array_combine(): Argument #1 ($keys) and argument #2 ($values) must have the same number of elements
2 6
array(2) {
  [1]=>
  int(5)
  ["s2"]=>
  int(6)
}
"#, "stderr: {}", out.stderr);
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "boxed-key array_combine() length mismatch leaked: {}",
        out.stderr
    );
}

/// A `__toString()` that throws while `array_unique()`, `array_fill_keys()` or `array_combine()`
/// renders a boxed element propagates the exception, and the helpers release their partial
/// result tables, the retained fill payload and the paired values (heap debug, three rounds).
/// Expected output copied from `php` 8.5.
#[test]
fn test_boxed_element_builtins_release_partial_tables_when_to_string_throws() {
    let out = crate::support::compile_and_run_with_heap_debug(
        r#"<?php
class S { public function __construct(private string $m) {} public function __toString(): string { throw new RuntimeException($this->m); } }
class P { public function __construct(public int $n) {} }
function f($x) { if ($x > 1) { return "s$x"; } return $x; }
for ($round = 0; $round < 3; $round++) {
    try { var_dump(array_unique([f(1), f(2), "1", new S("unique $round")])); } catch (RuntimeException $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
    try { var_dump(array_fill_keys([f(1), f(2), new S("fill $round"), f(3)], new P(9))); } catch (RuntimeException $e) { echo $e->getMessage(), "\n"; }
    try { var_dump(array_combine([f(1), new S("combine $round")], [new P(1), new P(2)])); } catch (RuntimeException $e) { echo $e->getMessage(), "\n"; }
}
$ok = array_fill_keys([f(1), f(2)], new P(4));
echo count($ok), " ", $ok["s2"]->n, "\n";
"#,
    );
    assert_eq!(out.stdout, "RuntimeException: unique 0\nfill 0\ncombine 0\nRuntimeException: unique 1\nfill 1\ncombine 1\nRuntimeException: unique 2\nfill 2\ncombine 2\n2 4\n", "stderr: {}", out.stderr);
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "a throwing __toString() leaked the boxed-element helpers' partial tables: {}",
        out.stderr
    );
}

/// Strips the script path from `... in <path> on line N` diagnostics.
fn without_script_path(output: &str) -> String {
    output
        .lines()
        .map(|line| match (line.find(" in "), line.rfind(" on line ")) {
            (Some(start), Some(end)) if start < end => format!("{}{}", &line[..start], &line[end..]),
            _ => line.to_string(),
        })
        .map(|line| line + "\n")
        .collect()
}

/// A DISCARDED `array_unique()`, `array_fill_keys()`, `array_combine()` or `array_search()`
/// over boxed elements still runs: each renders or compares the elements, which warns for an
/// array element and calls an object's `__toString()`, so the call is not dead code. The
/// diagnostics carry the call's own line. Expected output copied from `php` 8.5, except that
/// the loose-compare conversion diagnostic is a `Warning` where PHP prints a `Notice` (the
/// shared boxed scan behind `in_array()` reports it that way on main too).
#[test]
fn test_discarded_array_builtins_over_boxed_elements_keep_their_effects() {
    let out = crate::support::compile_and_run_capture_merged(
        r#"<?php
class S { public function __toString(): string { echo "toString called\n"; return "obj"; } }
function mk($n) { return $n ? [1, [2], new S()] : ["a"]; }
$m = mk(1);
echo "unique\n";
array_unique($m);
echo "fill\n";
array_fill_keys($m, 0);
echo "combine\n";
array_combine($m, [1, 2, 3]);
echo "search\n";
array_search(1.5, $m);
echo "end\n";
"#,
    );
    assert_eq!(without_script_path(&out.stdout), r#"unique

Warning: Array to string conversion on line 6
toString called
fill

Warning: Array to string conversion on line 8
toString called
combine

Warning: Array to string conversion on line 10
toString called
search

Warning: Object of class S could not be converted to float on line 12
end
"#);
}

/// An arrow fn or closure whose ternary or `match` arms are an `int` and a `float` returns a
/// boxed `mixed`, the type the checker gives those arms: `strlen()` of the call compiles and
/// converts at run time, and `array_map()` keeps each element's own type. (Separate `return`
/// statements fold `int` + `float` to `float` instead.) Expected output copied from `php` 8.5.
#[test]
fn test_closure_int_and_float_arms_stay_mixed_like_the_checker() {
    let out = compile_and_run(
        r#"<?php
$f = fn($x) => $x ? 2 : 3.5;
var_dump($f(true), $f(false));
echo strlen($f(false)), "\n";
$m = fn($x) => match ($x) { 1 => 2, default => 3.5 };
var_dump($m(1), $m(0));
var_dump(array_map(fn($x) => $x > 1 ? 2 : 3.5, [1, 2]));
$g = function ($x) { return $x ? 2 : 3.5; };
var_dump($g(true));
"#,
    );
    assert_eq!(out, r#"int(2)
float(3.5)
3
int(2)
float(3.5)
array(2) {
  [0]=>
  float(3.5)
  [1]=>
  int(2)
}
int(2)
"#);
}


/// Runs `body` three times over temporary array literals of an unhinted `int|string` return
/// and asserts PHP's output for one round, repeated, with a clean heap.
fn assert_temporary_operands_heap_clean(body: &str, one_round: &str) {
    let source = format!(
        "<?php\nfunction h($x) {{ if ($x) {{ return 7; }} return \"seven\"; }}\nfor ($i = 0; $i < 3; $i++) {{\n{body}\n}}\n"
    );
    let out = crate::support::compile_and_run_with_heap_debug(&source);
    assert_eq!(out.stdout, one_round.repeat(3), "stderr: {}", out.stderr);
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "temporary operands leaked for `{body}`: {}",
        out.stderr
    );
}

/// `array_search()` boxes a fresh index, key or `false`, so a temporary haystack (and needle)
/// is released after the call on the packed `array<mixed>`, strict and associative paths.
#[test]
fn test_array_search_releases_temporary_boxed_operands() {
    assert_temporary_operands_heap_clean(
        r#"var_dump(array_search(7, [h(0), h(1)]));
var_dump(array_search(7, [h(0), h(1)], true));
var_dump(array_search(h(0), [h(1), h(0)]));
var_dump(array_search("x", [h(1)]));
var_dump(array_search(7, ["k" => h(1), "j" => h(0)]));"#,
        "int(1)\nint(1)\nint(1)\nbool(false)\nstring(1) \"k\"\n",
    );
}

/// `array_flip()` over a temporary list of boxed scalars releases its source.
#[test]
fn test_array_flip_releases_temporary_boxed_operand() {
    assert_temporary_operands_heap_clean(
        "var_dump(array_flip([h(0), h(1)]));",
        "array(2) {\n  [\"seven\"]=>\n  int(0)\n  [7]=>\n  int(1)\n}\n",
    );
}

/// `array_fill_keys()` over a temporary list of boxed keys releases the keys and the value.
#[test]
fn test_array_fill_keys_releases_temporary_boxed_operands() {
    assert_temporary_operands_heap_clean(
        "var_dump(array_fill_keys([h(0), h(1)], h(1)));",
        "array(2) {\n  [\"seven\"]=>\n  int(7)\n  [7]=>\n  int(7)\n}\n",
    );
}

/// `array_combine()` over temporary boxed keys and values releases both lists; the throwing
/// length-mismatch path is covered by
/// `test_array_combine_with_boxed_keys_rejects_mismatched_lengths_heap_clean`.
#[test]
fn test_array_combine_releases_temporary_boxed_operands() {
    assert_temporary_operands_heap_clean(
        "var_dump(array_combine([h(0), h(1)], [h(1), h(0)]));",
        "array(2) {\n  [\"seven\"]=>\n  int(7)\n  [7]=>\n  string(5) \"seven\"\n}\n",
    );
}

/// `array_unique()` over a temporary list of boxed scalars releases its source.
#[test]
fn test_array_unique_releases_temporary_boxed_operand() {
    assert_temporary_operands_heap_clean(
        "var_dump(array_unique([h(0), h(1), h(1), h(0)]));",
        "array(2) {\n  [0]=>\n  string(5) \"seven\"\n  [1]=>\n  int(7)\n}\n",
    );
}

/// A discarded array builtin over a TYPED array is pure once EIR knows the element type, so it
/// is dropped before the backend: `array_fill_keys()` over floats and `array_unique()` over a
/// string-keyed object hash compile, although neither typed lowering exists, as they did when
/// the AST optimizer removed them. (The AST optimizer cannot see `$q`'s type and keeps the
/// call in case the elements are boxed.) Expected output copied from `php` 8.5.
#[test]
fn test_discarded_typed_array_builtins_without_a_backend_lowering_compile() {
    let out = compile_and_run(
        r#"<?php
class S { public function __toString(): string { return "obj"; } }
function f() {
    $q = [1.5, 2.5];
    array_fill_keys($q, 0);
    $o = ["a" => new S(), "b" => new S()];
    array_unique($o);
    return 1;
}
var_dump(f());
echo "end\n";
"#,
    );
    assert_eq!(out, "int(1)\nend\n");
}

/// An associative haystack of boxed values is searched by `__rt_array_search_boxed`, which
/// compares each element by value. The inline associative scan used to hand each boxed (tag 7)
/// entry to `__rt_mixed_unbox` in `rdi`, while that helper reads its cell from `rax` on
/// linux-x86_64: the scan segfaulted on x86_64 only. The x86_64 code cannot run on an aarch64
/// host, so the emitted assembly is pinned for an int and a string needle: both searches take
/// the boxed helper, and any inline scan that still unboxes an entry passes it in `rax`.
#[test]
fn test_x86_64_assoc_array_search_passes_boxed_entries_to_unbox_in_rax() {
    let dir = make_cli_test_dir("elephc_assoc_search_unbox_x86_64");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
function h($x) { if ($x) { return 7; } return "seven"; }
var_dump(array_search(7, ["k" => h(1), "j" => h(0)]));
var_dump(array_search("seven", ["k" => h(1), "j" => h(0)]));
"#,
    )
    .expect("write assoc search fixture");
    let output = elephc_cli_command(&dir)
        .args(["--emit-asm", "--target", "linux-x86_64"])
        .arg(&php_path)
        .output()
        .expect("run elephc build --emit-asm");
    assert!(
        output.status.success(),
        "emit-asm failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let assembly = fs::read_to_string(php_path.with_extension("s")).expect("read assembly");
    let _ = fs::remove_dir_all(dir);
    let scans: Vec<&str> = assembly
        .split("assoc_array_search_loop_")
        .skip(1)
        .filter_map(|rest| rest.find("assoc_array_search_found_").map(|end| &rest[..end]))
        .filter(|scan| scan.contains("call __rt_mixed_unbox"))
        .collect();
    assert_eq!(
        assembly.matches("call __rt_array_search_boxed").count(),
        2,
        "expected both searches to take the boxed scan in:\n{assembly}"
    );
    for scan in scans {
        let lines: Vec<&str> = scan.lines().map(str::trim).collect();
        let call = lines
            .iter()
            .position(|line| *line == "call __rt_mixed_unbox")
            .expect("unbox call");
        assert!(
            lines[call - 1].starts_with("mov rax, rcx"),
            "the boxed entry must reach __rt_mixed_unbox in rax:\n{scan}"
        );
    }
}
