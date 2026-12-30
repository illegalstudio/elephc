//! Purpose:
//! Verifies that integer arithmetic that overflows to a float in one loop iteration is read as that
//! float by a later one, and that counters which cannot overflow stay raw integers. Also covers
//! which stores reach a later iteration at all.
//!
//! Called from:
//! - The runtime GC codegen integration suite.
//!
//! Key details:
//! - Every program asserts a clean heap summary along with PHP's output.
//! - Functions take runtime arguments so that constant folding cannot remove the loops.

use super::boxed_loop_entries::assert_clean;
use crate::support::*;

/// Every operator and step that can overflow an integer returns the float it was promoted to.
#[test]
fn test_overflowed_loop_local_is_returned_by_a_later_iteration() {
    assert_clean(
        r#"<?php
function mul(int $n, int $b) { $x = 5; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $x; } $x = $x * $b; } return 9; }
function add(int $n, int $b) { $x = 5; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $x; } $x += $b; } return 9; }
function sub(int $n, int $b) { $x = 5; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $x; } $x = -$x - $b - $b; } return 9; }
function inc(int $n, int $b) { $x = PHP_INT_MAX; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $x; } $x++; } return 9; }
function dec(int $n, int $b) { $x = PHP_INT_MIN; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $x; } --$x; } return 9; }
function neg(int $n, int $b) { $x = PHP_INT_MIN; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $x; } $x = -$x; } return 9; }
function param(int $n, int $x, int $b) { for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $x; } $x = $x * $b; } return 9; }
$n = $argc + 1; $b = PHP_INT_MAX;
var_dump(mul($n, $b), mul($n, 3), mul($argc, $b), add($n, $b), sub($n, $b), inc($n, $b), dec($n, $b), neg($n, $b), param($n, 5, $b));
"#,
        "float(4.611686018427388E+19)\nint(15)\nint(9)\nfloat(9.223372036854776E+18)\nfloat(-1.8446744073709552E+19)\nfloat(9.223372036854776E+18)\nfloat(-9.223372036854776E+18)\nfloat(9.223372036854776E+18)\nfloat(4.611686018427388E+19)\n",
    );
}

/// Copies, elements, arguments, ternaries, captures and other scopes see the float, in every loop form.
#[test]
fn test_overflowed_loop_local_reaches_every_destination() {
    assert_clean(
        r#"<?php
function w(int $n, int $b) { $x = 5; $i = 0; while ($i < $n) { if ($i == 1) { return $x; } $x = $x * $b; $i++; } return 9; }
function d(int $n, int $b) { $x = 5; $i = 0; do { if ($i == 1) { return $x; } $x = $x * $b; $i++; } while ($i < $n); return 9; }
function e(int $b) { $x = 5; foreach ([1, 2] as $k) { if ($k == 2) { return $x; } $x = $x * $b; } return 9; }
function u(int $n, int $b) { $x = 5; for ($i = 0; $i < $n; $i++, $x *= $b) { if ($i == 1) { return $x; } } return 9; }
function copied(int $n, int $b) { $x = 5; $y = 0; for ($i = 0; $i < $n; $i++) { $y = $x; $x = $x * $b; } return $y; }
function pushed(int $n, int $b) { $x = 5; $a = [1]; for ($i = 0; $i < $n; $i++) { $a[] = $x; $x = $x * $b; } return $a; }
function keyed(int $n, int $b) { $x = 5; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return ["k" => $x]; } $x = $x * $b; } return ["k" => 9]; }
function id($q) { return $q; }
function passed(int $n, int $b) { $x = 5; $r = 0; for ($i = 0; $i < $n; $i++) { $r = id($x); $x = $x * $b; } return $r; }
function pick(int $n, int $b) { $x = 5; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $n > 0 ? $x : 3; } $x = $x * $b; } return 9; }
function capture(int $n, int $b) { $x = 5; for ($i = 0; $i < $n; $i++) { if ($i == 1) { $f = function () use ($x) { return $x; }; return $f(); } $x = $x * $b; } return 9; }
class C {
    public function m(int $n, int $b) { $x = 5; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $x; } $x = $x * $b; } return 9; }
}
$n = $argc + 1; $b = PHP_INT_MAX;
$g = function (int $n, int $b) { $x = 5; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $x; } $x = $x * $b; } return 9; };
foreach ([w($n, $b), d($n, $b), e($b), u($n, $b), copied($n, $b), pushed($n, $b)[2], keyed($n, $b)["k"], passed($n, $b), pick($n, $b), capture($n, $b), (new C())->m($n, $b), $g($n, $b)] as $v) { echo is_float($v) && $v > 4.6E+19 ? "f" : "BAD"; }
$x = 5; $y = 0; for ($i = 0; $i < $n; $i++) { $y = $x; $x = $x * $b; } var_dump($y);
"#,
        "fffffffffffffloat(4.611686018427388E+19)\n",
    );
}

