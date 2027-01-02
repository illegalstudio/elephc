//! Purpose:
//! Regression tests for program globals used by reference, at top level and inside functions.
//!
//! Called from:
//! - `cargo test` through the runtime-GC codegen test tree.
//!
//! Key details:
//! - A by-reference global's symbol owns a managed reference cell; every alias, element, capture
//!   and callee must observe one value, and the heap must be clean at exit.
//! - Expected output is what PHP 8.3 prints for the same program.

use crate::support::*;

/// Compiles and runs one program with heap debugging and requires PHP's output and a clean heap.
fn assert_output_and_clean_heap(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "program failed for {source}\nstderr: {}", out.stderr);
    assert_eq!(out.stdout, expected, "{source}");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "{source}\nstderr: {}", out.stderr
    );
}

/// A top-level by-reference argument reaches the global other functions read.
#[test]
fn test_main_global_by_ref_argument_reaches_other_functions() {
    assert_output_and_clean_heap(
        r#"<?php
function inc(&$a) { $a += 2; }
function show() { global $x; echo $x, "|"; }
class K {
    function m(mixed &$a) { $a .= "m"; }
    static function s(&$a) { $a .= "s"; }
    function __construct(&$a) { $a .= "c"; }
}
$x = 0; inc($x); show();
$x = 5; inc($x); show(); echo $x, "|";
$x = "v"; $k = new K($x); $k->m($x); K::s($x); show();
$f = function (&$a) { $a = "f"; }; $f($x); show();
$x = 1; $n = "inc"; $n($x); show();
"#,
        "2|7|7|vcms|f|3|",
    );
}

/// Inside a function, a `global` name passed by reference writes the global.
#[test]
fn test_function_global_by_ref_argument_writes_the_global() {
    assert_output_and_clean_heap(
        r#"<?php
function inc(&$a) { $a += 2; }
class K { function m(mixed &$a) { $a += 1; } static function s(&$a) { $a += 1; } }
function g() {
    global $x;
    inc($x); echo $x, "|";
    $k = new K; $k->m($x); K::s($x); echo $x, "|";
    $f = function (&$a) { $a *= 2; }; $f($x); echo $x, "|";
}
$x = 1; g(); echo $x;
"#,
        "3|5|10|10",
    );
}

/// Array and object globals keep one container across callee and caller writes.
#[test]
fn test_global_containers_by_reference() {
    assert_output_and_clean_heap(
        r#"<?php
class Box { public $n = 1; }
function add(array &$a, $v) { $a[] = $v; }
function key2(&$h) { $h["k"]["n"] = 3; }
function fresh(&$o) { $o = new Box; $o->n = 7; }
function show() { global $x, $h, $o; echo implode(",", $x), json_encode($h), $o->n, "|"; }
function g() { global $x, $h, $o; add($x, "g"); key2($h); $h["z"] = 1; $o->n++; }
$x = ["a"]; $h = ["q" => 1]; fresh($o);
for ($i = 0; $i < 20; $i++) { add($x, "s" . $i); }
sort($x); $x = [$x[0]]; add($x, "b"); show(); g(); show();
"#,
        "a,b{\"q\":1}7|a,b,g{\"q\":1,\"k\":{\"n\":3},\"z\":1}8|",
    );
}

/// `$q[0] = &$x`, `[&$x]` and `call_user_func_array($f, [&$x])` crashed on a shared global.
#[test]
fn test_global_reference_stored_in_arrays() {
    assert_output_and_clean_heap(
        r#"<?php
function show() { global $x; echo $x, "|"; }
function inc(&$a) { $a += 2; }
$x = 1; $q = []; $q[0] = &$x; $q[0] = 9; show();
$x = 4; echo $q[0], "|";
$p = [&$x, "k" => &$x]; $p["k"] = 8; show(); echo $p[0], $q[0], "|";
$f = "inc"; call_user_func_array($f, [&$x]); show();
unset($q, $p); $x = 2; show();
function g() { global $x; $q = [&$x]; $q[0] = "g"; call_user_func_array("cat", [&$x]); }
function cat(&$a) { $a .= "c"; }
g(); show();
"#,
        "9|4|8|88|10|2|gc|",
    );
}

