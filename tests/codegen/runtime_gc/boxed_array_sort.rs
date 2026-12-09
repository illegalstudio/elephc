//! Purpose:
//! Covers scalar sorting through declared PHP array parameters and references.
//!
//! Called from:
//! - The runtime GC codegen integration module.
//!
//! Key details:
//! - Sorting normalizes boxed layouts, reindexes keys and preserves COW aliases and payload owners.

use crate::support::*;

/// Both directions sort boxed lists and maps independently of aliases with a clean heap.
#[test]
fn test_boxed_array_sort_reindexes_keys_and_preserves_aliases() {
    let out = compile_and_run_with_heap_debug(r#"<?php
function ascending(array &$values): void { sort($values); }
function descending(array &$values): void { rsort($values); }
function sortedCopy(array $values): array { sort($values); return $values; }
$list = [3, 1, 2];
$alias = $list;
ascending($list);
echo implode(",", $list), "|", implode(",", $alias), "|";
$map = ["last" => 3, 7 => 1, "middle" => 2];
$mapAlias = $map;
descending($map);
echo implode(",", array_keys($map)), ":", implode(",", $map), "|";
echo implode(",", array_keys($mapAlias)), ":", implode(",", $mapAlias), "|";
$copy = sortedCopy($mapAlias);
echo implode(",", $copy), "|", implode(",", $mapAlias), "|";
$empty = [];
ascending($empty);
descending($empty);
echo count($empty);
unset($list, $alias, $map, $mapAlias, $copy, $empty);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "1,2,3|3,1,2|0,1,2:3,2,1|last,7,middle:3,1,2|1,2,3|3,1,2|0", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// String and float layouts retain their values and tags when converted into sortable Mixed slots.
#[test]
fn test_boxed_array_sort_string_float_and_mixed_scalar_ownership() {
    let out = compile_and_run_with_heap_debug(r#"<?php
function ascending(array &$values): void { sort($values); }
function descending(array &$values): void { rsort($values); }
$words = [str_repeat("z", 3), str_repeat("a", 3), str_repeat("m", 3)];
$alias = $words;
ascending($words);
echo implode(",", $words), "|", implode(",", $alias), "|";
$floats = [1.25, 3.5, 2.25];
descending($floats);
echo implode(",", $floats), ":", gettype($floats[0]), "|";
$mixed = [10, "9", 2];
ascending($mixed);
echo $mixed[0], ":", gettype($mixed[0]), ",", $mixed[1], ":", gettype($mixed[1]), ",", $mixed[2], "|";
descending($mixed);
echo implode(",", $mixed);
unset($words, $alias, $floats, $mixed);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "aaa,mmm,zzz|zzz,aaa,mmm|3.5,2.25,1.25:double|2:integer,9:string,10|10,9,2", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Declared arrays of non-scalar values sort like php: elements compare as arrays, element by
/// element. The compiler once refused this (`sorting Mixed arrays containing non-scalar values is
/// not supported`), a restriction php does not have; php 8.5 prints `[[1],[2]]` for `sort` and
/// `[[2],[1]]` for `rsort` of `[[2], [1]]`.
#[test]
fn test_boxed_array_sort_keeps_non_scalar_guard() {
    let out = compile_and_run_with_heap_debug(r#"<?php
function guardedSort(array &$values): void { sort($values); }
function guardedRsort(array &$values): void { rsort($values); }
$values = [[2], [1]];
guardedSort($values);
echo json_encode($values), "|";
$values = [[2], [1]];
guardedRsort($values);
echo json_encode($values), "\n";
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "[[1],[2]]|[[2],[1]]\n", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A reindexing hash sort on a Mixed-widened local publishes its receiver ONCE and keeps the heap clean.
///
/// `$h` starts as an empty list and is promoted to a hash by its first string-key write, so its
/// frame slot is boxed Mixed and `sort()` reaches `lower_hash_reindexing_sort` through an unboxed
/// load that lowering releases after the call. That lowering used to publish the split table
/// right after `__rt_hash_ensure_unique` and then publish the rebuilt table: on this slot each
/// publish allocates a retaining box, and nothing retired the first one — the box, the split
/// table and its entries leaked once per call (five blocks here). The split table is now only
/// the copy source, and the rebuilt table is the single publish. Reviewed on #893. The keys
/// are deliberately not read back: after the reindexing sort they are ints while the checker
/// still types them as strings, which is a separate defect (#1072).
#[test]
fn test_boxed_hash_reindexing_sort_publishes_once_on_a_mixed_widened_local() {
    let out = compile_and_run_with_heap_debug(r#"<?php
$ints = "";
$strings = "";
for ($i = 0; $i < 5; $i++) {
    $h = [];
    $h["b"] = 2; $h["a"] = 1; $h["c"] = 3;
    sort($h);
    $ints = implode(",", $h) . ":" . count($h);
    $s = [];
    $s["b"] = "y"; $s["a"] = "x"; $s["c"] = "z";
    rsort($s);
    $strings = implode(",", $s) . ":" . count($s);
}
echo $ints, "|", $strings;
eval('echo "|e";');
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "1,2,3:3|z,y,x:3|e", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}


/// A concrete Mixed-valued hash reorders descending, renumbers keys, keeps a copied alias intact,
/// and releases every owner.
#[test]
fn test_core_concrete_mixed_hash_rsort_renumbers_and_balances() {
    let out = compile_and_run_with_heap_debug(r#"<?php
for ($i = 0; $i < 4; $i++) {
    $items = ["x" => 1, "y" => str_repeat('s', 12), "z" => 3];
    $copy = $items;
    rsort($items);
    echo $items[0], '|', strlen($items[1]), '|', $items[2], '|', count($copy), '|';
    unset($items, $copy);
}
echo 'done';
"#);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "ssssssssssss|1|1|3|".repeat(4) + "done", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// usort over a by-reference array, a typed property and a string list that each share storage
/// with a copy sorts only its own array (the working copy separates on its first write, which
/// replaced the old explicit `__rt_array_ensure_unique` call at the call site) and leaves a clean
/// heap. Expected stdout is `php -n` output for the same program.
#[test]
fn test_usort_over_a_shared_array_leaves_the_copy_untouched_and_balances() {
    let out = compile_and_run_with_heap_debug(r#"<?php
function sortIt(array &$items): void { usort($items, fn(int $a, int $b): int => $a <=> $b); }
$a = [3, 1, 2];
$copy = $a;
sortIt($a);
echo implode(',', $a), '|', implode(',', $copy), "\n";
class Bag { public array $items = [5, 4, 6]; }
$bag = new Bag();
$snap = $bag->items;
usort($bag->items, fn(int $x, int $y): int => $x <=> $y);
echo implode(',', $bag->items), '|', implode(',', $snap), "\n";
$s = ['b', 'c', 'a'];
$t = $s;
usort($s, fn(string $x, string $y): int => strcmp($x, $y));
echo implode(',', $s), '|', implode(',', $t), "\n";
"#);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "1,2,3|3,1,2\n4,5,6|5,4,6\na,b,c|b,c,a\n", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A `string &$text` parameter assigned a mixed value, written by offset and read back through
/// the caller's reference (including a second reference to the same variable) keeps php's value
/// and leaves a clean heap. This is the source-level behaviour the hand-built layout probe in
/// `codegen::lower_inst::reference_payloads` protects, now that the checker widens such a
/// parameter to a boxed cell. Expected stdout is `php -n` output.
#[test]
fn test_widened_by_ref_string_write_reads_back_through_the_reference_and_balances() {
    let out = compile_and_run_with_heap_debug(r#"<?php
function mutate(string &$text, mixed $replacement): void {
    $text = $replacement; $text[0] = 'Z'; unset($text);
}
$s = "hello";
mutate($s, "world");
echo $s, "\n";
$t = "abc";
$r = &$t;
mutate($r, "xyz");
echo $t, '|', $r, "\n";
function widen(string &$text, mixed $replacement): void {
    $text = $replacement; $text .= "!"; $text[1] = 'Q';
}
$u = "a"; widen($u, "bcd"); echo $u, "\n";
"#);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "Zorld\nZyz|Zyz\nbQd!\n", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A widened `string &$text` parameter written through a `=&`-bound local, a property reference,
/// an element reference, a static property and a nullable variant reads back as php does, with a
/// clean heap. Each caller shape reaches the string writeback of `plan_ref_arg_writebacks`
/// (`emit_string_ref_writeback`) or the direct cell paths. Expected stdout is `php -n` output.
#[test]
fn test_string_by_ref_writeback_covers_every_reference_shape_and_balances() {
    let out = compile_and_run_with_heap_debug(r#"<?php
function mutate(string &$text, mixed $replacement): void {
    $text = $replacement; $text[0] = 'Z';
}
class Holder { public string $p = "prop"; public static string $sp = "stat"; }
$h = new Holder();
$q = &$h->p;
mutate($q, "qrs");
echo $h->p, '|', $q, "\n";
mutate($h->p, "direct");
echo $h->p, "\n";
$arr = ["aa", "bb"];
$e = &$arr[1];
mutate($e, "cde");
echo $arr[1], '|', $e, "\n";
mutate($arr[0], "fgh");
echo implode(',', $arr), "\n";
mutate(Holder::$sp, "sta");
echo Holder::$sp, "\n";
$t = "abc";
$r = &$t;
mutate($r, "xyz");
echo $t, '|', $r, "\n";
function mutateN(?string &$text, mixed $replacement): void { $text = $replacement; }
$m = "x"; $mr = &$m;
mutateN($mr, null);
var_dump($m);
$k = null; $kr = &$k;
mutateN($kr, "set");
var_dump($k);
"#);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        "Zrs|Zrs\nZirect\nZde|Zde\nZgh,Zde\nZta\nZyz|Zyz\nNULL\nstring(3) \"set\"\n",
        "{}", out.stderr
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
