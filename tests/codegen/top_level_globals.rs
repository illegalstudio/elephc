//! Purpose:
//! End-to-end tests for top-level reads of globals that another body creates.
//!
//! Called from:
//! - `cargo test --test codegen_tests_core top_level_globals` through Rust's test harness.
//!
//! Key details:
//! - The top level reads names it never assigns itself, or assigns only on a path not taken.
//! - Warnings are echoed by an error handler, so their order against the output is checked too.
//! - Expected output is PHP's own.

use crate::support::*;

/// The reported program: the top level only reads a name a function declares `global`.
#[test]
fn test_top_level_reads_global_created_by_function() {
    let out = compile_and_run(
        r#"<?php
function put() { global $e; $e = "a"; }
put();
echo $e, "|", $GLOBALS["e"], "|", isset($e) ? "set" : "unset";
"#,
    );
    assert_eq!(out, "a|a|set");
}

/// A `$GLOBALS['name']` write in a function is visible to a plain top-level read and to
/// `isset`, `??` and `empty`.
#[test]
fn test_top_level_reads_global_created_through_globals_array() {
    let out = compile_and_run(
        r#"<?php
function put() { $GLOBALS["e"] = "a"; }
put();
echo $e, "|", $GLOBALS["e"], "|", isset($e) ? "set" : "unset", "|", $e ?? "default";
echo "|", empty($e) ? "empty" : "filled", "|", $e . "z", "|", $e === "a" ? "same" : "other";
"#,
    );
    assert_eq!(out, "a|a|set|a|filled|az|same");
}

/// A read before the function runs warns and yields null, while the three probes stay silent.
/// The same reads see the value afterwards.
#[test]
fn test_top_level_global_read_warns_until_the_function_runs() {
    let out = compile_and_run(
        r#"<?php
set_error_handler(function (int $no, string $message): bool { echo "<", $message, ">"; return true; });
function put() { global $e; $e = "a"; }
echo "[", $e, "]", isset($e) ? "set" : "unset", $e ?? "default", empty($e) ? "empty" : "filled", "\n";
put();
echo "[", $e, "]", isset($e) ? "set" : "unset", $e ?? "default", empty($e) ? "empty" : "filled";
"#,
    );
    assert_eq!(out, "[<Undefined variable $e>]unsetdefaultempty\n[a]setafilled");
}

/// The optimizer removes a function nobody calls. The read must still warn and yield null
/// instead of reading uninitialized storage.
#[test]
fn test_top_level_global_read_warns_when_the_function_never_runs() {
    let out = compile_and_run(
        r#"<?php
set_error_handler(function (int $no, string $message): bool { echo "<", $message, ">"; return true; });
function put() { global $o; $o = new stdClass; }
var_dump(isset($o->v), $o->v ?? "none", empty($o->v), $o?->v ?? "none");
var_dump($o === null);
"#,
    );
    assert_eq!(out, "bool(false)\nstring(4) \"none\"\nbool(true)\nstring(4) \"none\"\n<Undefined variable $o>bool(true)\n");
}

/// An untaken top-level assignment and an `unset` both leave the name undefined, and the next
/// call defines it again.
#[test]
fn test_top_level_global_read_warns_after_unset_and_untaken_assignment() {
    let out = compile_and_run(
        r#"<?php
set_error_handler(function (int $no, string $message): bool { echo "<", $message, ">"; return true; });
function put() { global $e; $e = "a"; }
if ($argc > 5) { $e = "b"; }
echo "[", $e, "]"; put(); echo "[", $e, "]";
unset($e); echo "[", $e, "]", isset($e) ? "set" : "unset"; put(); echo "[", $e, "]";
unset($GLOBALS["e"]); echo "[", $e, "]", $e ?? "default";
"#,
    );
    assert_eq!(out, "[<Undefined variable $e>][a][<Undefined variable $e>]unset[a][<Undefined variable $e>]default");
}

/// A global holding null, or only declared, exists: a read does not warn, and `isset` and `??`
/// treat it as null.
#[test]
fn test_top_level_reads_null_global_without_warning() {
    let out = compile_and_run(
        r#"<?php
set_error_handler(function (int $no, string $message): bool { echo "<", $message, ">"; return true; });
function put() { global $e; $e = null; }
function declare_only() { global $d; }
put(); declare_only();
var_dump($e, isset($e), $e ?? "default", empty($e), $d);
"#,
    );
    assert_eq!(out, "NULL\nbool(false)\nstring(7) \"default\"\nbool(true)\nNULL\n");
}

