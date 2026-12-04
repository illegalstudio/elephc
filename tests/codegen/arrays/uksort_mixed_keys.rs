//! Purpose:
//! Integration tests for `uksort()` over hashes whose keys are statically `mixed`.
//!
//! Called from:
//! - `cargo test` through Rust's test harness, via `arrays/mod.rs`.
//!
//! Key details:
//! - A hash with integer and string keys side by side has `mixed` keys, so its comparator takes
//!   `mixed` parameters: `__rt_hash_uksort_boxed` boxes each key per comparison and releases
//!   the boxes after the call, or at the sort's exception boundary when the comparator throws.
//! - Integer-only hashes keep the raw-key `__rt_hash_uksort` path; their fixtures guard it.
//! - Expected output is PHP 8.5's; every fixture has a `--heap-debug` twin.

use crate::support::*;

/// Integer and string keys side by side reach closure, named-function, and typed arrow comparators
/// as boxed `mixed` values, including a string-keyed hash built in a loop and a
/// comparator that keeps the keys it is handed.
#[test]
fn test_uksort_mixed_keys_box_int_and_string_keys() {
    let out = compile_and_run(UKSORT_MIXED_KEYS);
    assert_eq!(out, UKSORT_MIXED_KEYS_PHP);
}

/// The same fixture leaves no live block under heap debug.
#[test]
fn test_uksort_mixed_keys_box_int_and_string_keys_under_heap_debug() {
    let out = compile_and_run_with_heap_debug(UKSORT_MIXED_KEYS);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, UKSORT_MIXED_KEYS_PHP);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Mixed-key hashes sorted by user key comparators that see both key kinds.
const UKSORT_MIXED_KEYS: &str = r#"<?php
$h = ['b' => 1, 5 => 2, 'a' => 3, 2 => 4];
uksort($h, function ($x, $y) { return strcmp((string)$x, (string)$y); });
var_dump($h);
function cmp_keys($a, $b) { return $a <=> $b; }
$g = ['x' => 1, 3 => 2, 'c' => 3];
uksort($g, 'cmp_keys');
var_dump($g);
$e = ['z' => 1, 1 => 2];
uksort($e, fn(string|int $a, string|int $b): int => strcmp("$a", "$b"));
var_dump($e);
$seen = [];
$m = ['p' => 1, 7 => 2];
uksort($m, function ($x, $y) use (&$seen) { $seen[] = $x; $seen[] = $y; return strcmp("$x", "$y"); });
echo json_encode($m), " ", json_encode($seen), "\n";
$sk = [];
foreach ([5, 3, 11, 1] as $i) { $sk['k' . $i] = $i; }
uksort($sk, fn ($a, $b) => strcmp($a, $b));
echo implode(',', array_keys($sk)), "\n";
"#;

/// PHP 8.5 output for [`UKSORT_MIXED_KEYS`].
const UKSORT_MIXED_KEYS_PHP: &str = r#"array(4) {
  [2]=>
  int(4)
  [5]=>
  int(2)
  ["a"]=>
  int(3)
  ["b"]=>
  int(1)
}
array(3) {
  [3]=>
  int(2)
  ["c"]=>
  int(3)
  ["x"]=>
  int(1)
}
array(2) {
  [1]=>
  int(2)
  ["z"]=>
  int(1)
}
{"7":2,"p":1} ["p",7]
k1,k11,k3,k5
"#;

/// Mixed-key comparators that capture by value still receive the boxed keys before their environment.
#[test]
fn test_uksort_mixed_keys_with_captures() {
    let out = compile_and_run(UKSORT_CAPTURES);
    assert_eq!(out, UKSORT_CAPTURES_PHP);
}

/// The same fixture leaves no live block under heap debug.
#[test]
fn test_uksort_mixed_keys_with_captures_under_heap_debug() {
    let out = compile_and_run_with_heap_debug(UKSORT_CAPTURES);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, UKSORT_CAPTURES_PHP);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Mixed-key hashes sorted by capturing closures and arrow functions.
const UKSORT_CAPTURES: &str = r#"<?php
function ids() { $ids = [3, 1, 2]; $r = [$ids[0] => 'c', $ids[1] => 'a', 'k' => 'z', $ids[2] => 'b']; return $r; }
$r = ids();
uksort($r, function ($x, $y) { return strcmp((string)$x, (string)$y); });
var_dump($r);
$w = ['m' => 3, 9 => 1, 4 => 2];
$cap = 'pre';
uksort($w, fn ($x, $y) => strcmp($cap . $x, $cap . $y));
var_dump($w);
$desc = -1;
$v = ['k' => 1, 10 => 2, 'a' => 3, 2 => 4];
uksort($v, function ($x, $y) use ($desc, $cap) { return $desc * strcmp($cap . $x, $cap . $y); });
echo implode(',', array_keys($v)), "\n";
"#;

/// PHP 8.5 output for [`UKSORT_CAPTURES`].
const UKSORT_CAPTURES_PHP: &str = r#"array(4) {
  [1]=>
  string(1) "a"
  [2]=>
  string(1) "b"
  [3]=>
  string(1) "c"
  ["k"]=>
  string(1) "z"
}
array(3) {
  [4]=>
  int(2)
  [9]=>
  int(1)
  ["m"]=>
  int(3)
}
k,a,2,10
"#;

