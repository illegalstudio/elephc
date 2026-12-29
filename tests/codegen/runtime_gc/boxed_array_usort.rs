//! Purpose:
//! Verifies boxed user-sort receivers, comparator evaluation and exceptional ownership cleanup.
//!
//! Called from:
//! - The runtime GC codegen integration suite.
//!
//! Key details:
//! - Declared array returns and properties force the PHP boxed storage boundary.
//! - Both normal and tagged execution must preserve value copies and reference write-back.

use crate::support::*;

/// A temporary callback passed through a user function is retired before its caller's catch.
#[test]
fn test_user_call_temporary_callback_unwind_retires_captures() {
    let source = r#"<?php
class TemporaryCallbackOwner { public function __destruct() { echo "released|"; } }
function temporaryThrowingCallback(): callable {
    $owner = new TemporaryCallbackOwner();
    return function() use ($owner): void { throw new Exception("stop"); };
}
function runTemporaryCallback(callable $callback): void { $callback(); }
function keepTemporaryCallback(callable $callback): callable { return $callback; }
try { runTemporaryCallback(temporaryThrowingCallback()); }
catch (Exception $error) { echo "caught|"; unset($error); }
$kept = keepTemporaryCallback(temporaryThrowingCallback());
try { runTemporaryCallback($kept); }
catch (Exception $error) { echo "kept|"; unset($error); }
unset($kept);
"#;
    assert_clean_sort(source, "released|caught|kept|released|");
}

/// Runtime-selected sort descriptors share the direct boxed-array copy and exceptional publication.
#[test]
fn test_core_boxed_usort_opaque_descriptor_cow_and_throw_cleanup() {
    let source = r#"<?php
function dispatchBoxedSort(callable $sort, array &$items, callable $compare): void {
    $sort($items, $compare);
}
function descriptorSortValues(): array { return ['b' => 2, 'a' => 1]; }
$sort = usort(...);
$items = descriptorSortValues();
$copy = $items;
dispatchBoxedSort($sort, $items, fn(int $a, int $b): int => $a <=> $b);
echo implode(',', $items), ':', implode(',', array_keys($items)), '|', implode(',', $copy), '|';
try {
    dispatchBoxedSort($sort, $items, function(int $a, int $b) use (&$items): int {
        $items = ['replacement' => 9];
        throw new Exception('stop');
    });
} catch (Exception $error) {
    echo $error->getMessage(), '|';
    unset($error);
}
echo implode(',', $items), ':', implode(',', array_keys($items));
unset($items, $copy, $sort);
"#;
    assert_clean_sort(source, "1,2:0,1|2,1|stop|1,2:0,1");
}

/// Declared arrays keep comparator parameter declarations instead of inventing integer elements.
#[test]
fn test_core_boxed_usort_array_contract_keeps_typed_string_callback() {
    let source = r#"<?php
function sortDeclaredWords(array &$words): void {
    usort($words, fn(string $a, string $b): int => strcmp($a, $b));
}
$words = ['last' => str_repeat('z', 3), 'first' => str_repeat('a', 3)];
$copy = $words;
sortDeclaredWords($words);
echo implode(',', $words), '|', implode(',', $copy);
unset($words, $copy);
"#;
    assert_clean_sort(source, "aaa,zzz|zzz,aaa");
}

/// Capturing a property reference borrows the rooted receiver until the sort finalizer releases it.
#[test]
fn test_core_boxed_usort_property_root_keeps_receiver_alive_until_unset() {
    let source = r#"<?php
class RootedSortBag {
    public array $items = ['b' => 2, 'a' => 1];
    public function __destruct() { echo 'bag|'; }
}
$bag = new RootedSortBag();
usort($bag->items, fn(int $a, int $b): int => $a <=> $b);
echo 'sorted|', implode(',', $bag->items), '|';
unset($bag);
echo 'done';
"#;
    assert_clean_sort(source, "sorted|1,2|bag|done");
}

/// Returned arrays support empty and nonempty sorting, typed callbacks and first-class calls.
#[test]
fn test_core_boxed_usort_returned_arrays_and_callable_forms() {
    let source = r#"<?php
function boxedSortWords(): array { return ['last' => 'z', 'first' => 'a', 'middle' => 'm']; }
function emptySortWords(): array { $words = ['a']; array_pop($words); return $words; }
$words = boxedSortWords();
$copy = $words;
usort($words, fn($a, $b) => strcmp($a, $b));
echo implode(',', $words), ':', implode(',', array_keys($words)), '|';
echo implode(',', $copy), ':', implode(',', array_keys($copy)), '|';
$sort = usort(...);
$sort($words, fn(string $a, string $b): int => strcmp($b, $a));
echo implode(',', $words), '|';
$empty = emptySortWords();
usort($empty, fn($a, $b) => strcmp($a, $b));
echo count($empty), ':', implode(',', $empty);
unset($words, $copy, $sort, $empty);
"#;
    assert_clean_sort(source, "a,m,z:0,1,2|z,a,m:last,first,middle|z,m,a|0:");
}