/// Methods, static methods and closures create globals like functions do.
#[test]
fn test_top_level_reads_global_created_by_method_and_closure() {
    let out = compile_and_run(
        r#"<?php
class Maker {
    public function make() { global $m; $m = "method"; }
    public static function build() { $GLOBALS["s"]["k"] = "static"; }
}
$c = function () { global $q; $q = "closure"; };
echo $m ?? "-", $s["k"] ?? "-", $q ?? "-", "\n";
(new Maker())->make(); Maker::build(); $c();
echo $m, $s["k"], $q, isset($m, $s["k"], $q) ? "set" : "unset";
"#,
    );
    assert_eq!(out, "---\nmethodstaticclosureset");
}

/// Elements, properties, method calls, callables, captures and loops all start from the global.
#[test]
fn test_top_level_access_chains_on_function_created_globals() {
    let out = compile_and_run(
        r#"<?php
class Point { public $v = 7; public function m() { return "m"; } }
function put() {
    global $a, $o, $f;
    $a = ["k" => ["z" => 3], "l" => 0]; $o = new Point(); $f = fn($x) => $x * 2;
}
echo isset($a["k"]["z"]) ? "set" : "unset", $o->v ?? "none", empty($a["k"]) ? "empty" : "filled", "\n";
put();
echo isset($a["k"]["z"]) ? "set" : "unset", $o->v ?? "none", empty($a["k"]) ? "empty" : "filled", "\n";
echo $a["k"]["z"], $o->v, $o->m(), $f(4), count($a);
foreach ($a as $key => $value) { echo $key; }
$used = function () use ($a) { return count($a); };
$arrow = fn() => $o->v;
echo $used(), $arrow();
"#,
    );
    assert_eq!(out, "unsetnoneempty\nset7filled\n37m82kl27");
}

/// Increments, compound assignments and element writes start from the value the function stored
/// and write it back to the same global.
#[test]
fn test_top_level_updates_function_created_globals() {
    let out = compile_and_run(
        r#"<?php
function put() { global $n, $s, $a, $w; $n = 4; $s = "x"; $a = [1, 2]; $w = 1; }
function show() { global $n, $s, $a, $w; echo $n, $s, implode(",", $a), $w, "\n"; }
put();
echo $n++, ++$n; $n += 10; $s .= "y"; $a[] = 3; $a[0] = 9; $w ??= 8;
echo $n, $s, implode(",", $a), $w, "\n"; show();
"#,
    );
    assert_eq!(out, "4616xy9,2,31\n16xy9,2,31\n");
}

/// A compound assignment to a global no body has written warns once, `??=` is silent, and a
/// guarded default is not a compile error.
#[test]
fn test_top_level_updates_of_unwritten_globals_warn() {
    let out = compile_and_run(
        r#"<?php
set_error_handler(function (int $no, string $message): bool { echo "<", $message, ">"; return true; });
function init() { global $s, $w, $cfg; $s = "i"; $w = 2; $cfg = 1; }
$s .= "x"; $w ??= 7; if (!isset($cfg)) { $cfg = 3; }
echo $s, $w, $cfg; init(); echo $s, $w, $cfg;
"#,
    );
    assert_eq!(out, "<Undefined variable $s>x73i21");
}

/// `get_defined_vars()` and `$GLOBALS` list the name only once the function has run.
#[test]
fn test_defined_vars_lists_function_created_globals() {
    let out = compile_and_run(
        r#"<?php
function put() { global $e; $e = "a"; }
$before = array_key_exists("e", get_defined_vars()); $listed = array_key_exists("e", $GLOBALS);
put();
var_dump($before, $listed, array_key_exists("e", get_defined_vars()), array_key_exists("e", $GLOBALS), $e);
"#,
    );
    assert_eq!(out, "bool(false)\nbool(false)\nbool(true)\nbool(true)\nstring(1) \"a\"\n");
}

/// Verifies that by-reference parameters of every callable kind write a function-created global.
#[test]
fn test_top_level_global_passed_by_reference() {
    let out = compile_and_run(
        r#"<?php
class Mutator {
    function __construct(&$x) { $x .= "c"; }
    function method(&$x) { $x .= "m"; }
    static function fixed(&$x) { $x .= "s"; }
}
function put() { global $q; $q = "q"; }
function show() { global $q; echo $q, "\n"; }
function first(&...$all) { $all[0] .= "v"; }
function named($a, &$b) { $b .= $a; }
function swap(&$a, &$b) { $t = $a; $a = $b; $b = $t; }
function pair() { global $l, $r; $l = "1"; $r = [2]; }
put();
$m = new Mutator($q);
$m->method($q);
Mutator::fixed($q);
$k = function (&$x) { $x .= "k"; };
$k($q);
first($q);
named(b: $q, a: "n");
echo $q, "\n";
show();
pair();
swap($l, $r);
echo count($l), $r, "\n";
"#,
    );
    assert_eq!(out, "qcmskvn\nqcmskvn\n11\n");
}