/// `call_user_func_array` through an opaque name keeps PHP's result for a typed parameter.
#[test]
fn test_global_typed_parameter_through_call_user_func_array() {
    assert_output_and_clean_heap(
        r#"<?php
function f(int &$a) { $a += 2; }
function show() { global $x; echo $x, "|"; }
function g() { global $x; $f = "f"; call_user_func_array($f, [&$x]); }
$x = 1; $f = "f"; call_user_func_array($f, [&$x]); show(); g(); show(); echo $x;
"#,
        "3|5|5",
    );
}

/// Aliases, captures, properties, static properties and `$GLOBALS` share the global's cell.
#[test]
fn test_global_aliases_share_one_cell() {
    assert_output_and_clean_heap(
        r#"<?php
class A { public $v; public static $p; function __construct(&$a) { $this->v = &$a; } }
function show() { global $x; echo $x, "|"; }
function make() { global $x; return function () use (&$x) { $x++; return $x; }; }
$x = 1; $y = &$x; $y = 2; show();
$f = make(); $f(); show(); $x = 10; echo $f(), "|";
$o = new A($x); $o->v = "q"; show(); $x = "w"; echo $o->v, "|";
$r = &$GLOBALS["x"]; $r = 6; echo $y, $o->v, "|"; show();
A::$p = &$x; A::$p = 5; show(); $x = 7; echo A::$p;
"#,
        "2|3|11|q|w|66|6|5|7",
    );
}

/// Main's `unset` and by-reference rebinding move the global; a function's only move its local.
#[test]
fn test_global_unset_and_rebinding() {
    assert_output_and_clean_heap(
        r#"<?php
function show() { global $x; echo $x ?? "null", "|"; }
function inc(&$a) { $a++; }
$x = 1; inc($x); $y = &$x; unset($x); show(); echo $y, "|";
$x = 5; inc($x); show(); echo $y, "|";
$z = 3; $x = &$z; show(); $z = 4; show();
function local($c) { global $x; $n = 5; if ($c) { $x = &$n; } $x = 7; echo $n, "|"; }
local(true); show(); local(false); show(); echo $z, "|";
function drop() { global $x; unset($x); $x = 8; inc($x); echo $x, "|"; }
drop(); show();
"#,
        "null|2|6|2|3|4|7|4|5|7|7|9|7|",
    );
}

/// `foreach` by reference over globals keeps the value variable and the container shared.
#[test]
fn test_global_foreach_by_reference() {
    assert_output_and_clean_heap(
        r#"<?php
function show() { global $x, $v; echo implode(",", $x), "/", $v ?? "null", "|"; }
$x = ["a", "b"];
foreach ($x as $k => &$v) { $v .= $k; show(); }
$v = "last"; show(); unset($v); show();
function g() { global $x; foreach ($x as &$e) { $e .= "g"; } }
g(); show();
"#,
        "a0,b/a0|a0,b1/b1|a0,last/last|a0,last/null|a0g,lastg/null|",
    );
}

/// Two by-reference globals swap, a throwing callee keeps its write, recursion accumulates.
#[test]
fn test_global_reference_swap_throw_and_recursion() {
    assert_output_and_clean_heap(
        r#"<?php
function swap(&$a, &$b) { $t = $a; $a = $b; $b = $t; }
function show() { global $x, $y; echo $x, $y, "|"; }
function boom(&$a) { $a = "t" . $a; throw new Exception("e"); }
function inc(&$a) { $a++; }
function rec($n) { global $c; if ($n == 0) { return; } inc($c); rec($n - 1); }
$x = "a"; $y = "b"; swap($x, $y); show();
function g() { global $x, $y; swap($x, $y); try { boom($x); } finally { echo "f"; } }
try { g(); } catch (Exception $e) { show(); }
$c = 0; rec(20); echo $c;
"#,
        "ba|ftab|20",
    );
}

/// The replaced value's destructor runs after the new value is visible.
#[test]
fn test_global_reference_destructor_order() {
    assert_output_and_clean_heap(
        r#"<?php
class D {
    public $n;
    function __construct($n) { $this->n = $n; }
    function __destruct() { global $x; echo "~", $this->n, is_int($x) ? "i" : "o", "|"; }
}
function set(&$o, $v) { $o = $v; }
set($x, new D(1)); set($x, new D(2)); $x = 3; echo "end";
"#,
        "~1o|~2i|end",
    );
}

/// `eval` reads and writes the shared value of a by-reference global.
#[test]
fn test_global_reference_with_eval() {
    assert_output_and_clean_heap(
        r#"<?php
function inc(&$a) { $a++; }
function show() { global $x; echo $x, "|"; }
function g() { global $x; inc($x); eval('$x = $x + 5;'); echo $x, "|"; inc($x); }
$x = 1; g(); show();
eval('$x = $x + 5;'); inc($x); show();
"#,
        "7|8|14|",
    );
}

