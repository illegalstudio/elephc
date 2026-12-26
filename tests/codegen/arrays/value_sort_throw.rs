//! Purpose:
//! Verifies what `sort()`, `rsort()`, `asort()` and `arsort()` leave behind when a comparison
//! throws, against PHP.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - The expected output of every fixture is the output of the PHP interpreter.
//! - PHP's `zend_sort()` runs to completion after a throw, then the exception propagates.

use crate::support::*;

/// A comparison that throws does not stop the sort: every kind of receiver keeps PHP's array.
#[test]
fn test_value_sorts_store_their_result_before_a_comparison_throws() {
    let out = compile_and_run(
        r#"<?php
class S { public static int $n = 0; public function __construct(public string $s) {} public function __toString(): string { self::$n = self::$n + 1; if (self::$n == 3) throw new Exception("boom"); return $this->s; } }
function mk() { S::$n = 0; return ["c" => new S("c"), 0 => "a", 1 => new S("d"), 2 => "b"]; }
function show($a) { foreach ($a as $k => $x) echo "$k:", $x instanceof S ? "O".$x->s : $x, " "; echo "\n"; }
class H { public array $p = []; public static array $q = []; }
foreach (["sort", "asort", "arsort"] as $name) {
  $o = new H; $o->p = mk(); try { if ($name=="sort") sort($o->p); elseif ($name=="asort") asort($o->p); else arsort($o->p); } catch (Exception $e) {} show($o->p);
  H::$q = mk(); try { if ($name=="sort") sort(H::$q); elseif ($name=="asort") asort(H::$q); else arsort(H::$q); } catch (Exception $e) {} show(H::$q);
  $x = ["k" => mk()]; try { if ($name=="sort") sort($x["k"]); elseif ($name=="asort") asort($x["k"]); else arsort($x["k"]); } catch (Exception $e) {} show($x["k"]);
  $a = mk(); try { $name($a); } catch (Exception $e) {} show($a);
  $a = mk(); try { call_user_func_array($name, [&$a]); } catch (Exception $e) {} show($a);
}
function f(array &$a) { asort($a); }
$a = mk(); try { f($a); } catch (Exception $e) {} show($a);
"#,
    );
    assert_eq!(out, concat!(
        "0:a 1:b 2:Oc 3:Od \n",
        "0:a 1:b 2:Oc 3:Od \n",
        "0:a 1:b 2:Oc 3:Od \n",
        "0:a 1:b 2:Oc 3:Od \n",
        "0:a 1:b 2:Oc 3:Od \n",
        "0:a 2:b c:Oc 1:Od \n",
        "0:a 2:b c:Oc 1:Od \n",
        "0:a 2:b c:Oc 1:Od \n",
        "0:a 2:b c:Oc 1:Od \n",
        "0:a 2:b c:Oc 1:Od \n",
        "1:Od c:Oc 2:b 0:a \n",
        "1:Od c:Oc 2:b 0:a \n",
        "1:Od c:Oc 2:b 0:a \n",
        "1:Od c:Oc 2:b 0:a \n",
        "1:Od c:Oc 2:b 0:a \n",
        "0:a 2:b c:Oc 1:Od \n",
    ));
}

