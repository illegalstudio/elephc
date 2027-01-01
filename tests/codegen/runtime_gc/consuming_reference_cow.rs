//! Purpose:
//! Regression tests for array_pop, array_shift and array_splice through local references
//! while a value copy still shares the array, and for sort, usort and array_unshift on a slot
//! whose reference binding may be skipped at runtime.
//!
//! Called from:
//! - `tests/codegen/runtime_gc.rs` through the native codegen harness.
//!
//! Key details:
//! - Consuming COW helpers and reference-cell publication must retire separate owners, as
//!   `unshift_reference_cow` pins for array_unshift.
//! - Copies stay readable after the split, through two-hop aliases, and when taken before the
//!   reference.
//! - A slot whose reference binding was skipped stays raw at runtime, so
//!   `prepare_consuming_storeback` must not take the ref-cell path's extra owner there.
//! - A splice replacement that grows a referenced array relocates it inside the insert, which
//!   already freed the old block, so the ref-cell publication must not retire it again.

use crate::support::compile_and_run_with_heap_debug;

/// A copy taken after the reference keeps the original array.
#[test]
fn test_pop_shift_splice_reference_cow_preserves_copy() {
    let out = compile_and_run_with_heap_debug(r#"<?php
$a = [1, 2, 3]; $ra = &$a; $ca = $a;
echo array_pop($ra), "|", implode(",", $a), "|", implode(",", $ca), "\n";
$b = [1, 2, 3]; $rb = &$b; $cb = $b;
echo array_shift($rb), "|", implode(",", $b), "|", implode(",", $cb), "\n";
$c = [1, 2, 3]; $rc = &$c; $cc = $c;
array_splice($rc, 1, 1, [7, 8]);
echo implode(",", $c), "|", implode(",", $cc), "\n";
unset($ra, $a, $rb, $b, $rc, $c);
echo implode(",", $ca), "|", implode(",", $cb), "|", implode(",", $cc), "\n";
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "3|1,2|1,2,3\n1|2,3|1,2,3\n1,7,8,3|1,2,3\n1,2,3|1,2,3|1,2,3\n");
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// Two-hop aliases and a copy taken before the reference balance ownership too.
#[test]
fn test_pop_shift_splice_reference_cow_aliases_and_early_copy() {
    let out = compile_and_run_with_heap_debug(r#"<?php
$a = [1, 2, 3]; $r1 = &$a; $r2 = &$r1; $ca = $a;
echo array_pop($r2), "|", implode(",", $a), "|", implode(",", $ca), "\n";
$b = [1, 2, 3]; $cb = $b; $rb = &$b;
echo array_shift($rb), "|", implode(",", $b), "|", implode(",", $cb), "\n";
$c = [1, 2, 3]; $cc = $c; $rc = &$c;
array_splice($rc, 0, 2);
echo implode(",", $c), "|", implode(",", $cc), "\n";
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "3|1,2|1,2,3\n1|2,3|1,2,3\n3|1,2,3\n");
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// Popping and shifting an empty referenced array leaves a clean heap.
#[test]
fn test_pop_shift_reference_cow_empty_arrays() {
    let out = compile_and_run_with_heap_debug(r#"<?php
$a = [1]; array_pop($a); $ra = &$a;
var_dump(array_pop($ra));
$b = [1]; array_shift($b); $rb = &$b; $cb = $b;
var_dump(array_shift($rb));
echo count($b), "|", count($cb), "\n";
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "NULL\nNULL\n0|0\n");
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// A reference binding skipped at runtime leaves the slot raw, so no extra owner may be taken.
#[test]
fn test_pop_shift_splice_skipped_reference_binding_leaves_clean_heap() {
    let out = compile_and_run_with_heap_debug(r#"<?php
$a = [1, 2, 3]; if ($argc > 100) { $ra = &$a; }
for ($i = 0; $i < 2; $i++) { array_pop($a); }
$b = [1, 2, 3]; if ($argc > 100) { $rb = &$b; }
for ($j = 0; $j < 2; $j++) { array_shift($b); }
$c = [1, 2, 3]; if ($argc > 100) { $rc = &$c; }
for ($k = 0; $k < 2; $k++) { array_splice($c, 0, 1, [$k]); }
echo implode(",", $a), "|", implode(",", $b), "|", implode(",", $c), "\n";
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "1|3|1,2,3\n");
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// sort on a slot whose reference binding was skipped leaves a clean heap; a taken binding
/// on the same kind of slot still keeps the copy.
#[test]
fn test_sort_skipped_reference_binding_leaves_clean_heap() {
    let out = compile_and_run_with_heap_debug(r#"<?php
$a = [3, 1, 2]; if ($argc > 100) { $ra = &$a; }
for ($i = 0; $i < 2; $i++) { sort($a); }
$b = [3, 1, 2]; if ($argc > 0) { $rb = &$b; } $cb = $b;
sort($b);
echo implode(",", $a), "|", implode(",", $b), "|", implode(",", $cb), "\n";
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "1,2,3|1,2,3|3,1,2\n");
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// usort on a slot whose reference binding was skipped leaves a clean heap; a taken binding
/// on the same kind of slot still keeps the copy.
#[test]
fn test_usort_skipped_reference_binding_leaves_clean_heap() {
    let out = compile_and_run_with_heap_debug(r#"<?php
$a = [3, 1, 2]; if ($argc > 100) { $ra = &$a; }
for ($i = 0; $i < 2; $i++) { usort($a, fn($x, $y) => $x <=> $y); }
$b = [3, 1, 2]; if ($argc > 0) { $rb = &$b; } $cb = $b;
usort($b, fn($x, $y) => $x <=> $y);
echo implode(",", $a), "|", implode(",", $b), "|", implode(",", $cb), "\n";
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "1,2,3|1,2,3|3,1,2\n");
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// array_unshift on a slot whose reference binding was skipped leaves a clean heap; a taken
/// binding on the same kind of slot still keeps the copy.
#[test]
fn test_unshift_skipped_reference_binding_leaves_clean_heap() {
    let out = compile_and_run_with_heap_debug(r#"<?php
$a = [3, 1, 2]; if ($argc > 100) { $ra = &$a; }
for ($i = 0; $i < 2; $i++) { array_unshift($a, 0); }
$b = [3, 1, 2]; if ($argc > 0) { $rb = &$b; } $cb = $b;
array_unshift($b, 9);
echo implode(",", $a), "|", implode(",", $b), "|", implode(",", $cb), "\n";
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "0,0,3,1,2|9,3,1,2|3,1,2\n");
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// Draining an array through a local reference allocates exactly as a plain local does: a
/// sole-owned array is popped, shifted and spliced in place instead of copied on every call.
#[test]
fn test_pop_shift_splice_through_reference_do_not_copy_a_sole_owner() {
    let allocs = |n: usize, reference: bool| {
        let bind = if reference { "$r = &$a;" } else { "$r = 0;" };
        let target = if reference { "$r" } else { "$a" };
        let source = format!(
            r#"<?php
$a = range(1, {n}); {bind} while ({target}) {{ array_pop({target}); }} unset($r);
$a = range(1, {n}); {bind} while ({target}) {{ array_shift({target}); }} unset($r);
$a = range(1, {n}); {bind} while ({target}) {{ array_splice({target}, 0, 1); }}
echo count($a);
"#
        );
        let out = crate::support::compile_and_run_with_gc_stats(&source);
        assert!(out.success, "{}", out.stderr);
        assert_eq!(out.stdout, "0", "{}", out.stderr);
        crate::support::parse_gc_stats(&out.stderr).0 as i128
    };
    let through_reference = allocs(40, true) - allocs(10, true);
    let plain = allocs(40, false) - allocs(10, false);
    assert_eq!(through_reference, plain, "a sole-owned array was copied through its reference");
}

/// A replacement that grows the array through a reference relocates it at most once and
/// releases the old block once, whether the cell owned the array alone or shared it.
#[test]
fn test_splice_through_reference_growing_replacement_leaves_clean_heap() {
    let out = compile_and_run_with_heap_debug(r#"<?php
function grow(array &$x): void { array_splice($x, 0, 0, range(1, 10)); }
$a = range(1, 8); $ra = &$a;
array_splice($ra, 0, 0, range(1, 10));
$b = range(1, 8); $rb = &$b; $cb = $b;
array_splice($rb, 0, 0, range(1, 10));
$c = range(1, 8);
grow($c);
$d = range(1, 8); $cd = $d;
grow($d);
echo count($a), "|", count($b), "|", count($cb), "|", count($c), "|", count($d), "|", count($cd), "\n";
echo implode(",", $a), "\n";
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "18|18|8|18|18|8\n1,2,3,4,5,6,7,8,9,10,1,2,3,4,5,6,7,8\n"
    );
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}
