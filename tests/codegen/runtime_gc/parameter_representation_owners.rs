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