/// `$argc` and `$argv` start inside a reference cell when the program binds them by reference.
#[test]
fn test_process_globals_by_reference() {
    assert_output_and_clean_heap(
        r#"<?php
function inc(&$a) { $a++; }
function add(array &$a) { $a[] = "z"; }
function g() { global $argc, $argv; echo $argc, count($argv), "|"; inc($argc); add($argv); }
g(); echo $argc, count($argv), "|"; add($argv); $n = &$argc; $n++; g();
"#,
        "11|22|33|",
    );
}

/// `unset($GLOBALS['x'])` in a function leaves aliases alone, and main follows the new global.
#[test]
fn test_function_unset_of_a_referenced_global() {
    assert_output_and_clean_heap(
        r#"<?php
class D { function __construct(public $n) {} function __destruct() { echo "~", $this->n; } }
function show() { global $x; echo json_encode($x), "|"; }
function drop() { unset($GLOBALS['x']); echo "d"; }
function set(&$a, $v) { $a = $v; }
function own() { global $x; $r = &$x; unset($GLOBALS['x']); $x = 7; echo $r, "|"; }
$x = 1; $r = &$x; drop(); echo json_encode(isset($x)); $x = 2; show(); echo $r, "|";
set($x, 3); show(); own(); echo json_encode(isset($x)), "|";
set($x, new D("a")); drop(); show();
for ($i = 0; $i < 3; $i++) { $x = new D($i); $q = [&$x]; drop(); echo isset($x) ? "set" : "un"; }
echo "end";
"#,
        "dfalse2|1|3|7|false|~adnull|dun~0dun~1dunend~2",
    );
}

/// A destructor that unsets globals during main's cleanup never writes to a retired frame.
#[test]
fn test_global_unset_by_a_destructor_at_exit() {
    assert_output_and_clean_heap(
        r#"<?php
class D { function __destruct() { unset($GLOBALS['x']); unset($GLOBALS['o']); echo "D"; } }
function touch_it(&$a) {}
$x = [5]; touch_it($x); $o = new D; touch_it($o); $p = new D; echo "end";
"#,
        "endDD",
    );
}

/// After `unset($x)` a function's name is a plain local, so later writes miss the global.
#[test]
fn test_function_unset_of_a_global_declaration() {
    assert_output_and_clean_heap(
        r#"<?php
function g() { global $x; unset($x); echo json_encode(isset($x)); $x = 7; echo $x, "|"; }
function h($again) { global $x; if ($again) { unset($x); } $x = 8; }
$x = 5; g(); echo $x, "|"; h($argc > 0); echo $x, "|"; h($argc > 9); echo $x;
"#,
        "false7|5|5|8",
    );
}

/// `eval` follows the binding the name has when it runs, not the one `global` gave it.
#[test]
fn test_global_rebinding_with_eval() {
    assert_output_and_clean_heap(
        r#"<?php
function bind($code, $away) {
    global $x;
    $y = json_decode("1");
    if ($away) { $x = &$y; } else { $r = &$x; }
    eval($code);
    echo $x, ",", $y, "|";
}
function literal() { global $x; $y = json_decode("1"); $x = &$y; eval('$x = 9;'); echo $x, $y, "|"; }
function gone($code) { global $x; unset($x); eval($code); echo $x, "|"; }
function drop() { unset($GLOBALS['x']); }
function show() { global $x; echo json_encode($x), "|"; }
$code = $argc > 0 ? '$x = ($x ?? 0) + 9;' : '';
$x = 5; $s = &$x;
bind($code, $argc > 0); echo $x, "|"; bind($code, $argc > 9); echo $x, $s, "|";
literal(); gone($code); echo $x, "|";
eval($argc > 0 ? 'drop();' : ''); echo json_encode(isset($x)), $s, "|"; $x = 3; show();
eval($argc > 0 ? 'unset($x);' : ''); show(); $x = 4; show(); echo $s;
"#,
        "10,10|5|14,1|1414|99|9|14|false14|3|null|4|14",
    );
}

/// `eval` reads a name that `unset()` just removed from a reference set as undefined.
#[test]
fn test_eval_after_unset_of_a_reference() {
    assert_output_and_clean_heap(
        r#"<?php
function g($code) {
    $q = json_decode("5"); $x = &$q; unset($x); eval($code);
    echo json_encode($x ?? null), $q, "|";
}
g($argc > 0 ? '$x = isset($x) ? "set" : 9;' : ''); g($argc > 0 ? '$z = 1;' : '');
"#,
        "95|null5|",
    );
}

