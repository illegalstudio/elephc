//! Purpose:
//! Regression tests for the stable `O(n log n)` merge sort behind `sort()`, `rsort()` and `usort()`.
//!
//! Called from:
//! - The codegen integration test harness (`tests/codegen_tests_data.rs`).
//!
//! Key details:
//! - Exact-order fixtures take their expected output from real PHP 8.5 (`php` on the same script,
//!   with an LCG so the input does not depend on either runtime's random generator).
//! - Complexity is counted, never timed: the user comparator increments a counter and the bound
//!   is `n * ceil(log2 n)` comparisons, which an insertion or bubble sort exceeds by orders of
//!   magnitude. The large `sort()`/`rsort()` fixtures have no comparator to count, so they use
//!   sizes at which the former quadratic routines needed tens of seconds.

use crate::support::*;

/// Every target charges scratch before allocation and balances both cleanup paths.
#[test]
fn test_merge_sort_guards_scratch_across_comparisons() {
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let target = Target::parse(name).unwrap();
        let asm = elephc::codegen::generate_runtime(8_388_608, target);
        let (_, body) = asm.split_once("__rt_merge_sort:\n").unwrap();
        let (normal, unwind) = body.split_once("__rt_merge_sort_unwind:\n").expect("scratch cleanup");
        let (setup, guarded) = normal.split_once("__rt_exception_guard_owned").unwrap();
        assert!(setup.contains(&target.extern_symbol("malloc")), "{name}");
        assert!(setup.contains("__rt_merge_sort_unwind"), "{name}");
        let (passes, detached) = guarded.split_once("__rt_exception_unguard_owned").unwrap();
        assert!(passes.contains("__rt_merge_sort_pass:"), "{name}");
        assert!(passes.contains("__rt_merge_sort_copy_end:"), "{name}");
        let free = target.extern_symbol("free");
        let (call, jump) = if name == "linux-x86_64" { ("call", "jmp") } else { ("bl", "b") };
        assert!(detached.contains(&format!("{call} {free}\n")), "{name}");
        let charge = target.extern_symbol("elephc_memory_charge");
        let release = target.extern_symbol("elephc_memory_release");
        let (_, allocation) = setup.split_once(&format!("{call} {charge}\n")).expect("charge before malloc");
        let (_, failure) = allocation.split_once(&format!("{call} {}\n", target.extern_symbol("malloc"))).unwrap();
        assert!(failure.contains(&format!("{call} {release}\n")), "{name}");
        assert!(detached.contains(&format!("{call} {release}\n")), "{name}");
        let (cleanup, _) = unwind.split_once(&format!("{jump} {release}\n")).expect("unwind refund");
        assert!(cleanup.contains(&format!("{call} {free}\n")), "{name}");
    }
}

