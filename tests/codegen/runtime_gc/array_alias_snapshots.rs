//! Purpose:
//! Regression tests for arrays that user code modifies while elephc reads them: an element
//! read whose subscript writes the receiver, a by-value `foreach` over a referenced array, and
//! a user sort whose comparator writes the sorted array by reference.
//!
//! Called from:
//! - The runtime GC codegen integration suite (`codegen_tests_runtime`).
//!
//! Key details:
//! - Each fixture is compared with the output of PHP 8.5 and must end with a clean heap-debug
//!   leak summary: the original bugs read freed cells, wrote into freed storage, or released an
//!   element once too often.
//! - Issues #2776 (element reads), #2839 (by-value foreach) and #2768 (user sorts).

use crate::support::*;

/// Runs `source` under `--heap-debug` and asserts its stdout and a clean leak summary.
fn assert_clean(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected, "{}", out.stderr);
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "{}",
        out.stderr
    );
}

/// `$m[f($m)]` reads `$m` after the subscript ran, for a boxed top-level local, a typed local
/// inside a function, a string key built by the callee, and a nested receiver (#2776).
#[test]
fn test_dimension_read_fetches_local_receiver_after_by_ref_subscript() {
    assert_clean(
        r#"<?php
function k(array &$m): int { $m[1] = "SECRET"; return 3; }
$m = ["a", "b", "c", "d"];
echo $m[k($m)], "|";
function k2(array &$m): int { $m[1] = "nine"; return 1; }
function local_read() { $m = ["a", "b"]; return $m[k2($m)]; }
echo local_read(), "|";
function sk(array &$m): string { $m = ["k" . "ey" => str_repeat("v", 3)]; return "k" . "ey"; }
$h = ["old" => "x"];
echo $h[sk($h)], "|";
function nk(array &$z): int { $z[1][0] = 7; return 0; }
$z = [[1, 2], [3, 4]];
echo $z[1][nk($z)], "|";
$n = ["a" => ["a" => "old", "b" => "x"]];
echo $n["a"][($n = ["a" => ["a" => "new"]]) ? "a" : "b"];
"#,
        "d|nine|vvv|7|new",
    );
}

/// Property and static-property receivers are fetched after a subscript that sets them, which
/// is the lazy-loading `$this->cache[$this->load($k)]` pattern (#2776).
#[test]
fn test_dimension_read_fetches_property_receiver_after_subscript() {
    assert_clean(
        r#"<?php
class Cache {
    private array $c = [];
    function load(string $k): string { $this->c[$k] = "v-" . $k; return $k; }
    function get(string $k): string { return $this->c[$this->load($k)]; }
}
echo (new Cache)->get("a"), "|";
class Grid {
    public array $m = [[1, 2]];
    function k(): int { $this->m[0][1] = 9; return 1; }
    function read(): int { return $this->m[0][$this->k()]; }
}
echo (new Grid)->read(), "|";
class Registry {
    public static array $m = [1, 2];
    static function k(): int { self::$m[1] = 5; return 1; }
}
echo Registry::$m[Registry::k()];
"#,
        "v-a|9|5",
    );
}

/// `isset()` and `??` over `$m[f($m)]` probe the array the subscript left, and a subscript that
/// throws after replacing the receiver releases what it staged (#2776).
#[test]
fn test_silent_dimension_reads_fetch_receiver_after_subscript() {
    assert_clean(
        r#"<?php
function add5(array &$m): int { $m[5] = 1; return 5; }
$q = [1];
echo isset($q[add5($q)]) ? "set" : "unset", "|";
$q = [1];
echo $q[add5($q)] ?? "dflt", "|";
class Lazy {
    public array $items = [];
    public int $n = 0;
    function key(): string { $this->items["k" . $this->n] = "item" . $this->n; return "k" . $this->n; }
    function get(): string { $this->n++; return $this->items[$this->key()] ?? "miss"; }
}
$lazy = new Lazy;
for ($i = 0; $i < 3; $i++) { echo $lazy->get(), ","; }
function thr(array &$m): int { $m = [str_repeat("x", 2)]; throw new Exception("e"); }
$t = [1];
try { echo $t[thr($t)]; } catch (Exception $e) { echo "caught ", count($t), " ", $t[0]; }
"#,
        "set|1|item1,item2,item3,caught 1 xx",
    );
}

