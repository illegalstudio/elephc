//! Purpose:
//! Heap-debug tests for the adapters that convert arguments between a caller compiled against
//! an ancestor and an override that takes them in another representation.
//!
//! Called from:
//! - The runtime GC integration suite.
//!
//! Key details:
//! - The adapter boxes borrowed arguments, so each box must be released once per call while the
//!   caller keeps its own value, whether the override returns, stores or throws it.
//! - Every fixture also runs without EIR optimization.

use crate::support::*;

/// Runs `source` under heap debug and asserts its output and a clean leak summary.
fn assert_clean(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={:?}\n{}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected, "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Strings, arrays and objects passed to widened overrides stay owned by the caller, and values
/// the override stores or returns outlive the call.
#[test]
fn test_widened_parameter_adapters_balance_argument_owners() {
    assert_clean(
        r#"<?php
class P { public $v; function __construct($v) { $this->v = $v; } function __destruct() { echo "~", $this->v; } }
class A { public $k; function m(string $x) { $this->k = $x; return $x; } function a(array $x) { $x[] = 9; return $x; } function o(P $p) { return $p; }
  static function s(string $x) { return $x . "!"; } static function late(int $n) { $r = ""; for ($i = 0; $i < 3; $i++) $r .= static::s(str_repeat("ab", $n + $i)); return $r; } }
class B extends A { function m(mixed $x) { $this->k = $x; return $x; } function a(array|string|null $x) { $x[] = "z"; return $x; } function o(P|string|null $p) { $this->k = $p; return $p; }
  static function s(mixed $x) { return $x . "?"; } }
function v(A $o, int $n) { for ($i = 0; $i < 3; $i++) { $s = "s" . ($i + $n); echo $o->m($s), $s, $o->k; $arr = ["p" . $i, "q"]; $q = $o->a($arr); echo gettype($q), count($arr);
  $x = $o->o(new P($i)); echo gettype($x); unset($x); } echo "\n"; }
v(new A, $argc); v(new B, $argc); echo A::late($argc), B::late($argc), "\n";
"#,
        "s1s1s1array2object~0s2s2s2array2object~1s3s3s3array2object~2\n\
         s1s1s1array2object~0s2s2s2array2object~1s3s3s3array2object\n\
         ~2ab!abab!ababab!ab?abab?ababab?\n",
    );
}

/// By-reference copies are released and written back once, also when the override throws or
/// stores a value the caller's variable cannot hold.
#[test]
fn test_widened_reference_adapters_balance_cell_owners() {
    assert_clean(
        r#"<?php
class A { function s(string &$x, int $n) { $x .= $n; return $x; } function n(int &$x) { $x = 5; } static function p(array &$x) { $x[] = "a"; }
  static function late(int $n) { $a = ["x$n"]; static::p($a); return implode(",", $a); } }
class B extends A { function s(mixed &$x, mixed $n) { $x = $x . "t" . $n; if ($n > 3) throw new Exception("ex$n"); return $x; } function n(int|string &$x) { $x = str_repeat("s", 9); }
  static function p(mixed &$x) { $x[] = str_repeat("b", 3); } }
function v(A $o, int $n) { for ($i = 2; $i < 5; $i++) { $s = "v" . $n; try { echo $o->s($s, $i); } catch (Exception $e) { echo $e->getMessage(); } echo $s, " "; }
  $k = 3; try { $o->n($k); } catch (TypeError $e) { echo "TypeError"; } echo $k, "\n"; }
v(new A, $argc); v(new B, $argc); echo A::late($argc), B::late($argc), "\n";
"#,
        "v12v12 v13v13 v14v14 5\nv1t2v1t2 v1t3v1t3 ex4v1t4 TypeError3\nx1,ax1,bbb\n",
    );
}

/// One variable passed to several widened by-reference parameters stays one variable, for
/// instance and static methods, while distinct variables stay apart.
#[test]
fn test_widened_reference_adapters_keep_shared_arguments_shared() {
    assert_clean(
        r#"<?php
class A { function m(int &$a, int &$b): int { $a = 2; return $b; } function s(string &$a, string &$b, int &$c): string { $b .= "x"; return $a; }
  static function t(int &$a, int &$b, int &$c): void { $a = 1; $b = 2; } static function l(): int { $q = 0; $r = 5; static::t($q, $r, $q); return $q * 10 + $r; } }
class B extends A { function m(mixed &$a, mixed &$b): int { $a = 2; return $b; } function s(mixed &$a, mixed &$b, int &$c): string { $b .= "x"; $c = 7; return $a; }
  static function t(mixed &$a, mixed &$b, mixed &$c): void { $a = 1; $b = 2; $c = $c + 6; } }
function v(A $o, int $n) { $x = 5; echo $o->m($x, $x), $x; $y = 5; $z = 6; echo $o->m($y, $z), $y, $z; $q = "s" . $n; $k = 1; echo $o->s($q, $q, $k), $q, $k, "\n"; }
v(new A, $argc); v(new B, $argc); echo A::l(), " ", B::l(), "\n";
"#,
        "22626s1xs1x1\n22626s1xs1x7\n12 72\n",
    );
}

/// An array written through a boxed parameter returns to the caller in the caller's own element
/// layout, and one it cannot hold raises a `TypeError` that leaves the variable unchanged.
#[test]
fn test_widened_reference_adapters_rebuild_typed_arrays() {
    assert_clean(
        r#"<?php
class A { function k(array<string,int> &$x): void { $x = ["a" => 1]; } function n(array<array<int>> &$x): void { $x[] = [1]; } function o(array<mixed> &$x): void { $x = [8]; }
  function s(array<string> &$x, array<string> &$y): int { $x = ["n"]; return count($y); } function i(array<int> &$x): void { $x = [8]; } }
class B extends A { function k(mixed &$x): void { $x = ["b" => 2, "c" => 3]; } function n(mixed &$x): void { $x[] = [5, 6]; } function o(mixed &$x): void { $x = [9, "q"]; }
  function s(mixed &$x, mixed &$y): int { $x[] = str_repeat("z", 3); return count($y); } function i(mixed &$x): void { $x = [9, 10]; } }
class C extends B { function k(mixed &$x): void { $x = [4, 5]; } function n(mixed &$x): void { throw new Exception("e"); } function i(mixed &$x): void { $x = [1, "no"]; } }
class D extends C { function i(mixed &$x): void { $x = [2 => 1]; } }
function v(A $o) { $y = ["q" => 1]; try { $o->k($y); } catch (TypeError $e) { echo "TE"; } echo json_encode($y);
  $z = [[1, 2], [3]]; try { $o->n($z); } catch (Exception $e) { echo "ex"; } $z[] = [7]; echo json_encode($z); $m = [1, "2"]; $o->o($m); echo json_encode($m);
  $w = ["a1"]; echo $o->s($w, $w), json_encode($w); $i = [1, 2]; try { $o->i($i); } catch (TypeError $e) { echo "TE"; } $i[] = 3; echo json_encode($i), $i[0] + 1, "\n"; }
v(new A); v(new B); v(new C); v(new D);
"#,
        "{\"a\":1}[[1,2],[3],[1],[7]][8]1[\"n\"][8,3]9\n\
         {\"b\":2,\"c\":3}[[1,2],[3],[5,6],[7]][9,\"q\"]2[\"a1\",\"zzz\"][9,10,3]10\n\
         TE{\"q\":1}ex[[1,2],[3],[7]][9,\"q\"]2[\"a1\",\"zzz\"]TE[1,2,3]2\n\
         TE{\"q\":1}ex[[1,2],[3],[7]][9,\"q\"]2[\"a1\",\"zzz\"]TE[1,2,3]2\n",
    );
}

/// Variadic, defaulted and counted arguments are repacked without losing an owner.
#[test]
fn test_widened_variadic_and_counted_adapters_balance_argument_owners() {
    assert_clean(
        r#"<?php
class A { function m(string ...$x) { return count($x) . implode(",", $x); } function c(string $x = "d") { return func_num_args() . $x; }
  static function s(string $x = "e") { return func_num_args() . $x; } static function late(int $n) { return static::s("l$n") . static::s() . static::s("x$n", "y$n"); } }
class B extends A { function m(mixed ...$x) { return count($x) . gettype($x[0]) . implode(",", $x); } function c(mixed $x = "d") { return func_num_args() . $x . count(func_get_args()); }
  static function s(mixed $x = "e") { return func_num_args() . $x; } }
function v(A $o, int $n) { for ($i = 0; $i < 3; $i++) echo $o->m("a$i", "b$n"), $o->c("c$i"), $o->c(), " "; echo "\n"; }
v(new A, $argc); v(new B, $argc); echo A::late($argc), B::late($argc), "\n";
"#,
        "2a0,b11c00d 2a1,b11c10d 2a2,b11c20d \n\
         2stringa0,b11c010d0 2stringa1,b11c110d0 2stringa2,b11c210d0 \n\
         1l10e2x11l10e2x1\n",
    );
}

/// The conversions stay balanced when no EIR pass folds the adapters' ownership operations.
#[test]
fn test_widened_parameter_adapters_balance_owners_no_ir_opt() {
    without_ir_opt(test_widened_parameter_adapters_balance_argument_owners);
    without_ir_opt(test_widened_reference_adapters_balance_cell_owners);
    without_ir_opt(test_widened_reference_adapters_keep_shared_arguments_shared);
    without_ir_opt(test_widened_reference_adapters_rebuild_typed_arrays);
    without_ir_opt(test_widened_variadic_and_counted_adapters_balance_argument_owners);
}

/// References stored in an array's entries survive a widened by-reference call, whether the
/// override leaves the array alone, extends it or replaces it, and no owner is lost when the
/// caller's cell gets back the array it already held.
#[test]
fn test_widened_by_ref_array_adapters_keep_entry_references() {
    assert_clean(
        r#"<?php
class A { function h(array<string,mixed> &$x): void { } function l(array<mixed> &$x): void { } function i(array<string,int> &$x): void { } }
class B extends A { function h(mixed &$x): void { } function l(mixed &$x): void { } function i(mixed &$x): void { } }
class C extends A { function h(mixed &$x): void { $x["n"] = 1; } function l(mixed &$x): void { $x[] = 1; } function i(mixed &$x): void { $x["n"] = 4; } }
class D extends A { function h(mixed &$x): void { $x = ["z" => 1]; } function l(mixed &$x): void { $x = ["k" => 1]; } function i(mixed &$x): void { $x["n"] = "bad"; } }
function v(A $o) {
  $v = 1; $x = ["k" => &$v]; $o->h($x); $v = 2; echo json_encode($x);
  $w = 1; $y = [&$w, "s"]; try { $o->l($y); } catch (TypeError $e) { echo "TE"; } $w = 2; $y[] = 3; echo json_encode($y);
  $u = 1; $z = ["k" => &$u]; try { $o->i($z); } catch (TypeError $e) { echo "TE"; } $u = 2; echo json_encode($z), "\n"; }
v(new A); v(new B); v(new C); v(new D);
"#,
        "{\"k\":2}[2,\"s\",3]{\"k\":2}\n\
         {\"k\":2}[2,\"s\",3]{\"k\":2}\n\
         {\"k\":2,\"n\":1}[2,\"s\",1,3]{\"k\":2,\"n\":4}\n\
         {\"z\":1}TE[2,\"s\",3]TE{\"k\":2}\n",
    );
}

/// A returned reference to a converted parameter cannot join the caller's `int` cell, so it is a
/// catchable `Error` instead of a detached reference; every other returned reference still links.
#[test]
fn test_widened_by_ref_adapters_refuse_returning_the_converted_parameter() {
    assert_clean(
        r#"<?php
abstract class A { abstract function &m(int &$x): mixed; }
class B extends A { function &m(mixed &$x): mixed { $x = $x + 1; return $x; } }
class C extends A { function &m(mixed &$x): mixed { $x = $x + 1; $q = &$x; return $q; } }
class D extends A { public mixed $k = "k"; function &m(mixed &$x): mixed { $x = $x + 1; return $this->k; } }
function v(A $o) { $x = 5; try { $y = &$o->m($x); $y = "s" . $x; echo $y; } catch (Error $e) { echo $e->getMessage(), ";"; } echo $x; if ($o instanceof D) { echo $o->k; } echo "\n"; }
v(new B); v(new C); v(new D);
"#,
        "B::m(): cannot return by-reference parameter $x by reference to a caller whose variable is int;6\n\
         C::m(): cannot return by-reference parameter $x by reference to a caller whose variable is int;6\n\
         s66s6\n",
    );
}

/// `iterable`, `?int` and `Closure` cells hold a raw payload. It is extracted from the box after
/// the call, whether the override keeps, replaces or misassigns the value, or throws, and an
/// unchanged value keeps exactly the owner it had.
#[test]
fn test_widened_by_ref_adapters_unbox_raw_iterable_nullable_and_closure_cells() {
    assert_clean(
        r#"<?php
class A { function i(iterable &$x): void { } function n(?int &$x, ?int &$y): void { } function c(Closure &$x): void { } static function s(iterable &$x): void { } function go(iterable &$x): void { static::s($x); } }
class B extends A { function i(mixed &$x): void { } function n(mixed &$x, mixed &$y): void { } function c(mixed &$x): void { } static function s(mixed &$x): void { } }
class C extends A { function i(mixed &$x): void { $x = ["k" => str_repeat("z", 2)]; } function n(mixed &$x, mixed &$y): void { $x = null; $y = 8; } function c(mixed &$x): void { $k = 3; $x = fn() => $k + 6; } static function s(mixed &$x): void { $x[] = 9; } }
class D extends A { function i(mixed &$x): void { $x = 7; } function n(mixed &$x, mixed &$y): void { $y = "bad"; } function c(mixed &$x): void { $x = "strlen"; } static function s(mixed &$x): void { $x = null; } }
class E extends A { function i(mixed &$x): void { $x = new ArrayIterator([4, 5]); throw new Exception("e"); } function n(mixed &$x, mixed &$y): void { $x = 3; } function c(mixed &$x): void { $x = fn() => 1; throw new Exception("e"); } static function s(mixed &$x): void { $x = new ArrayObject([6]); } }
function show(iterable $x): void { foreach ($x as $k => $q) { echo $k, "=", $q, ","; } }
function v(A $o, int $n): void {
  iterable $x = [$n, "s"]; try { $o->i($x); } catch (TypeError $e) { echo "TE:"; } catch (Exception $e) { echo "ex:"; } show($x);
  ?int $a = $n; ?int $b = null; try { $o->n($a, $b); } catch (TypeError $e) { echo "TE:"; } echo json_encode([$a, $b]); $o2 = $a; try { $o->n($a, $a); } catch (TypeError $e) { echo "TE:"; } echo json_encode($a);
  $c = fn() => $n; try { $o->c($c); } catch (TypeError $e) { echo "TE:"; } catch (Exception $e) { echo "ex:"; } echo $c();
  iterable $y = [$n]; try { $o->go($y); } catch (TypeError $e) { echo "TE:"; } show($y); echo "\n"; }
v(new A, $argc); v(new B, $argc); v(new C, $argc); v(new D, $argc); v(new E, $argc);
"#,
        "0=1,1=s,[1,null]110=1,\n\
         0=1,1=s,[1,null]110=1,\n\
         k=zz,[null,8]890=1,1=9,\n\
         TE:0=1,1=s,TE:[1,null]TE:1TE:1TE:0=1,\n\
         ex:0=4,1=5,[3,null]3ex:10=6,\n",
    );
}

/// A by-reference argument whose new value does not fit the caller's variable throws only after
/// the other arguments have been written back, also when the override itself threw.
#[test]
fn test_widened_by_ref_adapters_write_back_every_argument_before_throwing() {
    assert_clean(
        r#"<?php
class A { public function m(int &$a, int &$b, string &$c): void { $a = 2; $b = 3; $c = "z"; }
  public static function s(int &$a, array &$b): void {} public static function go(int &$a, array &$b): void { static::s($a, $b); } }
class B extends A { public function m(mixed &$a, mixed &$b, mixed &$c): void { $a = "bad"; $b = 9; $c = "ok" . $b; }
  public static function s(mixed &$a, mixed &$b): void { $a = []; $b = [7, 8]; } }
class C extends A { public function m(mixed &$a, mixed &$b, mixed &$c): void { $a = "bad"; $b = "worse"; $c = "last" . strlen($c); } }
class D extends A { public function m(mixed &$a, mixed &$b, mixed &$c): void { $a = 5; $b = "bad"; $c = "d"; throw new Exception("e"); } }
class E extends A { public function m(mixed &$a, mixed &$b, mixed &$c): void { $a = 5; $b = 6; $c = "e" . $a; throw new Exception("e"); } }
function t(A $o, int $n): void { $x = $n; $y = $n; $z = "s" . $n;
  try { $o->m($x, $y, $z); echo "ok:"; } catch (TypeError $e) { echo "TE:", $e->getPrevious()?->getMessage(), ":"; } catch (Exception $e) { echo "ex:"; }
  echo $x, ",", $y, ",", $z, "\n"; }
t(new A, $argc); t(new B, $argc); t(new C, $argc); t(new D, $argc); t(new E, $argc);
$p = $argc; $q = [$argc]; try { B::go($p, $q); } catch (TypeError $e) { echo "TE:"; } echo $p, json_encode($q), "\n";
"#,
        "ok:2,3,z\n\
         TE::1,9,ok9\n\
         TE::1,1,last2\n\
         TE:e:5,1,d\n\
         ex:5,6,e5\n\
         TE:1[7,8]\n",
    );
}

/// Converting a hash back keeps the automatic key the next append uses, also after the override
/// removed the highest key, emptied the array or replaced it, and inside nested arrays.
#[test]
fn test_widened_by_ref_adapters_keep_the_next_automatic_key() {
    assert_clean(
        r#"<?php
class A { public function m(array<int,object> &$x): void { unset($x[9]); } public function n(array<string,array<int,object>> &$x): void {}
  public function i(array<int,int> &$x): void { unset($x[9]); } public function s(array<string,object> &$x): void {} }
class B extends A { public function m(mixed &$x): void { unset($x[9]); } public function n(mixed &$x): void { $y = $x["a"]; unset($y[9]); $x["a"] = $y; }
  public function i(mixed &$x): void { unset($x[9]); } }
class R extends A { public function m(mixed &$x): void { $x = ["7" => new K, 3 => new K]; unset($x[7]); } public function n(mixed &$x): void { $x["a"] = [new A]; $x["b"] = []; } }
class W extends A { public function m(mixed &$x): void { $x[4] = "no"; } public function n(mixed &$x): void { $x["a"] = [1]; } }
class C extends A { public function m(mixed &$x): void { unset($x[9]); unset($x[0]); } }
class K extends A { public function m(mixed &$x): void {} }
function t(A $o, int $n): void { $a = [0 => new A, 9 => new A]; try { $o->m($a); } catch (TypeError $e) { echo "TE:"; } $a[] = new A; echo implode(",", array_keys($a)), "|";
 $b = [0 => $n, 9 => 2]; $o->i($b); $b[] = 3; echo implode(",", array_keys($b)), "|";
 $c = ["a" => [0 => new A, 9 => new A]]; try { $o->n($c); } catch (TypeError $e) { echo "TE:"; } $c["a"][] = new A; echo implode(",", array_keys($c["a"])), "\n"; }
t(new R, $argc); t(new W, $argc); t(new A, $argc); t(new B, $argc); t(new C, $argc); t(new K, $argc);
"#,
        "3,8|0,10|0,1\n\
         TE:0,9,10|0,10|TE:0,9,10\n\
         0,10|0,10|0,9,10\n\
         0,10|0,10|0,10\n\
         10|0,10|0,9,10\n\
         0,9,10|0,10|0,9,10\n",
    );
}

/// A hash converted back is separate from the arrays it was copied from and to, and references the
/// override stored in its entries stay readable.
#[test]
fn test_widened_by_ref_adapters_separate_converted_hashes_from_their_copies() {
    assert_clean(
        r#"<?php
class T { public int $v = 0; public function __construct(int $v) { $this->v = $v; } }
class A { public function m(array<string,T> &$x): void {} public function n(array<string,array<int,int>> &$x): void {} public function l(array<int,T> &$x): void {} }
class B extends A {
  public mixed $keep = null;
  public function m(mixed &$x): void { $this->keep = $x; $x["b"] = new T(5); }
  public function n(mixed &$x): void { $this->keep = $x; $x["z"] = [4 => 2]; }
  public function l(mixed &$x): void { $x = [new T(1), new T(2), new T(3)]; unset($x[2]); }
}
class F extends A { public function m(mixed &$x): void { $t = new T(8); $x["r"] = &$t; $t = new T(9); } public function n(mixed &$x): void { $q = [1, 2]; $x["r"] = &$q; $q[] = 3; } }
function dump(array<string,T> $x): void { foreach ($x as $k => $t) { echo $k, $t->v, " "; } }
function t(A $o, int $n): void {
  $a = ["a" => new T($n)]; $copy = $a; $o->m($a); dump($a); dump($copy);
  if ($o instanceof B) { echo count($o->keep); } $a["c"] = new T(7); dump($a); echo "|";
  $c = ["k" => [3 => $n]]; $d = $c; $o->n($c); $c["k"][] = 6; echo json_encode($c), json_encode($d); if ($o instanceof B) { echo json_encode($o->keep); } echo "|";
  $l = [2 => new T($n)]; $o->l($l); $l[] = new T(4); foreach ($l as $k => $t) { echo $k, $t->v, " "; } echo "\n";
}
t(new A, $argc); t(new B, $argc); t(new F, $argc);
"#,
        "a1 a1 a1 c7 |{\"k\":{\"3\":1,\"4\":6}}{\"k\":{\"3\":1}}|21 34 \n\
         a1 b5 a1 1a1 b5 c7 |{\"k\":{\"3\":1,\"4\":6},\"z\":{\"4\":2}}{\"k\":{\"3\":1}}{\"k\":{\"3\":1}}|01 12 34 \n\
         a1 r9 a1 a1 r9 c7 |{\"k\":{\"3\":1,\"4\":6},\"r\":[1,2,3]}{\"k\":{\"3\":1}}|21 34 \n",
    );
}

/// An override may widen a by-reference array or iterator to `iterable`, which is stored as a raw
/// pointer and not as a box, so the converted cell must hold that storage in both directions.
#[test]
fn test_widened_by_ref_adapters_pass_raw_cells_to_iterable_overrides() {
    assert_clean(
        r#"<?php
class T { public int $v = 3; }
class A { public function a(array &$x): void {} public function s(array<string,int> &$x): void {} public function o(array<int,T> &$x): void {} public function t(ArrayIterator &$x): void {} public static function l(array &$x): void {} public static function late(array &$x): void { static::l($x); } }
class K extends A { public function a(iterable &$x): void {} public function s(iterable &$x): void {} public function o(iterable &$x): void {} public function t(iterable &$x): void {} public static function l(iterable &$x): void {} }
class R extends A { public function a(iterable &$x): void { foreach ($x as $v) { echo $v, ";"; } $x = [7, 8]; } public function s(iterable &$x): void { $x = ["z" => 4]; } public function o(iterable &$x): void { $x = [4 => new T]; }
  public function t(iterable &$x): void { foreach ($x as $v) { echo $v, ";"; } $x = new ArrayIterator([5]); } public static function l(iterable &$x): void { $x = [9]; } }
class W extends A { public function a(iterable &$x): void { $x = new ArrayIterator([1]); } public function t(iterable &$x): void { $x = [1]; } }
function t(A $o, int $n): void {
  array $a = [$n, 2]; $s = ["k" => $n]; $c = [3 => new T]; ArrayIterator $i = new ArrayIterator([$n, 2]);
  foreach ([0, 1] as $again) {
    try { $o->a($a); } catch (TypeError $e) { echo "TE:"; } $o->s($s); $o->o($c); try { $o->t($i); } catch (TypeError $e) { echo "TE:"; }
  }
  if ($o instanceof K) { K::late($a); } elseif ($o instanceof R) { R::late($a); } else { W::late($a); } $a[] = 6; echo json_encode([$a, $s, $c]); foreach ($i as $k => $v) { echo $k, "=", $v, ","; } echo "\n";
}
t(new A, $argc); t(new K, $argc); t(new R, $argc); t(new W, $argc);
"#,
        "[[1,2,6],{\"k\":1},{\"3\":{\"v\":3}}]0=1,1=2,\n\
         [[1,2,6],{\"k\":1},{\"3\":{\"v\":3}}]0=1,1=2,\n\
         1;2;1;2;7;8;5;[[9,6],{\"z\":4},{\"4\":{\"v\":3}}]0=5,\n\
         TE:TE:TE:[[1,2,6],{\"k\":1},{\"3\":{\"v\":3}}]0=1,\n",
    );
}

/// An override may widen the element type of a by-reference array. Its cell then holds boxed slots,
/// which appends inside the override and after the call both rely on.
#[test]
fn test_widened_by_ref_adapters_convert_slots_for_wider_element_types() {
    assert_clean(
        r#"<?php
class A { public function m(array<int> &$x, array<int> &$y): void {} public function k(array<string,int> &$x): void {} public function i(array<int> &$x, array<int> &$y): void {} }
class B extends A { public function m(array<mixed> &$x, array<mixed> &$y): void { $x[] = 5; $y[] = 6; $y[0] = 9; echo count($x), " "; }
  public function k(array<string,mixed> &$x): void { $x["n"] = 4; unset($x["k"]); } public function i(iterable &$x, iterable &$y): void { $x = [4]; foreach ($y as $v) { echo $v, " "; } } }
class C extends A { public function m(array<mixed> &$x, array<mixed> &$y): void { $x[] = "s"; $y[] = 6; } public function k(array<string,mixed> &$x): void { $x["n"] = "bad"; } public function i(iterable &$x, iterable &$y): void { $x = new ArrayIterator([1]); $y = [8]; } }
class D extends A { public function m(array<mixed> &$x, array<mixed> &$y): void { $x[] = 1; throw new Exception("e"); } }
function t(A $o, int $n): void { $a = [$n, 2]; $b = [$n]; $c = $a;
 foreach ([0, 1, 2, 3, 4] as $w) { try { if ($w == 0) { $o->m($a, $b); } elseif ($w == 1) { $o->m($a, $a); } elseif ($w == 2) { $h = ["k" => $n]; $o->k($h); echo json_encode($h); } elseif ($w == 3) { $o->i($a, $b); } else { $o->i($b, $b); } } catch (TypeError $e) { echo "TE:"; } catch (Exception $e) { echo "ex:"; }
 echo json_encode([$a, $b, $c]), "\n"; } }
t(new A, $argc); t(new B, $argc); t(new C, $argc); t(new D, $argc);
"#,
        "[[1,2],[1],[1,2]]\n\
         [[1,2],[1],[1,2]]\n\
         {\"k\":1}[[1,2],[1],[1,2]]\n\
         [[1,2],[1],[1,2]]\n\
         [[1,2],[1],[1,2]]\n\
         3 [[1,2,5],[9,6],[1,2]]\n\
         5 [[9,2,5,5,6],[9,6],[1,2]]\n\
         {\"n\":4}[[9,2,5,5,6],[9,6],[1,2]]\n\
         9 6 [[4],[9,6],[1,2]]\n\
         4 [[4],[4],[1,2]]\n\
         TE:[[1,2],[1,6],[1,2]]\n\
         TE:[[1,2],[1,6],[1,2]]\n\
         TE:[[1,2],[1,6],[1,2]]\n\
         TE:[[1,2],[8],[1,2]]\n\
         [[1,2],[8],[1,2]]\n\
         ex:[[1,2,1],[1],[1,2]]\n\
         ex:[[1,2,1,1],[1],[1,2]]\n\
         {\"k\":1}[[1,2,1,1],[1],[1,2]]\n\
         [[1,2,1,1],[1],[1,2]]\n\
         [[1,2,1,1],[1],[1,2]]\n",
    );
}

/// An array of raw slots assigned by the override is boxed for a caller reading `array<mixed>`.
#[test]
fn test_widened_by_ref_adapters_box_slots_for_a_mixed_array_caller() {
    assert_clean(
        r#"<?php
class A { public function m(array<mixed> &$x): void {} public function k(array<string,mixed> &$x): void {} }
class B extends A { public function m(mixed &$x): void { $x = [1, 2]; } public function k(mixed &$x): void { $x = ["a" => 1]; } }
function t(A $o, int $n): void { array<mixed> $a = ["q", $n]; $o->m($a); $a[] = "s"; echo json_encode($a), $a[0]; array<string,mixed> $h = ["z" => "w"]; $o->k($h); $h["y"] = "t"; echo json_encode($h), "\n"; }
t(new A, $argc); t(new B, $argc);
"#,
        "[\"q\",1,\"s\"]q{\"z\":\"w\",\"y\":\"t\"}\n\
         [1,2,\"s\"]1{\"a\":1,\"y\":\"t\"}\n",
    );
}