/// `=& $GLOBALS['x']` at the top level aliases the global without taking over its name, and a
/// global rebound that way moves for every function.
#[test]
fn test_top_level_reference_to_a_globals_entry() {
    assert_output_and_clean_heap(
        r#"<?php
function drop() { unset($GLOBALS['x']); }
function show() { global $x, $y; echo json_encode([$x, $y]), "|"; }
$x = 1; $y = 2; $r = &$GLOBALS['x']; $r = 4; show();
drop(); echo json_encode(isset($x)), $r; $x = 5; show(); echo $r, "|";
$x = &$GLOBALS['y']; $x = 3; show(); echo $y;
drop(); $x = 8; show(); $x = &$GLOBALS['x']; $x = 9; show();
"#,
        "[4,2]|false4[5,2]|4|[3,3]|3[8,3]|[9,3]|",
    );
}

/// A global name and a static can share one cell in either direction: only the frame's name moves.
#[test]
fn test_global_names_and_statics_share_references() {
    assert_output_and_clean_heap(
        r#"<?php
function to_static() { static $n = 0; global $w; $w = &$n; $w += 5; return $n; }
function to_global() { static $n = 0; $n++; global $w; $n = &$w; $n += 1; return $n; }
function shared() { global $top; $top++; return $top; }
$w = 1; echo to_static(), to_static(), $w, "|", to_global(), to_global(), $w, "|";
static $top = 3; $alias = &$top; $alias++; echo shared(), $top, $alias, "|";
unset($top); echo $alias, isset($top) ? "set" : "unset";
"#,
        "5101|233|555|5unset",
    );
}

/// A repeated `static $x` binds the name to the static again after a reference rebinding.
///
/// PHP accepts the duplicate declaration up to 8.2.
#[test]
fn test_repeated_static_declaration_after_rebinding() {
    assert_output_and_clean_heap(
        r#"<?php
function f() { static $x = 0; $x += 5; $y = 9; $x = &$y; static $x = 0; echo $x, $y, "|"; }
function g($first) {
    if ($first) { static $x = "a"; $x .= "b"; $y = "y"; $x = &$y; }
    static $x = "z"; $x .= "c"; echo $x, "|";
}
f(); f(); g(false); g(true); g(false);
"#,
        "59|109|zc|zcbc|zcbcc|",
    );
}

/// Each execution of a `static` declaration in a loop or a recursive call finds the static's own
/// value, although the name was bound to a differently typed reference in between.
#[test]
fn test_static_declaration_runs_again_after_rebinding() {
    assert_output_and_clean_heap(
        r#"<?php
function loop() {
    for ($i = 0; $i < 3; $i++) { static $x = 0; $x++; echo $x; $y = 9; $x = &$y; echo $x, $y, "|"; }
}
function text() { for ($i = 0; $i < 2; $i++) { static $x = 0; $x++; echo $x; $y = "s"; $x = &$y; echo $x, "|"; } }
function boxed() { for ($i = 0; $i < 2; $i++) { static $x = "q"; $x .= "r"; echo $x; $y = json_decode("7"); $x = &$y; echo $x, "|"; } }
loop(); loop(); text(); text(); boxed(); boxed();
"#,
        "199|299|399|499|599|699|1s|2s|3s|4s|qr7|qrr7|qrrr7|qrrrr7|",
    );
}

/// A store of another type through an alias of a static reaches the static, across calls.
#[test]
fn test_static_takes_other_types_through_aliases() {
    assert_output_and_clean_heap(
        r#"<?php
function fraction() { static $x = 0; $r = &$x; $r = 1.5; echo $x, "|"; }
function step() { static $x = 0; $r = &$x; $s = &$r; $s += 0.5; echo $x, "|"; }
function each_value() { static $x = 1; $r = &$x; foreach ([2.5, 7.25] as $r) {} echo $x, "|"; }
function two() { static $x = 0; static $y = 1; $r = &$x; $r = 1.5; $r = &$y; $r = $r + 1; echo $x, ",", $y, "|"; }
fraction(); fraction(); step(); step(); each_value(); two(); two();
"#,
        "1.5|1.5|0.5|1|7.25|1.5,2|1.5,3|",
    );
}