/// Every `$flags` family finishes after a throw, reading unconverted objects as PHP does.
#[test]
fn test_flagged_value_sorts_finish_without_conversions_after_a_throw() {
    let out = compile_and_run(
        r#"<?php
class S { public static int $n = 0; public static int $at = 3; public function __construct(public string $s) {} public function __toString(): string { self::$n = self::$n + 1; if (self::$n == self::$at) throw new Exception("boom"); return $this->s; } }
function mk() { S::$n = 0; return ["c" => new S("c"), 0 => "a", 1 => new S("d"), 2 => "b", 3 => new S("a2"), 4 => "z", 5 => new S("m"), 6 => "10", 7 => "9"]; }
function show($a) { foreach ($a as $k => $x) echo "$k:", $x instanceof S ? "O".$x->s : $x, " "; echo "\n"; }
foreach ([SORT_REGULAR, SORT_STRING, SORT_STRING | SORT_FLAG_CASE, SORT_NATURAL, SORT_LOCALE_STRING, SORT_NUMERIC] as $fl) {
  foreach ([1, 3, 7] as $at) {
    S::$at = $at;
    $a = mk(); try { @sort($a, $fl); } catch (Exception $e) { echo "E "; } show($a);
    $a = mk(); try { @rsort($a, $fl); } catch (Exception $e) { echo "E "; } show($a);
    $a = mk(); try { @asort($a, $fl); } catch (Exception $e) { echo "E "; } show($a);
    $a = mk(); try { @arsort($a, $fl); } catch (Exception $e) { echo "E "; } show($a);
    $l = array_values(mk()); try { @sort($l, $fl); } catch (Exception $e) { echo "E "; } show($l);
    $l = array_values(mk()); try { @asort($l, $fl); } catch (Exception $e) { echo "E "; } show($l);
  }
}
"#,
    );
    assert_eq!(out, concat!(
        "E 0:9 1:10 2:a 3:b 4:z 5:Oa2 6:Oc 7:Od 8:Om \n",
        "E 0:Om 1:Od 2:Oc 3:Oa2 4:z 5:b 6:a 7:10 8:9 \n",
        "E 7:9 6:10 0:a 2:b 4:z 3:Oa2 c:Oc 1:Od 5:Om \n",
        "E 5:Om 1:Od c:Oc 3:Oa2 4:z 2:b 0:a 6:10 7:9 \n",
        "E 0:9 1:10 2:a 3:b 4:z 5:Oa2 6:Oc 7:Od 8:Om \n",
        "E 8:9 7:10 1:a 3:b 5:z 4:Oa2 0:Oc 2:Od 6:Om \n",
        "E 0:9 1:10 2:a 3:b 4:z 5:Oa2 6:Oc 7:Od 8:Om \n",
        "E 0:Om 1:Od 2:Oc 3:Oa2 4:z 5:b 6:a 7:10 8:9 \n",
        "E 7:9 6:10 0:a 2:b 4:z 3:Oa2 c:Oc 1:Od 5:Om \n",
        "E 5:Om 1:Od c:Oc 3:Oa2 4:z 2:b 0:a 6:10 7:9 \n",
        "E 0:9 1:10 2:a 3:b 4:z 5:Oa2 6:Oc 7:Od 8:Om \n",
        "E 8:9 7:10 1:a 3:b 5:z 4:Oa2 0:Oc 2:Od 6:Om \n",
        "E 0:9 1:10 2:a 3:Oa2 4:b 5:Oc 6:Od 7:z 8:Om \n",
        "E 0:Om 1:Od 2:Oc 3:z 4:b 5:Oa2 6:a 7:10 8:9 \n",
        "E 7:9 6:10 0:a 3:Oa2 2:b c:Oc 1:Od 4:z 5:Om \n",
        "E 5:Om 1:Od c:Oc 4:z 2:b 3:Oa2 0:a 6:10 7:9 \n",
        "E 0:9 1:10 2:a 3:Oa2 4:b 5:Oc 6:Od 7:z 8:Om \n",
        "E 8:9 7:10 1:a 4:Oa2 3:b 0:Oc 2:Od 5:z 6:Om \n",
        "E 0:Oc 1:Od 2:Oa2 3:Om 4:10 5:9 6:a 7:b 8:z \n",
        "E 0:z 1:b 2:a 3:9 4:10 5:Oc 6:Od 7:Oa2 8:Om \n",
        "E c:Oc 1:Od 3:Oa2 5:Om 6:10 7:9 0:a 2:b 4:z \n",
        "E 4:z 2:b 0:a 7:9 6:10 c:Oc 1:Od 3:Oa2 5:Om \n",
        "E 0:Oc 1:Od 2:Oa2 3:Om 4:10 5:9 6:a 7:b 8:z \n",
        "E 0:Oc 2:Od 4:Oa2 6:Om 7:10 8:9 1:a 3:b 5:z \n",
        "E 0:Od 1:a 2:Oc 3:Oa2 4:Om 5:10 6:9 7:b 8:z \n",
        "E 0:z 1:b 2:9 3:Oc 4:Od 5:a 6:10 7:Oa2 8:Om \n",
        "E 1:Od 0:a c:Oc 3:Oa2 5:Om 6:10 7:9 2:b 4:z \n",
        "E 4:z 2:b 7:9 c:Oc 1:Od 0:a 6:10 3:Oa2 5:Om \n",
        "E 0:Od 1:a 2:Oc 3:Oa2 4:Om 5:10 6:9 7:b 8:z \n",
        "E 2:Od 1:a 0:Oc 4:Oa2 6:Om 7:10 8:9 3:b 5:z \n",
        "E 0:a 1:b 2:Oc 3:Oa2 4:Od 5:Om 6:10 7:9 8:z \n",
        "E 0:z 1:9 2:10 3:Od 4:Oc 5:b 6:Oa2 7:a 8:Om \n",
        "E 0:a 2:b c:Oc 3:Oa2 1:Od 5:Om 6:10 7:9 4:z \n",
        "E 4:z 7:9 6:10 1:Od c:Oc 2:b 3:Oa2 0:a 5:Om \n",
        "E 0:a 1:b 2:Oc 3:Oa2 4:Od 5:Om 6:10 7:9 8:z \n",
        "E 1:a 3:b 0:Oc 4:Oa2 2:Od 6:Om 7:10 8:9 5:z \n",
        "E 0:Oc 1:Od 2:Oa2 3:Om 4:10 5:9 6:a 7:b 8:z \n",
        "E 0:z 1:b 2:a 3:9 4:10 5:Oc 6:Od 7:Oa2 8:Om \n",
        "E c:Oc 1:Od 3:Oa2 5:Om 6:10 7:9 0:a 2:b 4:z \n",
        "E 4:z 2:b 0:a 7:9 6:10 c:Oc 1:Od 3:Oa2 5:Om \n",
        "E 0:Oc 1:Od 2:Oa2 3:Om 4:10 5:9 6:a 7:b 8:z \n",
        "E 0:Oc 2:Od 4:Oa2 6:Om 7:10 8:9 1:a 3:b 5:z \n",
        "E 0:Od 1:a 2:Oc 3:Oa2 4:Om 5:10 6:9 7:b 8:z \n",
        "E 0:z 1:b 2:9 3:Oc 4:Od 5:a 6:10 7:Oa2 8:Om \n",
        "E 1:Od 0:a c:Oc 3:Oa2 5:Om 6:10 7:9 2:b 4:z \n",
        "E 4:z 2:b 7:9 c:Oc 1:Od 0:a 6:10 3:Oa2 5:Om \n",
        "E 0:Od 1:a 2:Oc 3:Oa2 4:Om 5:10 6:9 7:b 8:z \n",
        "E 2:Od 1:a 0:Oc 4:Oa2 6:Om 7:10 8:9 3:b 5:z \n",
        "E 0:a 1:b 2:Oc 3:Oa2 4:Od 5:Om 6:10 7:9 8:z \n",
        "E 0:z 1:9 2:10 3:Od 4:Oc 5:b 6:Oa2 7:a 8:Om \n",
        "E 0:a 2:b c:Oc 3:Oa2 1:Od 5:Om 6:10 7:9 4:z \n",
        "E 4:z 7:9 6:10 1:Od c:Oc 2:b 3:Oa2 0:a 5:Om \n",
        "E 0:a 1:b 2:Oc 3:Oa2 4:Od 5:Om 6:10 7:9 8:z \n",
        "E 1:a 3:b 0:Oc 4:Oa2 2:Od 6:Om 7:10 8:9 5:z \n",
        "E 0:Oc 1:Od 2:Oa2 3:Om 4:9 5:10 6:a 7:b 8:z \n",
        "E 0:z 1:b 2:a 3:10 4:9 5:Oc 6:Od 7:Oa2 8:Om \n",
        "E c:Oc 1:Od 3:Oa2 5:Om 7:9 6:10 0:a 2:b 4:z \n",
        "E 4:z 2:b 0:a 6:10 7:9 c:Oc 1:Od 3:Oa2 5:Om \n",
        "E 0:Oc 1:Od 2:Oa2 3:Om 4:9 5:10 6:a 7:b 8:z \n",
        "E 0:Oc 2:Od 4:Oa2 6:Om 8:9 7:10 1:a 3:b 5:z \n",
        "E 0:Od 1:a 2:Oc 3:Oa2 4:Om 5:9 6:10 7:b 8:z \n",
        "E 0:z 1:b 2:Oc 3:Od 4:a 5:10 6:9 7:Oa2 8:Om \n",
        "E 1:Od 0:a c:Oc 3:Oa2 5:Om 7:9 6:10 2:b 4:z \n",
        "E 4:z 2:b c:Oc 1:Od 0:a 6:10 7:9 3:Oa2 5:Om \n",
        "E 0:Od 1:a 2:Oc 3:Oa2 4:Om 5:9 6:10 7:b 8:z \n",
        "E 2:Od 1:a 0:Oc 4:Oa2 6:Om 8:9 7:10 3:b 5:z \n",
        "E 0:a 1:b 2:Oc 3:Oa2 4:Od 5:Om 6:9 7:10 8:z \n",
        "E 0:z 1:10 2:9 3:Od 4:Oc 5:b 6:Oa2 7:a 8:Om \n",
        "E 0:a 2:b c:Oc 3:Oa2 1:Od 5:Om 7:9 6:10 4:z \n",
        "E 4:z 6:10 7:9 1:Od c:Oc 2:b 3:Oa2 0:a 5:Om \n",
        "E 0:a 1:b 2:Oc 3:Oa2 4:Od 5:Om 6:9 7:10 8:z \n",
        "E 1:a 3:b 0:Oc 4:Oa2 2:Od 6:Om 8:9 7:10 5:z \n",
        "E 0:Oc 1:Od 2:Oa2 3:Om 4:10 5:9 6:a 7:b 8:z \n",
        "E 0:z 1:b 2:a 3:9 4:10 5:Oc 6:Od 7:Oa2 8:Om \n",
        "E c:Oc 1:Od 3:Oa2 5:Om 6:10 7:9 0:a 2:b 4:z \n",
        "E 4:z 2:b 0:a 7:9 6:10 c:Oc 1:Od 3:Oa2 5:Om \n",
        "E 0:Oc 1:Od 2:Oa2 3:Om 4:10 5:9 6:a 7:b 8:z \n",
        "E 0:Oc 2:Od 4:Oa2 6:Om 7:10 8:9 1:a 3:b 5:z \n",
        "E 0:Od 1:a 2:Oc 3:Oa2 4:Om 5:10 6:9 7:b 8:z \n",
        "E 0:z 1:b 2:9 3:Oc 4:Od 5:a 6:10 7:Oa2 8:Om \n",
        "E 1:Od 0:a c:Oc 3:Oa2 5:Om 6:10 7:9 2:b 4:z \n",
        "E 4:z 2:b 7:9 c:Oc 1:Od 0:a 6:10 3:Oa2 5:Om \n",
        "E 0:Od 1:a 2:Oc 3:Oa2 4:Om 5:10 6:9 7:b 8:z \n",
        "E 2:Od 1:a 0:Oc 4:Oa2 6:Om 7:10 8:9 3:b 5:z \n",
        "E 0:a 1:b 2:Oc 3:Oa2 4:Od 5:Om 6:10 7:9 8:z \n",
        "E 0:z 1:9 2:10 3:Od 4:Oc 5:b 6:Oa2 7:a 8:Om \n",
        "E 0:a 2:b c:Oc 3:Oa2 1:Od 5:Om 6:10 7:9 4:z \n",
        "E 4:z 7:9 6:10 1:Od c:Oc 2:b 3:Oa2 0:a 5:Om \n",
        "E 0:a 1:b 2:Oc 3:Oa2 4:Od 5:Om 6:10 7:9 8:z \n",
        "E 1:a 3:b 0:Oc 4:Oa2 2:Od 6:Om 7:10 8:9 5:z \n",
        "0:a 1:b 2:z 3:Oc 4:Od 5:Oa2 6:Om 7:9 8:10 \n",
        "0:10 1:9 2:Oc 3:Od 4:Oa2 5:Om 6:a 7:b 8:z \n",
        "0:a 2:b 4:z c:Oc 1:Od 3:Oa2 5:Om 7:9 6:10 \n",
        "6:10 7:9 c:Oc 1:Od 3:Oa2 5:Om 0:a 2:b 4:z \n",
        "0:a 1:b 2:z 3:Oc 4:Od 5:Oa2 6:Om 7:9 8:10 \n",
        "1:a 3:b 5:z 0:Oc 2:Od 4:Oa2 6:Om 8:9 7:10 \n",
        "0:a 1:b 2:z 3:Oc 4:Od 5:Oa2 6:Om 7:9 8:10 \n",
        "0:10 1:9 2:Oc 3:Od 4:Oa2 5:Om 6:a 7:b 8:z \n",
        "0:a 2:b 4:z c:Oc 1:Od 3:Oa2 5:Om 7:9 6:10 \n",
        "6:10 7:9 c:Oc 1:Od 3:Oa2 5:Om 0:a 2:b 4:z \n",
        "0:a 1:b 2:z 3:Oc 4:Od 5:Oa2 6:Om 7:9 8:10 \n",
        "1:a 3:b 5:z 0:Oc 2:Od 4:Oa2 6:Om 8:9 7:10 \n",
        "0:a 1:b 2:z 3:Oc 4:Od 5:Oa2 6:Om 7:9 8:10 \n",
        "0:10 1:9 2:Oc 3:Od 4:Oa2 5:Om 6:a 7:b 8:z \n",
        "0:a 2:b 4:z c:Oc 1:Od 3:Oa2 5:Om 7:9 6:10 \n",
        "6:10 7:9 c:Oc 1:Od 3:Oa2 5:Om 0:a 2:b 4:z \n",
        "0:a 1:b 2:z 3:Oc 4:Od 5:Oa2 6:Om 7:9 8:10 \n",
        "1:a 3:b 5:z 0:Oc 2:Od 4:Oa2 6:Om 8:9 7:10 \n",
    ));
}