/// Verifies that binding a not-yet-written global creates it, and that `unset` drops it again.
#[test]
fn test_undefined_top_level_global_passed_by_reference() {
    let out = compile_and_run(
        r#"<?php
function put() { global $e; $e = 1; }
function set(&$x, $v) { $x = $v; }
var_dump(isset($e));
set($e, 5);
echo $e, "\n";
unset($e);
var_dump(isset($e));
put();
echo $e, "\n";
"#,
    );
    assert_eq!(out, "bool(false)\n5\nbool(false)\n1\n");
}

/// Verifies that `$r = &$global` shares storage in both directions, at top level and in a function.
#[test]
fn test_top_level_global_reference_alias() {
    let out = compile_and_run(
        r#"<?php
function put() { global $e; $e = "put"; }
function show() { global $e; echo $e, "\n"; }
function inner() { global $e; $l = &$e; $l = "inner"; }
put();
$r = &$e;
$s = &$r;
$s = "alias";
echo $e, "\n";
show();
put();
echo $r, $s, "\n";
inner();
echo $r, "\n";
for ($i = 0; $i < 3; $i++) { $t = &$e; $t .= $i; unset($t); }
show();
"#,
    );
    assert_eq!(out, "alias\nalias\nputput\ninner\ninner012\n");
}

/// Verifies that `use (&$global)` shares the global with closures created at top level and in a function.
#[test]
fn test_top_level_global_captured_by_reference() {
    let out = compile_and_run(
        r#"<?php
function put() { global $b; $b = 1; }
function inner() { global $b; $c = function () use (&$b) { $b += 5; }; $c(); $c(); }
$make = function () use (&$b) { $b = "made"; };
var_dump(isset($b));
$make();
echo $b, "\n";
put();
$inc = function () use (&$b) { $b++; return $b; };
echo $inc(), $inc(), $b, "\n";
$b = 10;
echo $inc(), "\n";
inner();
echo $b, "\n";
"#,
    );
    assert_eq!(out, "bool(false)\nmade\n233\n11\n21\n");
}

/// Verifies references to a global the top level itself assigned: the callee may change its type.
#[test]
fn test_top_level_global_with_known_type_by_reference() {
    let out = compile_and_run(
        r#"<?php
$e = 1; $s = "s"; $t = [2, 1];
function mod(&$r) { $r = "str" . json_encode($r); }
function show() { global $e, $s, $t; echo json_encode([$e, $s, $t]), "\n"; }
mod($e);
echo $e, strlen($e), "\n";
mod($s);
show();
mod($t);
show();
$r = &$e;
$r = [1];
echo count($e), "\n";
"#,
    );
    assert_eq!(out, "str14\n[\"str1\",\"str\\\"s\\\"\",[2,1]]\n[\"str1\",\"str\\\"s\\\"\",\"str[2,1]\"]\n1\n");
}

/// Verifies that sorting and in-place array builtins update a function-created global and leave copies alone.
#[test]
fn test_sort_builtins_on_top_level_global() {
    let out = compile_and_run(
        r#"<?php
function put($v) { global $x; $x = $v; }
function show() { global $x; echo json_encode($x), "\n"; }
$map = ["b" => 3, "a" => 1, "c" => 2];
put($map); $copy = $x;
ksort($x); show(); krsort($x); show();
asort($x); show(); arsort($x); show();
uasort($x, fn($p, $q) => $p <=> $q); show();
uksort($x, fn($p, $q) => strcmp($p, $q)); show();
usort($x, fn($p, $q) => $q <=> $p); show();
sort($x); show(); rsort(array: $x); show();
echo json_encode($copy), "\n";
put([3, 1, 2]);
array_push($x, 9); echo array_pop($x), array_shift($x), array_unshift($x, 7), "\n"; show();
shuffle($x); sort($x); show();
put([8, 1, 2]); array_splice($x, 0, 1); show();
function in_function() { global $x; sort($x); ksort($x); echo end($x), reset($x), "\n"; }
put([5, 4, 6]); in_function(); show();
"#,
    );
    assert_eq!(out, "{\"a\":1,\"b\":3,\"c\":2}\n{\"c\":2,\"b\":3,\"a\":1}\n{\"a\":1,\"c\":2,\"b\":3}\n{\"b\":3,\"c\":2,\"a\":1}\n{\"a\":1,\"c\":2,\"b\":3}\n{\"a\":1,\"b\":3,\"c\":2}\n[3,2,1]\n[1,2,3]\n[3,2,1]\n{\"b\":3,\"a\":1,\"c\":2}\n933\n[7,1,2]\n[1,2,7]\n[1,2]\n64\n[4,5,6]\n");
}