/// Values carried between locals overflow where PHP does, and stay integers until then.
#[test]
fn test_overflowed_accumulators_match_php() {
    assert_clean(
        r#"<?php
function fib(int $n) { $a = 0; $b = 1; for ($i = 0; $i < $n; $i++) { $t = $a + $b; $a = $b; $b = $t; } return $a; }
function fact(int $n) { $r = 1; $i = 2; while ($i <= $n) { $r *= $i; $i++; } return $r; }
function power(int $b, int $m) { $x = 1; while (true) { if ($x > $m) { return $x; } $x = $x * $b; } }
var_dump(fib($argc + 89), fib($argc + 99), fact($argc + 19), fact($argc + 24), power($argc + 9, 5000), power($argc + 9, PHP_INT_MAX));
"#,
        "int(2880067194370816120)\nfloat(3.54224848179262E+20)\nint(2432902008176640000)\nfloat(1.5511210043330986E+25)\nint(10000)\nfloat(1.0E+19)\n",
    );
}

/// A counter that leaves the integer range is a float where a later read or the exit can see it.
#[test]
fn test_overflow_past_a_loop_bound_matches_php() {
    assert_clean(
        r#"<?php
function past(int $i, int $n) { while ($i < $n) { $i += 5; } return $i; }
function inclusive(int $i, int $n) { $seen = 0; while ($i <= $n) { if ($seen == 1) { return $i; } $seen++; $i++; } return "exit"; }
function wide(int $i, float $n) { $seen = 0; while ($i < $n) { if ($seen == 1) { return $i; } $seen++; $i++; } return "exit"; }
function down(int $i, int $n) { $seen = 0; while ($i < $n) { if ($seen == 1) { return $i; } $seen++; $i--; } return "exit"; }
function both(int $i, int $n) { $seen = 0; while ($i < $n) { if ($seen == 1) { return $i; } $seen++; if ($n > 9) { $i -= 7; } else { $i += 7; } } return "exit"; }
function moving(int $i, int $n) { $seen = 0; while ($i < $n) { if ($seen == 2) { return [$i, $n]; } $seen++; $i++; $n = $n + $n; } return "exit"; }
function early(int $i, int $n) { $last = 0; while (($last = $i) && $i < $n) { $i += 9; } return $last; }
function under(int $i, int $n) { while ($i > $n) { $i -= 5; } return $i; }
$m = PHP_INT_MAX - $argc + 1; $l = PHP_INT_MIN + $argc - 1;
var_dump(past($m - 2, $m), past(1, 9), inclusive($m, $m), wide($m, 1.0E+20), down($l, 10), both($l, 10), both(1, 9));
var_dump(moving(5, $m), early($m - 1, $m), under($l + 1, $l));
"#,
        "float(9.223372036854776E+18)\nint(11)\nfloat(9.223372036854776E+18)\nfloat(9.223372036854776E+18)\nfloat(-9.223372036854776E+18)\nfloat(-9.223372036854776E+18)\nint(8)\narray(2) {\n  [0]=>\n  int(7)\n  [1]=>\n  float(3.6893488147419103E+19)\n}\nfloat(9.223372036854776E+18)\nfloat(-9.223372036854776E+18)\n",
    );
}