/// Factories finish before the referenced array is copied, including named callback-first calls.
#[test]
fn test_core_boxed_usort_property_source_order_and_snapshot() {
    let source = r#"<?php
class BoxedSortBag {
    public array $items = ['old' => 'old'];
    public bool $observed = true;
    public static array $shared = ['b' => 'b', 'a' => 'a'];
}
function prepareBoxedSort(BoxedSortBag $bag): callable {
    $bag->items = ['newb' => 'b', 'newa' => 'a'];
    return function(string $a, string $b) use ($bag): int {
        if (implode(',', array_keys($bag->items)) !== 'newb,newa') { $bag->observed = false; }
        return strcmp($a, $b);
    };
}
$bag = new BoxedSortBag();
$copy = $bag->items;
usort($bag->items, prepareBoxedSort($bag));
echo implode(',', $bag->items), ':', $bag->observed ? 'T' : 'F', '|', implode(',', $copy), '|';
usort(callback: prepareBoxedSort($bag), array: $bag->items);
echo implode(',', $bag->items), ':', $bag->observed ? 'T' : 'F', '|';
$staticCopy = BoxedSortBag::$shared;
usort(BoxedSortBag::$shared, fn(string $a, string $b): int => strcmp($a, $b));
echo implode(',', BoxedSortBag::$shared), ':', implode(',', $staticCopy);
unset($bag, $copy, $staticCopy);
BoxedSortBag::$shared = [];
"#;
    assert_clean_sort(source, "a,b:T|old|a,b:T|a,b:b,a");
}

/// A comparator may replace the receiver but its sorted private snapshot is published afterwards.
#[test]
fn test_core_boxed_usort_reference_and_comparator_mutation() {
    let source = r#"<?php
function mutateDuringBoxedSort(array &$items): void {
    usort($items, function(int $a, int $b) use (&$items): int {
        $items = ['replacement' => 9];
        return $a <=> $b;
    });
}
function originalBoxedSortNumbers(): array { return ['b' => 2, 'a' => 1]; }
$items = originalBoxedSortNumbers();
$copy = $items;
$alias = &$items;
mutateDuringBoxedSort($items);
echo implode(',', $items), ':', implode(',', $alias), ':', implode(',', $copy);
unset($alias, $items, $copy);
"#;
    assert_clean_sort(source, "1,2:1,2:2,1");
}

/// Throwing comparators still publish a dense snapshot and retire callback and temporary owners.
#[test]
fn test_core_boxed_usort_throw_publishes_snapshot_without_leaks() {
    let source = r#"<?php
class ThrowingSortBag { public array $items = ['b' => 2, 'a' => 1]; }
$bag = new ThrowingSortBag();
$copy = $bag->items;
try {
    usort($bag->items, function(int $a, int $b) use ($bag): int {
        $bag->items = ['replacement' => 9];
        throw new Exception('stop');
    });
} catch (Exception $error) {
    echo $error->getMessage(), '|';
    unset($error);
}
echo count($bag->items), ':', implode(',', array_keys($bag->items)), '|';
echo implode(',', $copy), ':', implode(',', array_keys($copy));
unset($bag, $copy);
"#;
    assert_clean_sort(source, "stop|2:0,1|2,1:b,a");
}

/// An exception while constructing the comparator does not publish or retain a working snapshot.
#[test]
fn test_core_boxed_usort_factory_throw_preserves_receiver() {
    let source = r#"<?php
class FactorySortBag { public array $items = ['b' => 2, 'a' => 1]; }
function failedBoxedComparator(): callable { throw new Exception('factory'); }
$bag = new FactorySortBag();
try { usort($bag->items, failedBoxedComparator()); }
catch (Exception $error) { echo $error->getMessage(), '|'; unset($error); }
echo implode(',', array_keys($bag->items)), ':', implode(',', $bag->items);
unset($bag);
"#;
    assert_clean_sort(source, "factory|b,a:2,1");
}