/// A name that `unset()` or a rebinding detached from its global is an ordinary local again, so a
/// typed by-reference parameter accepts it.
#[test]
fn test_detached_global_name_binds_to_a_typed_reference() {
    assert_output_and_clean_heap(
        r#"<?php
function inc(int &$a) { $a++; }
function add(string &$s) { $s .= "!"; }
function cleared() { global $x; unset($x); $x = 1; inc($x); echo $x, "|"; }
function rebound() { global $x; $y = 3; $x = &$y; inc($x); echo $x, $y, "|"; }
class K { function text() { global $x; $z = "l"; $x = &$z; add($x); echo $z, $x, "|"; } }
$x = 7; cleared(); rebound(); (new K)->text(); echo $x;
"#,
        "2|44|l!l!|7",
    );
}

/// A reference taken after a conditional `unset()` writes to the storage that path uses.
#[test]
fn test_reference_after_a_conditional_global_unset() {
    assert_output_and_clean_heap(
        r#"<?php
function number($n) { global $x; if ($n) { unset($x); } $x = 5; $r = &$x; $r = 6; echo $x, "|"; }
function text($n) { global $t; if ($n) { unset($t); } $t = "s" . $n; $r = &$t; $r = "t"; echo $t, "|"; }
function unassigned($n) { global $u; if ($n) { unset($u); } $r = &$u; $r = 6; echo $u, "|"; }
$x = 7; number(1); echo $x, "|"; number(0); echo $x, "|";
$t = "g"; text(1); echo $t, "|"; text(0); echo $t, "|";
$u = 8; unassigned(1); echo $u, "|"; unassigned(0); echo $u;
"#,
        "6|7|6|6|t|g|t|t|6|8|6|6",
    );
}

/// A detached global name takes a value of another type, while a closure keeps the global.
#[test]
fn test_detached_global_name_changes_type() {
    assert_output_and_clean_heap(
        r#"<?php
function retyped($n) { global $g; $g[] = $n; unset($g); $g = 2.5; $g += $n; echo $g, "|"; }
function captured() {
    global $text;
    $saved = function () use (&$text) { return $text; };
    unset($text); echo $saved(); $text = 5; echo $saved(), $text, "|";
}
$g = [1]; retyped(1); retyped(2); echo json_encode($g), "|";
$text = "x"; captured(); captured(); echo $text;
"#,
        "3.5|4.5|[1,1,2]|xx5|xx5|x",
    );
}

/// A top-level `unset` leaves the value to the references only functions took.
#[test]
fn test_main_unset_keeps_references_taken_by_functions() {
    assert_output_and_clean_heap(
        r#"<?php
function keep() { global $x; return function () use (&$x) { return $x; }; }
function append() { global $s; return function () use (&$s) { $s .= "b"; return $s; }; }
function see() { global $s; return $s; }
class Watched {
    public function __construct(public int $left) {}
    public function __destruct() {
        global $o;
        echo isset($o) ? "set" : "unset", $this->left, "|";
        if ($this->left > 0) { $o = new Watched($this->left - 1); }
    }
}
$x = 1; $f = keep(); unset($x); echo $f(), isset($x) ? "set" : "unset", "|";
$x = 5; echo $f(), $x, keep()(), "|";
$s = str_repeat("a", 3); $g = append(); if ($argc > 0) { unset($s); } echo $g(), $g(), "|";
$s = "new"; echo $s, see(), $g(), "|";
$o = new Watched(1); unset($o); echo $o->left, "|"; unset($o);
"#,
        "1unset|155|aaabaaabb|newnewaaabbb|unset1|0|unset0|",
    );
}

/// `get_defined_vars()` lists a by-reference global only while PHP says the variable exists.
#[test]
fn test_defined_vars_follow_by_reference_globals() {
    assert_output_and_clean_heap(
        r#"<?php
function share() { global $x, $y; $q = &$x; $q = 7; $s = &$y; }
function show($vars) {
    echo array_key_exists("x", $vars) ? json_encode($vars["x"]) : "-";
    echo array_key_exists("y", $vars) ? json_encode($vars["y"]) : "-", "|";
}
show(get_defined_vars()); share(); show(get_defined_vars());
$x = 1; $r = &$x; $r = 2; show(get_defined_vars());
unset($x); show(get_defined_vars());
$x = null; show(call_user_func("get_defined_vars"));
if ($argc > 0) { unset($x); } show(get_defined_vars()); echo $r, "|";
for ($i = 0; $i < 2; $i++) { show(get_defined_vars()); $y = $i; $p = &$y; }
$x = 5; show(get_defined_vars());
"#,
        "--|7null|2null|-null|nullnull|-null|2|-null|-0|51|",
    );
}