/// Verifies PHP's `TypeError` when the global does not hold an array, and that its value survives.
#[test]
fn test_sort_on_non_array_top_level_global_throws() {
    let out = compile_and_run(
        r#"<?php
function put($v) { global $x; $x = $v; }
put(5);
try { sort($x); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
echo $x, "\n";
put("s");
try { array_push($x, 1); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
unset($x);
try { ksort($x); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(out, "sort(): Argument #1 ($array) must be of type array, int given\n5\narray_push(): Argument #1 ($array) must be of type array, string given\nksort(): Argument #1 ($array) must be of type array, null given\n");
}

/// Regression test: a referenced global takes two words, and a plain access emitted first used to
/// reserve one, so storing it cleared the next global.
#[test]
fn test_referenced_globals_do_not_overlap() {
    let out = compile_and_run(
        r#"<?php
function put() { global $e, $s, $t; $e = 1; $s = 2; $t = 3; }
function show() { global $e, $s, $t; echo json_encode([$e, $s, $t]), "\n"; }
function bind() { $r = &$GLOBALS["e"]; $r = 5; $r = &$GLOBALS["s"]; $r = 6; $r = &$GLOBALS["t"]; $r = 7; }
function store() {
    $GLOBALS["e"] = "u"; show();
    $GLOBALS["s"] = "v"; show();
    $GLOBALS["t"] = "w"; show();
}
put(); bind(); show(); store();
"#,
    );
    assert_eq!(out, "[5,6,7]\n[\"u\",6,7]\n[\"u\",\"v\",7]\n[\"u\",\"v\",\"w\"]\n");
}

/// Verifies that an array builtin runs its later arguments before it checks the global, and
/// that the check sees a value those arguments stored.
#[test]
fn test_array_builtin_checks_top_level_global_after_later_arguments() {
    let out = compile_and_run(
        r#"<?php
function put($v) { global $x; $x = $v; return 3; }
function value($v) { echo "value "; return $v; }
function order() { echo "order "; return fn($a, $b) => $b <=> $a; }
put(5);
try { array_push($x, value(1), value("s")); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { array_push($x, ...value(["a", "b"])); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { uasort($x, order()); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { array_push($x, put([1])); echo json_encode($x), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { array_push($x, put(6)); echo json_encode($x), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
put([1]); array_push($x, put([7, 8])); echo json_encode($x), "\n";
array_push($x, value("q"), [value("n")]); echo json_encode($x), "\n";
put(["a" => 1, "b" => 2]); uasort($x, order()); echo json_encode($x), "\n";
"#,
    );
    assert_eq!(out, "value value array_push(): Argument #1 ($array) must be of type array, int given\nvalue array_push(): Argument #1 ($array) must be of type array, int given\norder uasort(): Argument #1 ($array) must be of type array, int given\n[1,3]\narray_push(): Argument #1 ($array) must be of type array, int given\n[7,8,3]\nvalue value [7,8,3,\"q\",[\"n\"]]\norder {\"b\":2,\"a\":1}\n");
}

/// Verifies that a closure pushed to a global array takes its captures before a later argument
/// changes the captured variable.
#[test]
fn test_array_builtin_captures_closure_before_later_arguments() {
    let out = compile_and_run(
        r#"<?php
function put($v) { global $x; $x = $v; }
function change() { global $n; $n = 2; return "changed"; }
function start() { global $n; $n = 1; put([]); }
$n = 1;
start(); array_push($x, function () use ($n) { return $n; }, change()); echo $x[0](), $x[1], "\n";
start(); array_push($x, fn() => $n * 10, change()); echo $x[0](), "\n";
start(); array_push($x, function () use (&$n) { return $n; }, change()); echo $x[0](), "\n";
start(); array_unshift($x, static function () use ($n) { return $n; }, $n, change()); echo $x[0](), $x[1], "\n";
"#,
    );
    assert_eq!(out, "1changed\n10\n2\n11\n");
}

/// Verifies that a closure keeps the global value it captured once the global is overwritten.
/// The capture used to release the global's own cell, so the closure read freed memory.
#[test]
fn test_closure_capture_of_global_survives_global_overwrite() {
    let out = compile_and_run(
        r#"<?php
function change() { global $n; $n = 2; return "changed"; }
function first($a, $b) { return $a; }
function inside() { global $n; $n = 1; $a = [function () use ($n) { return $n; }, change()]; echo $a[0](), $n, "\n"; }
inside();
$n = 1;
$a = [function () use ($n) { return $n; }, change()]; echo $a[0](), $n, "\n";
$n = 1;
echo first(fn() => $n, change())(), $n, "\n";
function put($v) { global $g; $g = $v; }
for ($i = 0; $i < 2; $i++) { put(["k" => $i]); $c = fn() => $g; put("z" . $i); echo json_encode($c()), $g, "\n"; }
"#,
    );
    assert_eq!(out, "12\n12\n12\n{\"k\":0}z0\n{\"k\":1}z1\n");
}