/// A search that returns its counter keeps returning a raw integer when the condition ends the loop
/// before the counter could overflow, and returns a boxed number when it does not.
#[test]
fn test_bounded_loop_counters_keep_returning_raw_integers() {
    let source = r#"<?php
class Box { public int $n = 3; }
function up(array $h, int $k) { $i = 0; while ($i < count($h)) { if ($h[$i] === $k) { return $i; } $i++; } return -1; }
function step(int $n) { $i = 0; while ($i < $n) { if ($i > 5) { return $i; } $i += 2; } return -1; }
function down(int $i) { while ($i >= 0) { if ($i < 5) { return $i; } $i--; } return -1; }
function flipped(int $n, bool $go) { $i = 0; while ($go && $n > $i) { if ($i > 5) { return $i; } ++$i; } return -1; }
function member(Box $b) { $i = 0; while ($i < $b->n) { if ($i > 1) { return $i; } $i++; } return -1; }
function tail(int $n) { $i = 0; do { if ($i > 5) { return $i; } $i++; } while ($i < $n); return -1; }
function leaves(int $n, float $v) { $x = 5; $i = 0; while ($i < $n) { if ($i > 1) { $v = $x + $v; break; } $x = 6; $i++; } return $x; }
function left(int $n, int $b) { $x = 5; $i = 0; while ($i < $n) { if ($i < 1) { return $x; } $x = $x * $b; break; } return -1; }
function pair(int $n) { $i = 0; $j = 0; while ($j < $i || $i < $n) { if ($i > 5) { return $i; } $i++; $j++; } return -1; }
echo up([4, 5, 6], $argc + 5), step($argc + 9), down($argc + 9), flipped($argc + 9, true), member(new Box()), tail($argc + 9), leaves(4, 1.5), left(4, 3), pair($argc + 9);
"#;
    assert_clean(source, "264626656");
    let dir = make_cli_test_dir("elephc_bounded_loop_counters");
    let path = dir.join("main.php");
    std::fs::write(&path, source).expect("write the fixture");
    let output = elephc_cli_command(&dir).args(["--emit-ir"]).arg(&path).output().expect("run elephc");
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let ir = String::from_utf8(output.stdout).expect("textual EIR");
    let _ = std::fs::remove_dir_all(&dir);
    for (name, result) in [
        ("up", "I64"), ("step", "I64"), ("down", "I64"), ("flipped", "I64"), ("member", "I64"),
        ("tail", "I64"), ("leaves", "I64"), ("left", "I64"), ("pair", "Heap(Mixed)"),
    ] {
        let header = ir.lines().find(|line| line.contains(&format!("function {name}(")))
            .unwrap_or_else(|| panic!("no {name} in:\n{ir}"));
        assert!(header.contains(&format!("-> {result}")), "{header}");
    }
}