/// Exact order of `sort`/`rsort`/`usort` results, stability, numeric strings, thrown comparators
/// and inconsistent comparators, byte for byte against PHP 8.5.
#[test]
fn test_sort_family_matches_php_order_and_stability() {
    let out = compile_and_run(
        r#"<?php
function nxt(int $x): int { return ($x * 1103515245 + 12345) % 2147483648; }
$seed = 12345 * $argc;
$pairs = [];
for ($i = 0; $i < 40; $i++) { $seed = nxt($seed); $pairs[] = ($seed % 5) * 1000 + $i; }
usort($pairs, fn($a, $b) => intdiv($a, 1000) <=> intdiv($b, 1000));
echo implode(",", $pairs), "\n";
usort($pairs, fn($a, $b) => $b <=> $a);
echo implode(",", $pairs), "\n";
$ints = [];
for ($i = 0; $i < 25; $i++) { $seed = nxt($seed); $ints[] = $seed % 100 - 50; }
$a = $ints; sort($a); echo implode(",", $a), "\n";
$a = $ints; rsort($a); echo implode(",", $a), "\n";
$nums = ["10", "9", "1e1", "010", "9.0", "0", "00", " 5", "-3", "-03", "1e2", "100", "99", "26", ".5", "0.5", "5", "10", "1e1"];
$a = $nums; sort($a); echo implode("|", $a), "\n";
$a = $nums; rsort($a); echo implode("|", $a), "\n";
$words = ["pear", "Apple", "apple", "fig", "", "banana", "Banana", "kiwi", "fig", "apple2", "apple10"];
$a = $words; sort($a); echo implode("|", $a), "\n";
$a = $words; rsort($a); echo implode("|", $a), "\n";
$a = $words; usort($a, fn($x, $y) => strlen($x) <=> strlen($y)); echo implode("|", $a), "\n";
$a = $words; usort($a, fn($x, $y) => strcmp($y, $x)); echo implode("|", $a), "\n";
class P { public function __construct(public int $k, public int $id) {} }
$objs = [];
for ($i = 0; $i < 30; $i++) { $seed = nxt($seed); $objs[] = new P($seed % 4, $i); }
usort($objs, fn(P $x, P $y) => $x->k <=> $y->k);
$out = [];
foreach ($objs as $o) { $out[] = $o->k . ":" . $o->id; }
echo implode(",", $out), "\n";
$q = [5, 3, 9, 1];
try { usort($q, function ($x, $y) { throw new Exception("boom"); }); } catch (Exception $ex) { echo $ex->getMessage(), " ", implode(",", $q), "\n"; }
$s = ["b", "a", "d", "c"];
try { usort($s, function ($x, $y) { throw new Exception("boom2"); }); } catch (Exception $ex) { echo $ex->getMessage(), " ", implode(",", $s), "\n"; }
$q = range(1, 40);
usort($q, fn($x, $y) => 1); sort($q); echo count($q), ":", array_sum($q), "\n";
usort($q, fn($x, $y) => -1); sort($q); echo count($q), ":", array_sum($q), "\n";
usort($q, fn($x, $y) => 0); echo implode(",", array_slice($q, 0, 5)), "\n";
$empty = []; usort($empty, fn($x, $y) => 0); sort($empty); echo count($empty), "\n";
$one = [7]; usort($one, fn($x, $y) => 0); rsort($one); echo $one[0], "\n";
"#,
    );
    assert_eq!(
        out,
        "1,8,15,18,21,24,27,29,30,1000,1013,1016,1019,1026,1034,1038,2006,2009,2011,2012,2017,2020,2025,2037,3003,3004,3007,3014,3023,3031,3033,4002,4005,4010,4022,4028,4032,4035,4036,4039\n\
4039,4036,4035,4032,4028,4022,4010,4005,4002,3033,3031,3023,3014,3007,3004,3003,2037,2025,2020,2017,2012,2011,2009,2006,1038,1034,1026,1019,1016,1013,1000,30,29,27,24,21,18,15,8,1\n\
-48,-45,-42,-41,-40,-38,-31,-28,-27,-23,-23,-22,-20,-18,-9,1,7,7,22,25,26,32,36,40,47\n\
47,40,36,32,26,25,22,7,7,1,-9,-18,-20,-22,-23,-23,-27,-28,-31,-38,-40,-41,-42,-45,-48\n\
-3|-03|0|00|.5|0.5| 5|5|9|9.0|10|1e1|010|10|1e1|26|99|1e2|100\n\
1e2|100|99|26|10|1e1|010|10|1e1|9|9.0| 5|5|.5|0.5|0|00|-3|-03\n\
|Apple|Banana|apple|apple10|apple2|banana|fig|fig|kiwi|pear\n\
pear|kiwi|fig|fig|banana|apple2|apple10|apple|Banana|Apple|\n\
|fig|fig|pear|kiwi|Apple|apple|banana|Banana|apple2|apple10\n\
pear|kiwi|fig|fig|banana|apple2|apple10|apple|Banana|Apple|\n\
0:1,0:5,0:9,0:13,0:17,0:21,0:25,0:29,1:2,1:6,1:10,1:14,1:18,1:22,1:26,2:3,2:7,2:11,2:15,2:19,2:23,2:27,3:0,3:4,3:8,3:12,3:16,3:20,3:24,3:28\n\
boom 5,3,9,1\n\
boom2 b,a,d,c\n\
40:820\n\
40:820\n\
1,2,3,4,5\n\
0\n\
7\n"
    );
}

