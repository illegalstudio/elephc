//! Purpose:
//! Regression tests for `=&` between a program-wide global and any other variable.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - A function's `global $x` writes the global's symbol. A top-level `$y = &$x` used to bind a
//!   cell of the unused frame slot, so the two names stopped sharing after the binding.
//! - Values whose type changes go through `mixed` helpers, because the checker rejects a direct
//!   reassignment to another type before lowering.
//! - Expected output was cross-checked with PHP 8.3.

use crate::support::*;

/// Runs one fixture under heap debugging and requires PHP's output and a clean heap.
fn assert_clean(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={:?} stderr={}\n{source}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected, "stderr={}\n{source}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}\n{source}", out.stderr);
}

/// The reported program: a function's write reaches the alias, and the alias's write reaches the global.
#[test]
fn test_top_level_alias_shares_a_global_written_by_a_function() {
    assert_clean(r#"<?php
$z = 1; $y = &$z;
function k() { global $z; $z = 5; }
k(); var_dump($y);
$y = 9; var_dump($z);"#, "int(5)\nint(9)\n");
}

/// Every value kind crosses in both directions, including in-place element writes.
#[test]
fn test_alias_follows_writes_that_change_the_type() {
    assert_clean(r#"<?php
function m(mixed $v): mixed { return $v; }
$z = m(1); $y = &$z;
function s(mixed $v) { global $z; $z = $v; }
function g() { global $z; return $z; }
s("str"); var_dump($y); s([1,2]); var_dump($y); s(1.5); var_dump($y); s(null); var_dump($y);
$y = m("back"); var_dump($z, g()); $y = m(["a"=>1]); var_dump(g()); $y["b"] = 2; $z["c"] = 3; var_dump($y, $z, g());
$y = new ArrayObject([1]); var_dump(get_class(g())); s(true); var_dump($y, $z);"#, "string(3) \"str\"\narray(2) {\n  [0]=>\n  int(1)\n  [1]=>\n  int(2)\n}\nfloat(1.5)\nNULL\nstring(4) \"back\"\nstring(4) \"back\"\narray(1) {\n  [\"a\"]=>\n  int(1)\n}\narray(3) {\n  [\"a\"]=>\n  int(1)\n  [\"b\"]=>\n  int(2)\n  [\"c\"]=>\n  int(3)\n}\narray(3) {\n  [\"a\"]=>\n  int(1)\n  [\"b\"]=>\n  int(2)\n  [\"c\"]=>\n  int(3)\n}\narray(3) {\n  [\"a\"]=>\n  int(1)\n  [\"b\"]=>\n  int(2)\n  [\"c\"]=>\n  int(3)\n}\nstring(11) \"ArrayObject\"\nbool(true)\nbool(true)\n");
}

/// `$global = &$local` joins the symbol to the local's reference, also when both are globals.
#[test]
fn test_global_can_be_the_target_of_a_reference_assignment() {
    assert_clean(r#"<?php
function m(mixed $v): mixed { return $v; }
function rd() { global $y; return $y; }
function wr(mixed $v) { global $y; $y = $v; }
$x = m(1); $y = &$x;
var_dump(rd()); wr(7); var_dump($x, $y); $x = m("s"); var_dump(rd(), $y); $y = m([1]); var_dump($x);
wr([2,3]); $x[] = 4; var_dump(rd());"#, "int(1)\nint(7)\nint(7)\nstring(1) \"s\"\nstring(1) \"s\"\narray(1) {\n  [0]=>\n  int(1)\n}\narray(3) {\n  [0]=>\n  int(2)\n  [1]=>\n  int(3)\n  [2]=>\n  int(4)\n}\n");
    assert_clean(r#"<?php
function m(mixed $v): mixed { return $v; }
function rd() { global $y, $z; return [$y, $z]; }
function wy(mixed $v) { global $y; $y = $v; }
function wz(mixed $v) { global $z; $z = $v; }
$y = m("old"); $z = m(1); $y = &$z;
echo json_encode(rd()); wy("a"); echo json_encode(rd()), $z; wz(2.5); echo json_encode(rd()), $y;
unset($y); $z = m(4); echo json_encode(rd()); wy(8); echo json_encode(rd());"#, "[1,1][\"a\",\"a\"]a[2.5,2.5]2.5[null,4][8,4]");
    assert_clean(r#"<?php
function m(mixed $v): mixed { return $v; }
function s(mixed $v) { global $a; $a = $v; }
$a = m(1); $b = m(2); $x = &$a; $a = &$b; s(5); echo $x, $a, $b;"#, "155");
}

/// `unset` ends one name's share, and a second `=&` moves the global to another reference.
#[test]
fn test_unset_and_rebinding_separate_a_global_from_its_aliases() {
    assert_clean(r#"<?php
function m(mixed $v): mixed { return $v; }
function s(mixed $v) { global $z; $z = $v; } function g() { global $z; return $z; }
$z = m("v".$argc); $y = &$z; unset($z); echo json_encode([$y, g()]); s(3); echo json_encode([$y, g()]);
$z = &$y; s(6); echo json_encode([$y,$z,g()]); unset($y); s(7); echo $z; $y = m(1); echo $z, $y;"#, "[\"v1\",null][\"v1\",3][6,6,6]771");
    assert_clean(r#"<?php
function m(mixed $v): mixed { return $v; }
function s(mixed $v) { global $z; $z = $v; } function d() { unset($GLOBALS['z']); } function g() { global $z; return $z; }
$z = m("v".$argc); $y = &$z; d(); echo json_encode([$y, g()]); s(3); echo json_encode([$y, g()]); $y = m(5); echo g();"#, "[\"v1\",null][\"v1\",3]3");
    assert_clean(r#"<?php
function m(mixed $v): mixed { return $v; }
function s(mixed $v) { global $z; $z = $v; } function g() { global $z; return $z; }
$a = m("a".$argc); $b = m("b".$argc); $z = &$a; s("1"); echo $a, $b; $z = &$b; s("2"); echo $a, $b, g(); $y = &$z; $z = &$a; $y = m("3"); echo $a, $b, g();"#, "1b1122131");
}

/// A binding on one branch, in a loop, or through several names keeps one storage.
#[test]
fn test_conditional_loop_and_chained_aliases_of_a_global() {
    assert_clean(r#"<?php
function m(mixed $v): mixed { return $v; }
function s(mixed $v) { global $z; $z = $v; }
$z = m(1); $y = m(2); if ($argc > 5) { $y = &$z; } s("n"); var_dump($y); $y = m(3); var_dump($z);
$q = m(2); if ($argc < 5) { $q = &$z; } s("n2"); var_dump($q); $q = m(3.5); var_dump($z);"#, "int(2)\nstring(1) \"n\"\nstring(2) \"n2\"\nfloat(3.5)\n");
    assert_clean(r#"<?php
function m(mixed $v): mixed { return $v; }
function s(mixed $v) { global $y; $y = $v; }
$z = m(1); $y = m(2); if ($argc > 5) { $y = &$z; } s("n"); var_dump($y, $z); 
$z = m(1); $y = m(2); if ($argc < 5) { $y = &$z; } s("n"); var_dump($y, $z);"#, "string(1) \"n\"\nint(1)\nstring(1) \"n\"\nstring(1) \"n\"\n");
    assert_clean(r#"<?php
function m(mixed $v): mixed { return $v; }
function s(mixed $v) { global $z; $z = $v; }
$z = m(0); for ($i = 0; $i < 4; $i++) { $y = &$z; $y .= "x$i"; s($z . "k"); echo $y, "|"; if ($i == 2) unset($y); }
echo $z;"#, "0x0k|0x0kx1k|0x0kx1kx2k|0x0kx1kx2kx3k|0x0kx1kx2kx3k");
    assert_clean(r#"<?php
function m(mixed $v): mixed { return $v; } function s(mixed $x) { global $z; $z = $x; } function g() { global $z; return $z; }
$z = m(0); $a = m("a"); $b = m("b"); for ($i = 0; $i < 5; $i++) { if ($i % 2) { $z = &$a; } else { $z = &$b; } s($i); $p = &$z; echo g(), $a, $b, $p, "|"; }"#, "0a00|1101|2122|3323|4344|");
    assert_clean(r#"<?php
function m(mixed $v): mixed { return $v; }
function s(mixed $v) { global $z; $z = $v; }
$z = m(1); $a = &$z; $b = &$a; $c = &$b; s("q"); echo $a,$b,$c; $c = m(5); echo $z,$a,$b; $copy = $a; s(8); echo $copy, $a; unset($a); s(9); echo $b,$c;"#, "qqq5555899");
    assert_clean(r#"<?php
function m(mixed $v): mixed { return $v; }
function s(mixed $v) { global $z; $z = $v; throw new Exception("e"); }
$z = m(1); $y = &$z; try { s("thrown"); } catch (Exception $e) { echo $y; } finally { $y = m([1]); } echo json_encode($z);"#, "thrown[1]");
}

/// `global $x; $x = &$y;` rebinds the function's own name and leaves the global alone.
#[test]
fn test_reference_assignment_to_a_global_name_inside_a_function() {
    assert_clean(r#"<?php
function m(mixed $v): mixed { return $v; }
$g = m("g".$argc); $h = m("h".$argc);
function rd() { global $g, $h; return $g . $h; }
function f() { global $g, $h; $g = &$h; $g = m("changed"); echo $g, $h, "|"; }
f(); echo rd(), "|"; echo $g, $h;"#, "changedchanged|g1changed|g1changed");
    assert_clean(r#"<?php
function m(mixed $v): mixed { return $v; }
$g = m("g".$argc);
function rd() { global $g; return $g; }
function f() { global $g; $g = m("first"); $x = m(5); $g = &$x; $g = m(7); echo $x, rd(), "|"; global $g; echo $g; $g = m("again"); echo rd(), $x; }
f(); echo "|", $g;"#, "7first|firstagain7|again");
    assert_clean(r#"<?php
function m(mixed $v): mixed { return $v; }
$g = m("g".$argc);
function f(mixed $c) { global $g; $x = m("x"); if ($c) { $g = &$x; } $g = m("w"); echo $x, "|"; }
f(true); echo $g, "|"; f(false); echo $g;"#, "w|g1|x|w");
    assert_clean(r#"<?php
function m(mixed $v): mixed { return $v; }
$z = m("z".$argc);
function f() { global $z; $y = &$z; unset($z); $y = m("y"); unset($GLOBALS['z']); $y = m("yy"); echo $y; }
f(); var_dump(isset($z));"#, "yybool(false)\n");
    assert_clean(r#"<?php
function m(mixed $v): mixed { return $v; }
$g = m("g");
function rd() { global $g; return $g; }
function gen() { global $g; $x = m("x"); $g = &$x; yield $g; $x = m("y"); yield $g; $g = m("z"); yield $x; }
foreach (gen() as $v) echo $v, rd(), "|"; 
class C { function f() { global $g; $h = &$g; $h = m([1]); $h[] = 2; } static function s() { global $g; $l = m(1); $g = &$l; $g = m("no"); return $l; } }
(new C)->f(); echo json_encode($g); echo C::s(), json_encode($g);
$c = function() { global $g; $t = &$g; $t = m("cl"); }; $c(); echo $g;"#, "xg|yg|zg|[1,2]no[1,2]cl");
    assert_clean(r#"<?php
function m(mixed $v): mixed { return $v; }
$v = m("keep"); function f() { global $v; $a = m([1,2]); foreach ($a as &$v) { $v = m("e"); } echo json_encode($a), $v; } f(); echo $v;"#, "[\"e\",\"e\"]ekeep");
}

/// The loop variable's global follows each element, including after the array is gone.
#[test]
fn test_foreach_by_reference_into_a_global() {
    assert_clean(r#"<?php
function m(mixed $v): mixed { return $v; }
function g() { global $v; return $v; } function s(mixed $x) { global $v; $v = $x; }
$a = m([1,2,3]); foreach ($a as &$v) { $v = $v * 2; echo g(); s(g() + 1); } unset($v); echo json_encode($a);"#, "246[3,5,7]");
    assert_clean(r#"<?php
function m(mixed $v): mixed { return $v; }
function g() { global $v; return $v; } function s(mixed $x) { global $v; $v = $x; }
$a = m(["a"=>1,"b"=>"x",3]); foreach ($a as $k => &$v) { echo $k, g(); s("s".$k); } $v = m("last"); $b = $a; $b[0] = m("copy"); echo json_encode([$a,$b]), g();
foreach ($a as &$v) { if ($v === "sb") break; } unset($v); $c = $a; $c["b"] = 1; echo json_encode($a); foreach ([m(1),m(2)] as $v) echo g();"#, "a1bx03[{\"a\":\"sa\",\"b\":\"sb\",\"0\":\"copy\"},{\"a\":\"sa\",\"b\":\"sb\",\"0\":\"copy\"}]copy{\"a\":\"sa\",\"b\":\"sb\",\"0\":\"copy\"}12");
    assert_clean(r#"<?php class D { public $n; function __construct($n) { $this->n = $n; } function __destruct() { echo "~", $this->n; } }  function g() { global $v; return $v; } $a = [new D(1), new D(2)]; foreach ($a as &$v) { echo g()->n; } unset($a); echo g()->n; unset($v); echo 'end';"#, "12~12~2end");
    assert_clean(r#"<?php class D { public $n; function __construct($n) { $this->n = $n; } function __destruct() { echo "~", $this->n; } } function g() { global $v; return $v; } $a = [new D(1), new D(2)]; foreach ($a as &$v) { } echo '|'; unset($a); echo g()->n; unset($v); echo 'end';"#, "|~12~2end");
    assert_clean(r#"<?php
class D { public $n; function __construct($n) { $this->n = $n; } function __destruct() { echo "~", $this->n; } }
function g() { global $v; return $v; } 
$v = new D(9); $a = [new D(1), new D(2)]; foreach ($a as &$v) { echo g()->n; } echo "|"; unset($a); echo g()->n; unset($v); echo "end";"#, "~912|~12~2end");
}

/// Elements, properties, static properties, `$GLOBALS`, literals and `&f()` can share a global.
#[test]
fn test_global_bound_to_elements_properties_and_reference_returns() {
    assert_clean(r#"<?php
function m(mixed $v): mixed { return $v; }
function g() { global $y; return $y; } function s(mixed $v) { global $y; $y = $v; }
$arr = m([1, "b", 3.5]); $y = &$arr[1]; s("new"); echo json_encode($arr), g(); $arr[1] = 4; echo g(), $y;"#, "[1,\"new\",3.5]new44");
    assert_clean(r#"<?php
function m(mixed $v): mixed { return $v; } function s(mixed $x) { global $z; $z = $x; }
class P { public static mixed $s = 1; public mixed $m = 2; }
$z = &P::$s; s("a"); echo P::$s; P::$s = "b"; echo $z; $o = new P; $z = &$o->m; s([1]); echo json_encode($o); $o->m = 5; echo $z, P::$s; $o = null; s("k"); echo $z;"#, "ab{\"m\":[1]}5bk");
    assert_clean(r#"<?php
function m(mixed $v): mixed { return $v; }
class P { public mixed $m = 2; public static mixed $s = 3; }
function g() { global $y; return $y; } function s(mixed $v) { global $y; $y = $v; }
$o = new P; $y = &$o->m; s("new"); echo $o->m, g(); $y = &P::$s; s("st"); echo P::$s, $o->m, g();"#, "newnewstnewst");
    assert_clean(r#"<?php
function m(mixed $v): mixed { return $v; }
function &r(mixed &$p) { return $p; }
function g() { global $y; return $y; } function s(mixed $v) { global $y; $y = $v; }
$x = m("x".$argc); $y = &r($x); s("new"); echo $x, g(); $x = m(5); echo g();"#, "newnew5");
    assert_clean(r#"<?php
function m(mixed $v): mixed { return $v; }
function s(mixed $v) { global $z; $z = $v; }
$z = m("a".$argc); $y = &$GLOBALS['z']; s("n"); echo $y; $y = m(4); echo $z;"#, "n4");
    assert_clean(r#"<?php
function m(mixed $v): mixed { return $v; }
function s(mixed $x) { global $z; $z = $x; }
$z = m(1); $a = m([0]); $a[0] = &$z; s("n"); echo json_encode($a); $a[0] = m(3); echo $z; $b = [&$z]; $y = &$b[0]; s("q"); echo $y, $a[0];
$z = &$a[0]; s("w"); echo $y, json_encode($a);"#, "[\"n\"]3qqw[\"w\"]");
}

/// A by-reference parameter shares the global while the callee runs, for every call form.
#[test]
fn test_aliased_global_passed_by_reference() {
    assert_clean(r#"<?php
function g() { global $z; return $z; }
function inc(mixed &$p) { $p = "in"; }
function inci(int &$p) { $p++; echo g(); }
function m(mixed $v): mixed { return $v; }
$z = m("x"); inc($z); echo $z, g();"#, "inin");
    assert_clean(r#"<?php
function m(mixed $v): mixed { return $v; }
function inc(mixed &$p) { $p = "in"; k(); echo $p; } function k() { global $z; $z .= "k"; }
$z = m("x"); inc($z); echo $z;"#, "inkink");
    assert_clean(r#"<?php
function m(mixed $v): mixed { return $v; }
function inc(mixed &$p) { $p = "in"; k(); echo $p; } function k() { global $z; $z .= "k"; }
$z = m("x"); $y = &$z; inc($z); echo $z, $y; inc($y); echo $z, $y;"#, "inkinkinkinkinkink");
    assert_clean(r#"<?php
function m(mixed $v): mixed { return $v; }
function inc(mixed &$p) { $p = m("in"); k(); echo $p; } function k() { global $z; $z .= "k"; }
$z = m("x"); $y = &$z; inc($y); echo $z, $y; inc($z); echo $z, $y;"#, "inkinkinkinkinkink");
    assert_clean(r#"<?php
function m(mixed $v): mixed { return $v; }
function &r(mixed &$p) { return $p; } function k() { global $z; $z .= "k"; }
$z = m("x"); $y = &r($z); k(); echo $y; $y = m("n"); echo $z;"#, "xkn");
    assert_clean(r#"<?php
function m(mixed $v): mixed { return $v; }
function two(mixed &$p, mixed &$q) { $p = m([1, 2]); $q[] = 3; g(); }
function g() { global $z; $z[] = 4; }
$z = m("x"); two($z, $z); echo json_encode($z); $w = m(1); $z = &$w; two($z, $w); echo json_encode($w), json_encode($z);"#, "[1,2,3,4][1,2,3,4][1,2,3,4]");
    assert_clean(r#"<?php
function m(mixed $v): mixed { return $v; }
function g() { global $z; $z .= "g"; }
class C { function __construct(mixed &$p) { $p .= "c"; g(); } function a(mixed &$p) { g(); $p .= "a"; } static function s(mixed &$p) { $p .= "s"; g(); throw new Exception("t"); } }
$z = m("x" . $argc); $y = &$z; $c = new C($z); $c->a($z); try { C::s(p: $z); } catch (Exception $e) { echo "t"; } echo $z, $y; g(); echo $y;
$f = function (mixed &$q) { $q .= "f"; g(); }; $f($z); echo $y, $z;"#, "tx1cggasgx1cggasgx1cggasggx1cggasggfgx1cggasggfg");
}

/// Builtins that write their argument in place publish through the shared reference.
#[test]
fn test_mutating_builtins_update_an_aliased_global() {
    assert_clean(r#"<?php
function k() { global $z; $z[] = 0; }
$z = [3,1,2]; $y = &$z; sort($z); k(); echo json_encode($y); sort($y); echo json_encode($z); array_push($z, 9); echo json_encode($y);  array_push($y, 5); k(); echo json_encode($z);"#, "[1,2,3,0][0,1,2,3][0,1,2,3,9][0,1,2,3,9,5,0]");
}

/// By-reference captures and stored closures observe writes from other functions.
#[test]
fn test_closures_and_callables_through_an_aliased_global() {
    assert_clean(r#"<?php
function m(mixed $v): mixed { return $v; }
function s(mixed $v) { global $z; $z = $v; }
$z = m(1); $y = &$z; $f = function() use (&$y) { $y = m("cl"); }; $f(); echo $z; s("k"); echo $y; $h = function() use (&$y) { return $y; }; s([1]); echo json_encode($h());"#, "clk[1]");
    assert_clean(r#"<?php
function m(mixed $v): mixed { return $v; }
function s() { global $z; $z = fn() => "two"; }
$z = fn() => "one"; $y = &$z; echo $y(); s(); echo $y(), $z(); $y = fn() => "three"; echo $z(), $y();"#, "onetwotwothreethree");
}

/// A destructor runs when the last share of the replaced value goes, after publication.
#[test]
fn test_replaced_objects_are_destroyed_once_through_an_aliased_global() {
    assert_clean(r#"<?php
function m(mixed $v): mixed { return $v; }
class D { public $n; function __construct(mixed $n) { $this->n = $n; } function __destruct() { echo "~", $this->n; } }
function s(mixed $v) { global $z; $z = $v; }
$z = new D("1"); $y = &$z; s(new D("2")); echo "a", $y->n; $y = null; echo "b"; var_dump($z); $x = new D("3"); $w = new D("4"); $z = &$x; echo "c"; $x = m(1); echo $z; $w = &$z; echo "d";"#, "~1a2~2bNULL\nc~31~4d");
}

/// A typed cell cannot take the values another function may store, so the binding is refused.
#[test]
fn test_typed_property_reference_into_a_global_is_refused() {
    for binding in ["$o = new P; $y = &$o->i;", "$o = new P; $i = &$o->i; $y = &$i;"] {
        let stderr = compile_cli_file_with_flags_expect_failure(&format!(
            "<?php class P {{ public int $i = 1; }} function s() {{ global $y; $y = null; }} {binding} s(); echo $o->i;"
        ), &[]);
        assert!(stderr.contains("Unsupported reference assignment"), "{stderr}");
    }
}

/// A literal `eval` fragment shares the reference in both directions.
#[test]
fn test_literal_eval_writes_through_an_aliased_global() {
    assert_clean(r#"<?php
function g() { global $z; return $z; }
$z = "a"; $y = &$z; eval('$y = "lit"; echo $z;'); echo $z, $y, g(); $y .= "q"; echo $z, g();"#,
        "litlitlitlitlitqlitq");
}

/// Dynamic callables, bound methods and by-reference variadics bind the global itself.
#[test]
fn test_aliased_global_passed_to_runtime_selected_callables() {
    assert_clean(r#"<?php
function m(mixed $v): mixed { return $v; }
function rd() { global $z; return $z; }
function w(mixed &$p) { $p = m("w"); }
$z = m(1); $y = &$z; $f = $argc > 0 ? "w" : "rd"; $f($z); echo rd(), $y; $y = m(2); call_user_func_array($f, [&$z]); echo $y;"#, "www");
    assert_clean(r#"<?php
function m(mixed $v): mixed { return $v; }
function g() { global $z; $z .= "g"; return $z; }
function v(&...$i) { $i[0] = m("v"); echo g(); $i[1] = m(5); }
$z = m(1); $w = m(2); v($z, $w); echo $z, $w; $y = &$z; v($y, $z); echo $z, $y, g();"#, "vgvg5vg555g");
    assert_clean(r#"<?php
function m(mixed $v): mixed { return $v; }
function rd() { global $z; return $z; }
function val(mixed $p) { $p .= "!"; return $p; }
function w(mixed &$p) { $p .= "w"; }
$z = m("a"); $y = &$z; foreach (["val", "w", "strtoupper"] as $n) { $f = $argc > 5 ? "x" : $n; $r = $f($z); echo rd(), $y, $r ?? "-", "|"; }
$o = [m("k"), $z]; echo json_encode($o);"#, "aaa!|awaw-|awawAW|[\"k\",\"aw\"]");
    assert_clean(r#"<?php
function m(mixed $v): mixed { return $v; }
class B { public function add(mixed &$p) { $p .= "B"; return show(); } }
function show() { global $z; return $z; }
function run(callable $c) { global $z; $c($z); echo $z, show(), "|"; }
$z = m("s"); $b = new B; run([$b, "add"]); run($b->add(...)); run(function (&$q) { $q = m([1]); $q[] = 2; $q = "arr"; }); $h = $b->add(...); echo $h($z); $y = &$z; echo $h($y), $z;"#, "sBsB|sBBsBB|arrarr|arrBarrBBarrBB");
}
