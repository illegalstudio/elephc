//! Purpose:
//! Verifies that integer arithmetic that overflows to a float in one loop iteration is read as that
//! float by a later one, and that counters which cannot overflow stay raw integers.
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
function pair(int $n) { $i = 0; $j = 0; while ($j < $i || $i < $n) { if ($i > 5) { return $i; } $i++; $j++; } return -1; }
echo up([4, 5, 6], $argc + 5), step($argc + 9), down($argc + 9), flipped($argc + 9, true), member(new Box()), tail($argc + 9), pair($argc + 9);
"#;
    assert_clean(source, "2646266");
    let dir = make_cli_test_dir("elephc_bounded_loop_counters");
    let path = dir.join("main.php");
    std::fs::write(&path, source).expect("write the fixture");
    let output = elephc_cli_command(&dir).args(["--emit-ir"]).arg(&path).output().expect("run elephc");
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let ir = String::from_utf8(output.stdout).expect("textual EIR");
    let _ = std::fs::remove_dir_all(&dir);
    for (name, result) in [
        ("up", "I64"), ("step", "I64"), ("down", "I64"), ("flipped", "I64"), ("member", "I64"),
        ("tail", "I64"), ("pair", "Heap(Mixed)"),
    ] {
        let header = ir.lines().find(|line| line.contains(&format!("function {name}(")))
            .unwrap_or_else(|| panic!("no {name} in:\n{ir}"));
        assert!(header.contains(&format!("-> {result}")), "{header}");
    }
}