/// The comparator is called at most `n * ceil(log2 n)` times whatever the input order, so sorted,
/// reversed, all-equal and random arrays of 20,000 elements need no more than 300,000 calls where
/// the former bubble sort needed up to 200,000,000. Counted, never timed.
#[test]
fn test_usort_comparator_calls_stay_within_n_log_n() {
    let out = compile_and_run(
        r#"<?php
function nxt(int $x): int { return ($x * 1103515245 + 12345) % 2147483648; }
function run(string $label, array $a): void {
    $calls = 0;
    usort($a, function ($x, $y) use (&$calls) { $calls++; return $x <=> $y; });
    $n = count($a);
    $bound = $n * (int)ceil(log($n, 2));
    $sorted = true;
    for ($i = 1; $i < $n; $i++) { if ($a[$i - 1] > $a[$i]) { $sorted = false; } }
    echo $label, ":", $calls <= $bound ? "within" : "OVER($calls)", ":", $sorted ? "sorted" : "UNSORTED", "\n";
}
$seed = 99 * $argc;
$random = []; $sorted = []; $reversed = []; $equal = [];
for ($i = 0; $i < 20000; $i++) {
    $seed = nxt($seed);
    $random[] = $seed % 1000000;
    $sorted[] = $i;
    $reversed[] = 20000 - $i;
    $equal[] = 3;
}
run("random", $random);
run("sorted", $sorted);
run("reversed", $reversed);
run("equal", $equal);
"#,
    );
    assert_eq!(
        out,
        "random:within:sorted\nsorted:within:sorted\nreversed:within:sorted\nequal:within:sorted\n"
    );
}

/// `sort()` and `rsort()` of 50,000 integers and 20,000 strings finish and are ordered (sizes
/// that fit the 8 MiB heap the test harness gives programs). The insertion sort they used before
/// was quadratic here too (36 seconds for 300,000 integers, 55 seconds for 100,000 strings); the
/// comparison-count bound lives in `test_usort_comparator_calls_stay_within_n_log_n`.
#[test]
fn test_sort_and_rsort_scale_to_large_arrays() {
    let out = compile_and_run(
        r#"<?php
function nxt(int $x): int { return ($x * 1103515245 + 12345) % 2147483648; }
$seed = 7 * $argc;
$ints = []; $reversed = []; $strs = [];
for ($i = 0; $i < 50000; $i++) { $seed = nxt($seed); $ints[] = $seed % 1000000; $reversed[] = 50000 - $i; }
for ($i = 0; $i < 20000; $i++) { $seed = nxt($seed); $strs[] = "k" . ($seed % 100000); }
$a = $ints; sort($a);
$ok = true;
for ($i = 1; $i < 50000; $i++) { if ($a[$i - 1] > $a[$i]) { $ok = false; } }
echo "sort:", $ok ? "ok" : "BAD", ":", array_sum($a) === array_sum($ints) ? "same" : "LOST", "\n";
$a = $ints; rsort($a);
$ok = true;
for ($i = 1; $i < 50000; $i++) { if ($a[$i - 1] < $a[$i]) { $ok = false; } }
echo "rsort:", $ok ? "ok" : "BAD", "\n";
$a = $reversed; sort($a);
echo "reversed:", $a[0], ",", $a[49999], "\n";
$b = $strs; sort($b);
$ok = true;
for ($i = 1; $i < 20000; $i++) { if (strcmp($b[$i - 1], $b[$i]) > 0) { $ok = false; } }
echo "strings:", $ok ? "ok" : "BAD", ":", count($b), "\n";
$b = $strs; rsort($b);
$ok = true;
for ($i = 1; $i < 20000; $i++) { if (strcmp($b[$i - 1], $b[$i]) < 0) { $ok = false; } }
echo "rstrings:", $ok ? "ok" : "BAD", "\n";
"#,
    );
    assert_eq!(
        out,
        "sort:ok:same\nrsort:ok\nreversed:1,50000\nstrings:ok:20000\nrstrings:ok\n"
    );
}