/// A by-value `foreach` over a referenced array iterates the array as it was when the loop
/// started, whichever name the body shifts, pops or replaces it through (#2839).
#[test]
fn test_by_value_foreach_over_reference_iterates_snapshot() {
    assert_clean(
        r#"<?php
$a = [1, 2, 3, 4];
$r = &$a;
foreach ($r as $v) { echo $v; array_shift($r); }
echo ":", count($a), "|";
$a = [1, 2, 3, 4];
$r = &$a;
foreach ($a as $v) { echo $v; array_splice($r, 0, 1); }
echo ":", count($a), "|";
function shift_param(array &$s) {
    foreach ($s as $v) { echo $v; array_shift($s); }
    echo ":", count($s), "|";
}
$a = [1, 2, 3, 4];
shift_param($a);
function pop_param(array &$s) {
    foreach ($s as $v) { echo $v; array_pop($s); }
    echo ":", count($s), "|";
}
$a = [1, 2, 3, 4];
pop_param($a);
$h = ["x" => "a", "y" => "b"];
$hr = &$h;
foreach ($hr as $k => $v) { echo $k, $v; $h = []; }
echo ":", count($h), "|";
$g = [1, 2, 3];
function via_global() {
    global $g;
    foreach ($g as $v) { echo $v; array_shift($g); }
    echo ":", count($g);
}
via_global();
"#,
        "1234:0|1234:0|1234:0|1234:0|xayb:0|123:0",
    );
}

/// A by-value loop over a reference that leaves through `return`, `break` or a throw releases
/// the reference the loop took on its snapshot (#2839).
#[test]
fn test_by_value_foreach_over_reference_releases_snapshot_on_every_exit() {
    assert_clean(
        r#"<?php
function early(array &$s) {
    foreach ($s as $k => $v) { if ($v == 3) return $k; array_shift($s); }
    return -1;
}
$a = [1, 2, 3, 4];
echo early($a), ":", count($a), "|";
function stop(array &$s) {
    foreach ($s as $v) { echo $v; $s = ["x"]; if ($v == 2) break; }
    echo ":", count($s), "|";
}
$a = [1, 2, 3];
stop($a);
function fail(array &$s) {
    foreach ($s as $v) { array_shift($s); if ($v == 2) throw new Exception("t" . $v); }
}
$a = [1, 2, 3];
try { fail($a); } catch (Exception $e) { echo $e->getMessage(), ":", count($a); }
"#,
        "2:2|12:1|t2:1",
    );
}

/// A comparator that appends to, replaces or unsets entries of the array it sorts by reference
/// cannot change the sort, and the sorted copy replaces whatever it left (#2768).
#[test]
fn test_user_sorts_sort_a_copy_when_comparator_writes_array_by_reference() {
    assert_clean(
        r#"<?php
$a = [3, 1, 2];
usort($a, function ($x, $y) use (&$a) { $a[] = 0; return $x <=> $y; });
echo implode(",", $a), "|";
$d = ["s3", "s1", "s2", "s5", "s4"];
usort($d, function ($x, $y) use (&$d) {
    $d[0] = "q" . strlen($x);
    for ($i = 0; $i < 20; $i++) { $d[] = "pad" . $i; }
    return strcmp($x, $y);
});
echo implode(",", $d), "|";
$c = [5 => 1, 3 => 2, 9 => 3];
uksort($c, function ($x, $y) use (&$c) { $c = []; return $x <=> $y; });
echo json_encode($c), "|";
$b = ["c" => 3, "a" => 1, "b" => 2];
uasort($b, function ($x, $y) use (&$b) { $b["n" . count($b)] = 7; unset($b["a"]); return $x <=> $y; });
echo json_encode($b), "|";
$g = [5, 3, 9, 1];
function cmpg($x, $y) { global $g; $g[] = 100; $g = array_slice($g, 1); return $x <=> $y; }
function sortg() { global $g; usort($g, 'cmpg'); echo implode(",", $g); }
sortg();
"#,
        "1,2,3|s1,s2,s3,s4,s5|{\"3\":2,\"5\":1,\"9\":3}|{\"a\":1,\"b\":2,\"c\":3}|1,3,5,9",
    );
}