/// After a throw no error handler runs, and sorts nested in `__toString()` keep their own state.
#[test]
fn test_value_sorts_run_no_php_after_a_throw() {
    let out = compile_and_run(
        r#"<?php
function a1(array &$a) { sort($a); } function a2(array &$a) { rsort($a); } function a3(array &$a) { asort($a); } function a4(array &$a) { arsort($a); }
set_error_handler(function ($l, $m) { echo "H "; throw new LogicException("handler"); });
class T { public function __toString(): string { throw new RuntimeException("first"); } }
class O {}
function r($f) { $a = [new T, "a", new O, 1, "b", new O, 0]; try { $f($a); } catch (Exception $e) { echo get_class($e), " "; } foreach ($a as $k => $v) echo $k, ":", is_object($v) ? get_class($v) : $v, " "; echo "\n"; }
foreach (["a1","a2","a3","a4"] as $f) r($f);
restore_error_handler();
class N { public function __toString(): string { $x = ["b", "a"]; sort($x); try { $y = [new B, "q"]; sort($y); } catch (Exception $e) { echo "inner "; } return $x[0]; } }
class B { public function __toString(): string { throw new Exception("in"); } }
$a = [new N, "c", new B, "0", new N]; try { sort($a); } catch (Exception $e) { echo $e->getMessage(), " "; } foreach ($a as $v) echo is_object($v) ? get_class($v) : $v, " "; echo "\n";
"#,
    );
    assert_eq!(out, concat!(
        "RuntimeException 0:0 1:a 2:O 3:T 4:1 5:b 6:O \n",
        "RuntimeException 0:T 1:O 2:b 3:a 4:1 5:O 6:0 \n",
        "RuntimeException 6:0 1:a 2:O 0:T 3:1 4:b 5:O \n",
        "RuntimeException 0:T 2:O 4:b 1:a 3:1 5:O 6:0 \n",
        "inner in 0 N c N B \n",
    ));
}