/// Taking a reference to an unset global creates it again, whatever construct takes it.
#[test]
fn test_reference_to_an_unset_global_defines_it() {
    assert_output_and_clean_heap(
        r#"<?php
class Box { public $v; }
function share() { global $x; $q = &$x; $q = 1; }
function by(&$p) { echo $p === null ? "null," : "set,"; }
function check($vars, $globals) {
    echo array_key_exists("x", $vars) ? "yes" : "no", array_key_exists("x", $globals) ? "yes" : "no", "|";
}
$x = 5; share(); check(get_defined_vars(), $GLOBALS);
unset($x); check(get_defined_vars(), $GLOBALS);
$a = [&$x]; check(get_defined_vars(), $GLOBALS);
$x = 1; unset($x); $b = ["k" => &$x]; check(get_defined_vars(), $GLOBALS);
$x = 1; unset($x); $c = []; $c["k"] = &$x; check(get_defined_vars(), $GLOBALS);
$x = 1; unset($x); $o = new Box(); $o->v = &$x; check(get_defined_vars(), $GLOBALS);
$x = 1; unset($x); $f = function () use (&$x) { return $x; }; check(get_defined_vars(), $GLOBALS);
$x = 1; unset($x); by($x); check(get_defined_vars(), $GLOBALS);
$x = 1; unset($x); call_user_func_array("by", [&$x]); check(get_defined_vars(), $GLOBALS);
$x = 1; unset($x); $r = &$x; check(get_defined_vars(), $GLOBALS);
$x = 1; unset($x); check(get_defined_vars(), $GLOBALS);
"#,
        "yesyes|nono|yesyes|yesyes|yesyes|yesyes|yesyes|null,yesyes|null,yesyes|yesyes|nono|",
    );
}

/// Scope listings keep PHP's order: main's variables appear in source order.
#[test]
fn test_by_reference_globals_keep_source_order_in_listings() {
    assert_output_and_clean_heap(
        r#"<?php
function share() { global $z, $a, $m; $q = &$z; $s = &$a; $t = &$m; }
function keys($vars) {
    $names = [];
    foreach ($vars as $name => $value) { if (strlen($name) <= 2) { $names[] = $name; } }
    echo implode(",", $names), "|";
}
share(); keys(get_defined_vars());
$b = 1; $z = 1; $c = 2; $a = 2; keys(get_defined_vars()); keys($GLOBALS);
$rz = &$z; $ra = &$a; $d = [&$m]; $e = $argc; keys(get_defined_vars()); keys($GLOBALS);
unset($z); keys(get_defined_vars()); $z = 3; keys(get_defined_vars());
foreach ([1] as $k => $v) { keys(get_defined_vars()); }
"#,
        "z,a,m|b,z,c,a,m|b,z,c,a,m|b,z,c,a,rz,ra,d,m,e|b,z,c,a,rz,ra,d,m,e|\
         b,c,a,rz,ra,d,m,e|b,z,c,a,rz,ra,d,m,e|b,z,c,a,rz,ra,d,m,e,v,k|",
    );
}

/// An alias rebound to a variable of another type leaves the static or local it referenced alone.
#[test]
fn test_rebound_alias_follows_storage_of_another_type() {
    assert_output_and_clean_heap(
        r#"<?php
function inc(mixed &$a) { $a++; }
function counted() {
    static $x = 0;
    inc($x); $r = &$x; $y = 1.5; $r = &$y; $r = 2.5;
    echo $x, $y, "|";
}
function chained() {
    static $x = 0;
    $a = &$x; $b = &$a; $y = 0.5; $a = &$y; $a = 1.5; $b++;
    echo $x, $a, $y, "|";
}
counted(); counted(); chained(); chained();
$a = 1; $b = "two"; $c = [3]; $d = 0.5;
$r = &$a; $r = 10; $f = function () use (&$r) { return $r; };
$r = &$b; $r .= "!"; echo $f(), $a, $b, $r, "|";
$r = &$c; $r[] = 4; echo count($c), $b, "|";
$r = &$d; $r += 1; $r = &$a; $r++; echo $d, $a, $f(), $r;
"#,
        "12.5|22.5|11.51.5|21.51.5|1010two!two!|2two!|1.5111111",
    );
}