/// A throwing comparator releases both in-flight key boxes, also when a nested mixed-key `uksort()`
/// runs or throws inside the outer comparator, when the comparator reassigns its parameters, and
/// when it keeps a key before throwing.
#[test]
fn test_uksort_mixed_keys_throwing_and_nested_comparators() {
    let out = compile_and_run(UKSORT_THROWS_AND_NESTED);
    assert_eq!(out, UKSORT_THROWS_AND_NESTED_PHP);
}

/// The same fixture leaves no live block under heap debug.
#[test]
fn test_uksort_mixed_keys_throwing_and_nested_comparators_under_heap_debug() {
    let out = compile_and_run_with_heap_debug(UKSORT_THROWS_AND_NESTED);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, UKSORT_THROWS_AND_NESTED_PHP);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Throwing and nested user key comparators over mixed-key hashes.
const UKSORT_THROWS_AND_NESTED: &str = r#"<?php
$e = ['z' => 1, 1 => 2];
try { uksort($e, function ($a, $b) { throw new Exception("t"); }); } catch (Exception $x) { echo "caught ", $x->getMessage(), "\n"; }
echo json_encode($e), "\n";
$outer = ['q' => 1, 4 => 2, 'b' => 3];
$n = 0;
try {
  uksort($outer, function ($x, $y) use (&$n) {
    $inner = ['z' => 1, 2 => 2, 'y' => 3];
    uksort($inner, fn ($a, $b) => strcmp("$a", "$b"));
    echo implode(',', array_keys($inner)), "\n";
    if (++$n == 2) { throw new Exception("stop"); }
    return strcmp("$x", "$y");
  });
} catch (Exception $e) { echo $e->getMessage(), "\n"; }
$t = ['k' => 1, 3 => 2];
try { uksort($t, function ($a, $b) { $i = ['u' => 1, 1 => 2]; uksort($i, function ($c, $d) { throw new Exception("in"); }); return 0; }); } catch (Exception $e) { echo $e->getMessage(), "\n"; }
$u = ['s' => 1, 8 => 2, 'r' => 3];
uksort($u, function ($x, $y) { $i = ['w' => 1, 6 => 2]; uksort($i, fn ($c, $d) => strcmp("$c", "$d")); return strcmp("$x", "$y"); });
echo implode(',', array_keys($u)), "\n";
$r = ['d' => 1, 4 => 2, 'a' => 3, 9 => 4, 'c' => 5, 7 => 6];
uksort($r, function ($x, $y) { $o = strcmp("$x", "$y"); $x .= '!'; if (is_int($y)) { $y++; } else { $y .= 'q'; } return $o; });
echo implode(',', array_keys($r)), "\n";
$q = ['n' => 1, 6 => 2, 'b' => 3];
$kept = [];
try {
  uksort($q, function ($x, $y) use (&$kept) { $kept[] = $x; if (count($kept) == 2) { throw new Exception("kept"); } return strcmp("$x", "$y"); });
} catch (Exception $e) { echo $e->getMessage(), " ", count($kept), "\n"; }
echo "done\n";
"#;

/// PHP 8.5 output for [`UKSORT_THROWS_AND_NESTED`].
const UKSORT_THROWS_AND_NESTED_PHP: &str = r#"caught t
{"z":1,"1":2}
2,y,z
2,y,z
stop
in
8,r,s
4,7,9,a,c,d
kept 2
done
"#;

/// Integer-keyed hashes keep the raw-key comparator path: plain, capturing, typed, and throwing.
#[test]
fn test_uksort_int_keys_unchanged() {
    let out = compile_and_run(UKSORT_INT_KEYS);
    assert_eq!(out, UKSORT_INT_KEYS_PHP);
}

/// The same fixture leaves no live block under heap debug.
#[test]
fn test_uksort_int_keys_unchanged_under_heap_debug() {
    let out = compile_and_run_with_heap_debug(UKSORT_INT_KEYS);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, UKSORT_INT_KEYS_PHP);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Integer-keyed hashes sorted by user key comparators.
const UKSORT_INT_KEYS: &str = r#"<?php
$i = [3 => 'c', 1 => 'a', 2 => 'b'];
uksort($i, fn ($x, $y) => $x <=> $y);
echo json_encode($i), "\n";
$k = 10;
$i2 = [30 => 1, 5 => 2, 12 => 3];
uksort($i2, function ($x, $y) use ($k) { return ($x % $k) <=> ($y % $k); });
echo json_encode($i2), "\n";
function by_desc(int $a, int $b): int { return $b <=> $a; }
$i3 = [4 => 'x', 9 => 'y', 1 => 'z'];
uksort($i3, 'by_desc');
echo json_encode($i3), "\n";
$e = [3 => 1, 1 => 2];
try { uksort($e, function ($a, $b) { throw new Exception("t"); }); } catch (Exception $x) { echo "caught ", $x->getMessage(), "\n"; }
"#;

/// PHP 8.5 output for [`UKSORT_INT_KEYS`].
const UKSORT_INT_KEYS_PHP: &str = r#"{"1":"a","2":"b","3":"c"}
{"30":1,"12":3,"5":2}
{"9":"y","4":"x","1":"z"}
caught t
"#;