/// Only the retry of the comparison that threw reuses the left string; `natsort()` and
/// `natcasesort()` called by name finish like the other value sorts.
#[test]
fn test_value_sorts_reuse_a_left_string_only_for_the_throwing_comparison() {
    let out = compile_and_run(
        r#"<?php
class Good { public function __toString(): string { return "a"; } }
class Bad { public function __toString(): string { throw new Exception("boom"); } }
foreach ([SORT_STRING, SORT_STRING | SORT_FLAG_CASE, SORT_NATURAL, SORT_LOCALE_STRING] as $f) {
  foreach (["sort", "rsort", "asort", "arsort"] as $fn) {
    $a = [new Good, new Bad, "0", "b", "1", "c"];
    try { $fn($a, $f); } catch (Exception $e) { echo $e->getMessage(), " "; }
    foreach ($a as $k => $v) echo $k, ":", is_object($v) ? get_class($v) : $v, " ";
    echo "\n";
  }
}
foreach (["natsort", "natcasesort"] as $fn) {
  $a = [new Good, new Bad, "0", "b", "1", "c"];
  try { $fn($a); } catch (Exception $e) { echo $e->getMessage(), " "; }
  foreach ($a as $k => $v) echo $k, ":", is_object($v) ? get_class($v) : $v, " ";
  echo "\n";
}
"#,
    );
    assert_eq!(out, concat!(
        "boom 0:Bad 1:Good 2:0 3:1 4:b 5:c \n",
        "boom 0:c 1:b 2:1 3:0 4:Good 5:Bad \n",
        "boom 1:Bad 0:Good 2:0 4:1 3:b 5:c \n",
        "boom 5:c 3:b 4:1 2:0 0:Good 1:Bad \n",
        "boom 0:Bad 1:Good 2:0 3:1 4:b 5:c \n",
        "boom 0:c 1:b 2:1 3:0 4:Good 5:Bad \n",
        "boom 1:Bad 0:Good 2:0 4:1 3:b 5:c \n",
        "boom 5:c 3:b 4:1 2:0 0:Good 1:Bad \n",
        "boom 0:Bad 1:Good 2:0 3:1 4:b 5:c \n",
        "boom 0:c 1:b 2:1 3:0 4:Good 5:Bad \n",
        "boom 1:Bad 0:Good 2:0 4:1 3:b 5:c \n",
        "boom 5:c 3:b 4:1 2:0 0:Good 1:Bad \n",
        "boom 0:Bad 1:Good 2:0 3:1 4:b 5:c \n",
        "boom 0:c 1:b 2:1 3:0 4:Good 5:Bad \n",
        "boom 1:Bad 0:Good 2:0 4:1 3:b 5:c \n",
        "boom 5:c 3:b 4:1 2:0 0:Good 1:Bad \n",
        "boom 1:Bad 0:Good 2:0 4:1 3:b 5:c \n",
        "boom 1:Bad 0:Good 2:0 4:1 3:b 5:c \n",
    ));
}

/// A destructor that throws while a failed sort drops its source leaves no sort state behind:
/// later comparisons still call `__toString()` and later sorts raise nothing stale.
#[test]
fn test_destructor_throw_while_releasing_the_sort_source_clears_the_sort_state() {
    let out = compile_and_run(
        r#"<?php
$items = [1, "a", new stdClass];
class Boom { public function __toString(): string { global $items; $items = []; throw new Exception("compare"); } }
class Held { public function __destruct() { throw new Exception("destruct"); } public function __toString(): string { return "h"; } }
class Name { public function __toString(): string { return "b"; } }
function run(): void { global $items; $items = [new Held, "x", new Boom];
  try { sort($items); } catch (Exception $e) { echo $e->getMessage(), ";"; } }
run();
$n = new Name; echo $n == "b" ? "eq;" : "ne;";
$later = [new Name, "a"]; sort($later); echo $later[0], $later[1], ";";
run(); run(); echo "ok";
"#,
    );
    assert_eq!(out, "destruct;eq;ab;destruct;destruct;ok");
}