/// Only a store on a path to another iteration changes what the loop reads, through `break`,
/// `continue 2`, `switch`, exceptions, `finally`, nested loops, conditions, short-circuits
/// and `unset`.
#[test]
fn test_loop_store_is_judged_by_the_paths_to_another_iteration() {
    assert_clean(
        r#"<?php
function brk(int $n, float $v) { $x = 5; $y = 0; for ($i = 0; $i < $n; $i++) { $y = $x; if ($i == 1) { $x = $x + $v; break; } } return [$x, $y]; }
function over(int $n, float $v) { $x = 5; $y = 0; for ($i = 0; $i < $n; $i++) { $y = $x; $x = $x + $v; $x = 7; } return [$x, $y]; }
function boom(int $q) { if ($q > 0) { throw new Exception("b"); } return 1; }
function caught(int $n, float $v) { $x = 5; $y = 0; for ($i = 0; $i < $n; $i++) { $y = $x; try { $x = $x + $v; boom($n); $x = 1; } catch (Exception $e) { } } return [$x, $y]; }
function rethrown(int $n, float $v) { $x = 5; $y = 0; for ($i = 0; $i < $n; $i++) { $y = $x; try { $x = $x * $v; if ($n > 0) { throw new Exception("a"); } $x = 1; } catch (Exception $e) { continue; } $x = 2; } return [$x, $y]; }
function fin(int $n, float $v) { $x = 5; $y = 0; for ($i = 0; $i < $n; $i++) { $y = $x; try { if ($n > 1) { continue; } $x = 3; } finally { $x = $x + $v; } $x = 1; } return [$x, $y]; }
function nested(int $n, float $v) { $x = 5; $y = 0; for ($i = 0; $i < $n; $i++) { $y = $x; for ($j = 0; $j < $n; $j++) { $x = $x + $v; break; } } return [$x, $y]; }
function cont2(int $n, float $v) { $x = 5; $y = 0; for ($i = 0; $i < $n; $i++) { $y = $x; foreach ([1, 2] as $k) { $x = $x + $v; continue 2; } $x = 1; } return [$x, $y]; }
function sw(int $n, float $v) { $x = 5; $y = 0; for ($i = 0; $i < $n; $i++) { $y = $x; switch ($i) { case 0: $x = $x + $v; break; case 1: $x = 9; continue 2; default: $x = 1; } } return [$x, $y]; }
function cond(int $n, float $v) { $x = 5; $y = 0; $i = 0; do { $y = $x; $i++; } while (($x = $x + $v) < 100 && $i < $n); return [$x, $y]; }
function wcond(int $n, float $v) { $x = 5; $y = 0; $i = 0; while (($y = $x) && $i < $n) { $i++; $x = $x + $v; } return [$x, $y]; }
function guard(int $n, float $v) { $x = 5; while (is_int($x)) { if ($n > 9) { return 0; } $x = $x + $v; } return $x; }
function guard2(int $n, float $v) { $x = 5; $s = ""; for ($i = 0; $i < $n; $i++) { $s .= is_int($x) ? "i" : "f"; $x = $x + $v; if (is_int($x)) { continue; } } return $s; }
function eq(int $n, float $v) { $x = 5; $y = 0; for ($i = 0; $i < $n; $i++) { $y = $x; $x = $x + $v; if ($x == 7) { continue; } if ($x > 100) { continue; } return [$x, "r"]; } return [$x, $y]; }
function obrk(int $n, int $b) { $x = 5; $y = 0; for ($i = 0; $i < $n; $i++) { $y = $x; if ($i == 1) { $x = $x * $b; break; } } return [$x, $y]; }
function ocatch(int $n, int $b) { $x = 5; $y = 0; for ($i = 0; $i < $n; $i++) { $y = $x; try { $x = $x * $b; boom($n); $x = 1; } catch (Exception $e) { } } return [$x, $y]; }
function ofin(int $n, int $b) { $x = 5; $y = 0; for ($i = 0; $i < $n; $i++) { $y = $x; try { continue; } finally { $x = $x * $b; } } return [$x, $y]; }
function onest(int $n, int $b) { $x = 5; $y = 0; $i = 0; while ($i < $n) { $y = $x; $j = 0; while ($j < 1) { $x = $x * $b; $j++; } $i++; } return [$x, $y]; }
function unsetter(int $n, float $v) { $x = 5; $r = []; for ($i = 0; $i < $n; $i++) { $r[] = $x ?? "none"; unset($x); if ($i == 0) { $x = $v; } } return $r; }
function short(int $n, float $v) { $x = 5; $y = 0; for ($i = 0; $i < $n; $i++) { $y = $x; $n > 9 || ($x = $x + $v); } return [$x, $y]; }
function wshort(int $n, int $b) { $x = 5; $y = 0; $i = 0; while ($i < 1 || ($x = $x * $b)) { $y = $x; if ($i == 2) { return [$x, $y]; } $i++; } return 0; }
function arm(int $n, float $v) { $x = 5; $y = 0; for ($i = 0; $i < $n; $i++) { $y = $x; $z = match (true) { $n > 9 => 1, default => ($x = $x + $v) }; } return [$y, $z]; }
function tern(int $n, int $b) { $x = 5; $y = 0; for ($i = 0; $i < $n; $i++) { $y = $x; $z = $n > 9 ? 1 : ($x = $x * $b); } return [$y, $z]; }
function coal(int $n, ?float $q, float $v) { $x = 5; $y = 0; for ($i = 0; $i < $n; $i++) { $y = $x; $z = $q ?? ($x = $x + $v); } return [$y, $z]; }
function nul(int $n) { $x = 5; $r = []; for ($i = 0; $i < $n; $i++) { $r[] = $x; $x = null; if ($i > 5) { break; } } return $r; }
function sinc(int $n) { $x = PHP_INT_MAX; $y = 0; for ($i = 0; $i < $n; $i++) { $y = $x; $n > 9 || $x++; } return $y; }
$n = $argc + 1; $v = 1.5; $b = PHP_INT_MAX;
foreach ([brk($n, $v), over($n, $v), caught($n, $v), rethrown($n, $v), fin($n, $v), nested($n, $v), cont2($n, $v), sw($n, $v), cond($n, $v), wcond($n, $v), guard($n, $v), guard2($n, $v), eq($n, 2.0), obrk($n, $b), ocatch($n, $b), ofin($n, $b), onest($n, $b), unsetter($n + 1, $v), short($n, $v), wshort($n, $b), arm($n, $v), tern($n, $b), coal($n, null, $v), nul($n), sinc($n)] as $k => $r) { echo $k, " "; var_dump($r); }
"#,
        r#"0 array(2) {
  [0]=>
  float(6.5)
  [1]=>
  int(5)
}
1 array(2) {
  [0]=>
  int(7)
  [1]=>
  int(7)
}
2 array(2) {
  [0]=>
  float(8)
  [1]=>
  float(6.5)
}
3 array(2) {
  [0]=>
  float(11.25)
  [1]=>
  float(7.5)
}
4 array(2) {
  [0]=>
  float(8)
  [1]=>
  float(6.5)
}
5 array(2) {
  [0]=>
  float(8)
  [1]=>
  float(6.5)
}
6 array(2) {
  [0]=>
  float(8)
  [1]=>
  float(6.5)
}
7 array(2) {
  [0]=>
  int(9)
  [1]=>
  float(6.5)
}
8 array(2) {
  [0]=>
  float(8)
  [1]=>
  float(6.5)
}
9 array(2) {
  [0]=>
  float(8)
  [1]=>
  float(8)
}
10 float(6.5)
11 string(2) "if"
12 array(2) {
  [0]=>
  float(9)
  [1]=>
  string(1) "r"
}
13 array(2) {
  [0]=>
  float(4.611686018427388E+19)
  [1]=>
  int(5)
}
14 array(2) {
  [0]=>
  float(4.253529586511731E+38)
  [1]=>
  float(4.611686018427388E+19)
}
15 array(2) {
  [0]=>
  float(4.253529586511731E+38)
  [1]=>
  float(4.611686018427388E+19)
}
16 array(2) {
  [0]=>
  float(4.253529586511731E+38)
  [1]=>
  float(4.611686018427388E+19)
}
17 array(3) {
  [0]=>
  int(5)
  [1]=>
  float(1.5)
  [2]=>
  string(4) "none"
}
18 array(2) {
  [0]=>
  float(8)
  [1]=>
  float(6.5)
}
19 array(2) {
  [0]=>
  float(4.253529586511731E+38)
  [1]=>
  float(4.253529586511731E+38)
}
20 array(2) {
  [0]=>
  float(6.5)
  [1]=>
  float(8)
}
21 array(2) {
  [0]=>
  float(4.611686018427388E+19)
  [1]=>
  float(4.253529586511731E+38)
}
22 array(2) {
  [0]=>
  float(6.5)
  [1]=>
  float(8)
}
23 array(2) {
  [0]=>
  int(5)
  [1]=>
  NULL
}
24 float(9.223372036854776E+18)
"#,
    );
}