/// User sorts at top level reach the symbol of a variable that some function declares `global`.
///
/// The value of such a variable never reaches the frame slot of the same name, so capturing that
/// slot as the receiver raised a false `TypeError` for every array source.
#[test]
fn test_boxed_user_sorts_reach_a_top_level_program_global() {
    let source = r#"<?php
function showGlobalSort() { global $k; echo json_encode($k), '|'; }
function inferredSortHash() { $a = [5 => 1, 7 => "b", 9 => "a"]; return $a; }
function declaredSortArray(): array { return ["x" => 1, 7 => "b", "z" => "a"]; }
$k = [1, "b"];
usort($k, fn($a, $b) => $b <=> $a); showGlobalSort(); echo count($k), '|';
$k = [1, "b", "a"];
uasort($k, fn($a, $b) => $b <=> $a); showGlobalSort();
uksort($k, fn($a, $b) => $a <=> $b); showGlobalSort();
$k = ["x" => 3, "y" => "b", 5 => 1];
$copy = $k;
usort(callback: fn($a, $b) => $b <=> $a, array: $k); showGlobalSort();
echo json_encode($copy), '|';
$k = inferredSortHash(); uasort($k, fn($a, $b) => $b <=> $a); showGlobalSort();
$k = inferredSortHash(); uksort($k, fn($a, $b) => $b <=> $a); showGlobalSort();
$k = inferredSortHash(); usort($k, fn($a, $b) => $b <=> $a); showGlobalSort();
$k = declaredSortArray(); uasort($k, fn($a, $b) => $b <=> $a); showGlobalSort();
$k = declaredSortArray(); usort($k, fn($a, $b) => $b <=> $a); showGlobalSort();
echo count($k);
"#;
    assert_clean_sort(source, concat!(
        r#"["b",1]|2|{"1":"b","2":"a","0":1}|[1,"b","a"]|"#,
        r#"["b",3,1]|{"x":3,"y":"b","5":1}|{"7":"b","9":"a","5":1}|{"9":"a","7":"b","5":1}|"#,
        r#"["b","a",1]|{"7":"b","z":"a","x":1}|["b","a",1]|3"#,
    ));
}

/// Comparators see the original global, and its sorted copy is published on return or throw.
#[test]
fn test_boxed_usort_program_global_comparator_side_effects() {
    let source = r#"<?php
function showSortedGlobal() { global $k; echo json_encode($k), '|'; }
$k = [3, "b", 1];
usort($k, function($a, $b) { global $k; if ($k !== [3, "b", 1]) { echo "moved|"; } return $b <=> $a; });
showSortedGlobal();
$k = [3, "b", 1];
usort($k, function($a, $b) { global $k; $k = [7]; return $b <=> $a; });
showSortedGlobal();
$k = [3, "b", 1];
try { usort($k, function($a, $b) { throw new Exception("stop"); }); }
catch (Exception $error) { echo $error->getMessage(), '|'; unset($error); }
showSortedGlobal();
usort($k, function($a, $b) { unset($GLOBALS["k"]); return $b <=> $a; });
echo isset($k) ? "set" : "unset";
"#;
    assert_clean_sort(source, r#"["b",3,1]|["b",3,1]|stop|[3,"b",1]|unset"#);
}

/// Checks ordinary and tagged execution while requiring balanced heap ownership on the native path.
fn assert_clean_sort(source: &str, expected: &str) {
    let (out, asm) = compile_and_run_with_heap_debug_and_asm(source);
    assert!(out.success, "stdout={:?}\nstderr={}\nGenerated user assembly:\n{}", out.stdout, out.stderr, asm);
    assert_eq!(out.stdout, expected, "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "{}\nGenerated user assembly:\n{}", out.stderr, asm);
    assert_eq!(compile_and_run_tagged(source), expected);
}

/// A throwing comparator leaves no retained receiver behind on a Mixed-widened local.
///
/// `$u` lives in a function whose locals are Mixed-widened by `eval()`, so the sort's receiver
/// is an unboxed load that lowering releases after the call, and the comparator is a static
/// first-class callable, which is the `lower_user_sort_static_callback` path. That path used to
/// republish the receiver with a RETAINING box before the helper ran the comparator: when the
/// comparator threw, the unwind skipped the EIR release and one container leaked per throw.
/// The box now takes the load's owner (balanced on the unwind path) and the retain is emitted
/// only once the helper has returned. Reviewed on #893.
#[test]
fn test_boxed_array_usort_throwing_static_comparator_leaks_nothing_on_a_mixed_widened_local() {
    let out = compile_and_run_with_heap_debug(r#"<?php
function cmpThrows(int $x, int $y): int { throw new RuntimeException("cmp"); }
function cmpOk(int $x, int $y): int { return $x <=> $y; }
function sortWidened(string $source): string {
    $u = [];
    eval($source);
    $u = [3, 1, 2];
    $caught = 0;
    try {
        usort($u, cmpThrows(...));
    } catch (RuntimeException $e) {
        $caught++;
    }
    usort($u, cmpOk(...));
    return $caught . ":" . implode(",", $u);
}
$source = 'return null; // ' . $argc;
$t = "";
for ($i = 0; $i < 5; $i++) { $t = sortWidened($source); }
echo $t;
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "1:1,2,3", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

