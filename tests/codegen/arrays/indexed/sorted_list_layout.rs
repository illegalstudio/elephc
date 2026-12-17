//! Purpose:
//! Regression tests for packed lists that a key-preserving sort turns into int-keyed hashes,
//! and for the code that reads such a variable afterwards.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - The type checker decides where the list becomes a hash, so every later reader must see
//!   the hash: spreads, positional readers, returns, set operations, and renumbering mutators.
//! - A receiver whose storage other code may share keeps the packed list. Those fixtures assert
//!   the values, which match PHP, rather than the renumbered keys.

use super::*;

/// Verifies a sorted list unpacks into a variadic in iteration order.
#[test]
fn test_sorted_list_spreads_into_a_variadic_in_iteration_order() {
    let out = compile_and_run(
        r#"<?php
function joined(int ...$values) { echo implode(",", $values), "\n"; }
function listed(int ...$values) { foreach ($values as $value) { echo $value, ","; } echo "\n"; }
$a = [30, 10, 20];
asort($a);
joined(...$a);
$b = [30, 10, 20];
krsort($b);
listed(...$b);
"#,
    );
    assert_eq!(out, "10,20,30\n20,10,30,\n");
}

/// Verifies positional readers of a sorted list take its values in iteration order.
#[test]
fn test_sorted_list_feeds_positional_value_readers() {
    let out = compile_and_run(
        r#"<?php
$a = [30, 10, 20];
asort($a);
vprintf("%d %d %d\n", $a);
echo vsprintf("%d-%d-%d", $a), "\n";
echo call_user_func_array(fn($x, $y, $z) => "$x$y$z", $a), "\n";
"#,
    );
    assert_eq!(out, "10 20 30\n10-20-30\n102030\n");
}

/// Verifies `call_user_func_array` reads a mixed hash in order and keeps its references.
///
/// A sorted mixed list reaches a callee known to bind by value as its values in iteration
/// order. A hash that may hold references reaches a by-reference parameter as the entry, so
/// the write lands in the referenced variable.
#[test]
fn test_call_user_func_array_mixed_hash_keeps_order_and_references() {
    let out = compile_and_run(
        r#"<?php
function joined($p, $q, $r) { return "$p$q$r"; }
$m = [3, "x", 1];
asort($m);
echo call_user_func_array(fn($p, $q, $r) => "$p|$q|$r", $m), "\n";
echo call_user_func_array("joined", $m), "\n";
$y = 3;
$refs = [&$y];
call_user_func_array(function (&$v) { $v = 2; }, $refs);
echo $y, "\n";
$values = ["a", "b"];
$second =& $values[1];
call_user_func_array(function ($p, &$q) { $q = $p . "c"; }, $values);
echo $second, "\n";
"#,
    );
    assert_eq!(out, "1|3|x\n13x\n2\nac\n");
}

/// Verifies every callee form the descriptor invoker resolves keeps a sorted mixed list's order.
///
/// A by-value callable array, `"Class::method"`, first-class callable, invokable object,
/// tracked closure local, or ternary of by-value callees reads the values in iteration order.
/// The by-reference forms keep the hash, so their writes still reach the referenced variable.
#[test]
fn test_call_user_func_array_resolved_callees_read_a_sorted_mixed_list_in_order() {
    let out = compile_and_run(
        r#"<?php
function joined($p, $q, $r) { return "$p$q$r"; }
function bumpf(&$p, $q, $r) { $p = 9; return "f"; }
class Box {
    public function show($p, $q, $r) { return "$p|$q|$r"; }
    public function bump(&$p, $q, $r) { $p = 2; return "b"; }
    public static function stat($p, $q, $r) { return "$p/$q/$r"; }
    public static function sbump(&$p, $q, $r) { $p = 4; return "s"; }
    public function __invoke($p, $q, $r) { return "$p~$q~$r"; }
}
$obj = new Box();
$m = [3, "x", 1];
asort($m);
echo call_user_func_array(joined(...), $m), "\n";
echo call_user_func_array([$obj, "show"], $m), "\n";
echo call_user_func_array([Box::class, "stat"], $m), "\n";
echo call_user_func_array("Box::stat", $m), "\n";
echo call_user_func_array(Box::stat(...), $m), "\n";
echo call_user_func_array($obj->show(...), $m), "\n";
echo call_user_func_array($obj, $m), "\n";
$c = count($m) > 1;
echo call_user_func_array($c ? "joined" : fn($p, $q, $r) => "$p|$q|$r", $m), "\n";
$f = fn($p, $q, $r) => "$p:$q:$r";
echo call_user_func_array($f, $m), "\n";
echo call_user_func_array("joined" ?? fn($p, $q, $r) => "$p|$q|$r", $m), "\n";
$k = 1;
echo call_user_func_array(match ($k) { 1 => "joined", default => $f }, $m), "\n";
$y = 1;
$refs = [&$y, 5, 6];
echo call_user_func_array([$obj, "bump"], $refs), $y, "\n";
echo call_user_func_array([Box::class, "sbump"], $refs), $y, "\n";
echo call_user_func_array("Box::sbump", $refs), $y, "\n";
echo call_user_func_array($obj->bump(...), $refs), $y, "\n";
echo call_user_func_array("bumpf", $refs), $y, "\n";
echo call_user_func_array($c ? "joined" : "bumpf", $refs), $y, "\n";
$y = 1;
echo call_user_func_array("bumpf" ?? "joined", $refs), $y, "\n";
$y = 1;
echo call_user_func_array(match ($k) { 1 => "bumpf", default => "joined" }, $refs), $y, "\n";
"#,
    );
    assert_eq!(
        out,
        concat!(
            "13x\n1|3|x\n1/3/x\n1/3/x\n1/3/x\n1|3|x\n1~3~x\n13x\n1:3:x\n13x\n13x\n",
            "b2\ns4\ns4\nb2\nf9\n9569\nf9\nf9\n",
        )
    );
}

/// Verifies a typed by-reference parameter bound into a sorted list reads as its value.
///
/// The bind turns the hash's entries into boxed cells, so the local must read as a `mixed`
/// hash. Value-list readers then copy the values instead of the cell pointers.
#[test]
fn test_typed_reference_entry_in_a_sorted_list_reads_its_value() {
    let out = compile_and_run(
        r#"<?php
function listed(...$values) { $s = ""; foreach ($values as $v) { $s .= $v . ","; } return $s; }
function poke(int &$src) {
    $a = [30, 10, 20];
    asort($a);
    $a[0] =& $src;
    vprintf("%d,%d,%d\n", $a);
    echo vsprintf("%d-%d-%d", $a), "\n";
    echo call_user_func_array(fn($x, $y, $z) => "$x,$y,$z", $a), "\n";
    echo implode(",", array_values($a)), "\n";
    echo listed(...$a), "\n";
}
$y = 4;
poke($y);
"#,
    );
    assert_eq!(out, "10,20,4\n10-20-4\n10,20,4\n10,20,4\n10,20,4,\n");
}

/// Verifies a sorted list keeps its keys when a function returns it.
#[test]
fn test_sorted_list_keeps_its_keys_through_a_return() {
    let out = compile_and_run(
        r#"<?php
function sorted() { $a = [3, 1, 2]; asort($a); return $a; }
function typed(): array { $a = [3, 1, 2]; arsort($a); return $a; }
foreach (sorted() as $key => $value) { echo $key, "=", $value, " "; }
echo "\n";
foreach (typed() as $key => $value) { echo $key, "=", $value, " "; }
echo "\n";
"#,
    );
    assert_eq!(out, "1=1 2=2 0=3 \n0=3 2=2 1=1 \n");
}

/// Verifies set operations and merges accept a sorted list.
///
/// `array_merge()` renumbers integer keys, as PHP does. `array_diff()` and
/// `array_intersect()` keep the right values in the right order.
#[test]
fn test_sorted_list_set_operations_and_merges() {
    let out = compile_and_run(
        r#"<?php
$a = [3, 1, 2];
asort($a);
echo json_encode(array_merge($a, [5])), "\n";
echo json_encode(array_unique(array_merge($a, $a))), "\n";
echo implode(",", array_diff($a, [2])), "\n";
echo implode(",", array_intersect($a, [1, 3])), "\n";
echo count(array_diff($a, $a)), "\n";
"#,
    );
    assert_eq!(out, "[1,2,3,5]\n[1,2,3]\n1,3\n1,3\n0\n");
}

/// Verifies `usort`, `array_unshift`, and `array_splice` turn a sorted list back into a list.
#[test]
fn test_renumbering_mutators_turn_a_sorted_list_back_into_a_list() {
    let out = compile_and_run(
        r#"<?php
$a = [3, 1, 2];
asort($a);
$removed = array_splice($a, 1);
echo json_encode($removed), json_encode($a), "\n";
$b = [3, 1, 2];
asort($b);
foreach (array_splice($b, 1) as $key => $value) { echo $key, "=", $value, " "; }
echo json_encode($b), "\n";
$c = [3, 1, 2];
asort($c);
usort($c, fn($x, $y) => $y <=> $x);
echo json_encode($c), "\n";
asort($c);
echo json_encode($c), "\n";
$d = [3, 1, 2];
asort($d);
array_unshift($d, 9);
echo json_encode($d), "\n";
arsort($d);
echo json_encode($d), "\n";
"#,
    );
    assert_eq!(
        out,
        "[2,3][1]\n0=2 1=3 [1]\n[3,2,1]\n{\"2\":1,\"1\":2,\"0\":3}\n[9,1,2,3]\n\
         {\"0\":9,\"3\":3,\"2\":2,\"1\":1}\n"
    );
}

/// Verifies a sort through an exact reference alias retypes every name that shares the cell.
#[test]
fn test_exact_reference_alias_sort_retypes_both_names() {
    let out = compile_and_run(
        r#"<?php
$a = [30, 10, 20];
$r = &$a;
$s = &$r;
asort($s);
foreach ($a as $key => $value) { echo $key, "=", $value, " "; }
echo "\n";
$b = [30, 10, 20];
$t = &$b;
krsort($t);
foreach ($b as $key => $value) { echo $key, "=", $value, " "; }
echo "\n";
"#,
    );
    assert_eq!(out, "1=10 2=20 0=30 \n2=20 1=10 0=30 \n");
}

/// Verifies a sort through a reference whose alias set differs by path keeps every value intact.
///
/// The alias is created in one branch, in a loop, in a `try`, or by a by-reference capture, so
/// another name may share the cell on some path. The list stays packed and its keys are
/// renumbered, but no name reads a hash as a list.
#[test]
fn test_ambiguous_reference_alias_sort_keeps_values_intact() {
    let out = compile_and_run(
        r#"<?php
$a = [30, 10]; $b = [20, 5]; $r = &$a;
if ($argc > 1) { $r = &$b; }
asort($r);
echo implode(",", $a), "|", implode(",", $b), "\n";
$c = [30, 10, 20];
for ($i = 0; $i < 1; $i++) { $s = &$c; }
asort($s);
echo implode(",", $c), "\n";
$d = [30, 10]; $e = [20, 5]; $t = &$d;
try {
    if ($argc === 1) { throw new Exception(); }
    $t = &$e;
    throw new Exception();
} catch (Exception $err) {
    asort($t);
    echo implode(",", $d), "|", implode(",", $e), "\n";
}
$f = [30, 10, 20];
$show = function () use (&$f) { echo implode(",", $f), "\n"; };
asort($f);
$show();
"#,
    );
    assert_eq!(out, "10,30|20,5\n10,20,30\n10,30|20,5\n10,20,30\n");
}

/// Verifies a sort inside a `switch` arm keeps the values of the list.
#[test]
fn test_sort_in_switch_arm_keeps_values() {
    let out = compile_and_run(
        r#"<?php
$a = [3, 1, 2];
switch ($argc) {
    case 1: asort($a); break;
    default: arsort($a);
}
echo implode(",", $a), "\n";
"#,
    );
    assert_eq!(out, "1,2,3\n");
}

/// Verifies a keyed `array_walk` leaves a packed or sorted list readable by later code.
///
/// The walk passes each key without changing the local's type, so a later sort, unpack, and
/// encoding still read the list.
#[test]
fn test_array_walk_leaves_lists_readable_for_later_readers() {
    let out = compile_and_run(
        r#"<?php
function listed(int ...$values) { foreach ($values as $value) { echo $value, ","; } echo "\n"; }
$a = [3, 1, 2];
array_walk($a, function ($value, $key) { echo $key, "=", $value, " "; });
echo "\n";
asort($a);
array_walk($a, function ($value, $key) { echo $key, "=", $value, " "; });
echo "\n";
listed(...$a);
echo json_encode($a), "\n";
"#,
    );
    assert_eq!(out, "0=3 1=1 2=2 \n1=1 2=2 0=3 \n1,2,3,\n{\"1\":1,\"2\":2,\"0\":3}\n");
}

/// A by-reference walk leaves reference cells in the hash entries; a slice of that hash takes its
/// own share of each cell, so releasing the slice leaves the source readable.
#[test]
fn test_array_slice_of_a_walked_list_keeps_the_source_cells() {
    let out = compile_and_run(
        r#"<?php
function u(...$v) { return count($v); }
$a = [3, 1, 2];
array_walk($a, function ($value, $key) { });
$s = array_slice($a, 0);
unset($s);
echo json_encode($a), "\n";
echo u(...$a), json_encode($a), "\n";
"#,
    );
    assert_eq!(out, "[3,1,2]\n3[3,1,2]\n");
}

/// Verifies `array_map` over an int-keyed hash keeps the callback's result type.
#[test]
fn test_array_map_over_an_int_keyed_hash_keeps_the_callback_type() {
    let out = compile_and_run(
        r#"<?php
$a = [5 => 10, 7 => 20];
$m = array_map(fn(int $v): string => "x" . $v, $a);
echo $m[5], $m[7], "\n";
$b = [3, 1, 2];
asort($b);
foreach (array_map(fn(int $v): string => "y" . $v, $b) as $key => $value) {
    echo $key, "=", $value, " ";
}
echo "\n";
"#,
    );
    assert_eq!(out, "x10x20\n1=y1 2=y2 0=y3 \n");
}

/// Verifies a list sorted, or written with a new key, in one branch reads as one hash after it.
///
/// The branch join keeps the hash layout for both paths, so builtins that take an array and
/// positional readers accept the joined variable.
#[test]
fn test_branch_join_of_a_list_and_a_hash_reads_as_the_hash() {
    let out = compile_and_run(
        r#"<?php
function joined(int ...$values) { echo implode(",", $values), "\n"; }
$a = [30, 10, 20];
if ($argc > 0) { asort($a); }
joined(...$a);
vprintf("%d %d %d\n", $a);
echo max($a), count($a), json_encode($a), "\n";
usort($a, fn($x, $y) => $x <=> $y);
echo json_encode($a), "\n";
$b = [30, 10, 20];
if ($argc > 0) { $b[7] = 5; }
echo max($b), count($b), "\n";
arsort($b);
echo json_encode($b), "\n";
$c = [30, 10, 20];
if ($argc > 0) { $c["k"] = 5; }
vprintf("%d %d %d %d\n", $c);
echo max($c), "\n";
"#,
    );
    assert_eq!(
        out,
        "10,20,30\n10 20 30\n303{\"1\":10,\"2\":20,\"0\":30}\n[10,20,30]\n304\n\
         {\"0\":30,\"2\":20,\"1\":10,\"7\":5}\n30 10 20 5\n30\n"
    );
}

/// Verifies a `usort` comparator that reads the receiver through a by-reference capture sees the
/// array as it was before the sort.
///
/// The packed copy is sorted aside while the shared cell keeps the int-keyed hash, so the
/// closure, compiled against the hash, never reads a list. The receiver is a hash keyed `0..n-1`
/// afterwards.
#[test]
fn test_usort_comparator_reads_a_captured_receiver_as_before() {
    let out = compile_and_run(
        r#"<?php
$seen = [];
$a = [1 => 10, 0 => 30, 2 => 20];
usort($a, function ($x, $y) use (&$a, &$seen) {
    $seen[$a[0] . "/" . count($a)] = true;
    return $x <=> $y;
});
echo implode(",", array_keys($seen)), "|", json_encode($a), "\n";
$seen = [];
$b = [30, 10, 20];
asort($b);
$compare = function ($x, $y) use (&$b, &$seen) {
    $seen[$b[0] . ""] = true;
    return $x <=> $y;
};
usort($b, $compare);
echo implode(",", array_keys($seen)), "|", json_encode($b), "\n";
"#,
    );
    assert_eq!(out, "30/3|[10,20,30]\n30|[10,20,30]\n");
}

/// Verifies a `usort` comparator that throws leaves a sorted list's values readable in `catch`.
///
/// In a `switch` arm or a skippable operand the checker keeps the int-keyed hash, so the sort
/// runs on a copy and the hash is replaced only after a normal return. In statement position the
/// checker records the list, so the local becomes the list before the comparator runs.
#[test]
fn test_throwing_usort_comparator_leaves_the_receiver_readable() {
    let out = compile_and_run(
        r#"<?php
function boom($x, $y) { throw new Exception("boom"); }
$a = [30, 10, 20];
asort($a);
try {
    switch (1) {
        case 1:
            usort($a, "boom");
    }
} catch (Exception $e) {
    echo "switch ", implode(",", $a), "\n";
}
$b = [30, 10, 20];
asort($b);
$go = $argc > 0;
try {
    $go && usort($b, "boom");
} catch (Exception $e) {
    echo "and ", implode(",", $b), "\n";
}
$c = [30, 10, 20];
asort($c);
try {
    usort($c, "boom");
} catch (Exception $e) {
    echo "statement ", implode(",", $c), "\n";
}
"#,
    );
    assert_eq!(out, "switch 10,20,30\nand 10,20,30\nstatement 10,20,30\n");
}

/// Verifies `ReflectionFunction::invokeArgs` of `usort` and `array_unshift` leaves an int-keyed
/// hash receiver in its final state right after the call.
///
/// The reflected call lowers the builtin directly, so the receiver's rebuilt hash must replace
/// the local before the next read, including a `return` with no later builtin call.
#[test]
fn test_reflected_renumbering_builtins_finish_before_the_next_read() {
    let out = compile_and_run(
        r#"<?php
function reflected_sort() {
    $a = [1, 3, 2];
    asort($a);
    $r = new ReflectionFunction("usort");
    $r->invokeArgs([&$a, fn($x, $y) => $y <=> $x]);
    return $a;
}
$a = [1, 3, 2];
asort($a);
$sort = new ReflectionFunction("usort");
$sort->invokeArgs([&$a, fn($x, $y) => $y <=> $x]);
echo $a[0], ",", $a[1], ",", $a[2], " ", json_encode($a), "\n";
$b = [1, 3, 2];
asort($b);
$unshift = new ReflectionFunction("array_unshift");
$unshift->invokeArgs([&$b, 9]);
echo $b[0], ",", $b[3], " ", json_encode($b), "\n";
echo json_encode(reflected_sort()), "\n";
"#,
    );
    assert_eq!(out, "3,2,1 [3,2,1]\n9,3 [9,1,2,3]\n[3,2,1]\n");
}

/// Verifies a throwing `uasort` or `uksort` comparator propagates through the hash sort's
/// exception boundary and leaves the sorted list readable.
///
/// The boundary frees the merge-order buffer and rethrows. The table keeps the links of the
/// last completed pass, so every value is still there.
#[test]
fn test_throwing_hash_user_sort_rethrows_and_keeps_values() {
    let out = compile_and_run(
        r#"<?php
$a = [30, 10, 20];
asort($a);
for ($i = 0; $i < 3; $i++) {
    try {
        uasort($a, function ($x, $y) { throw new Exception("v"); });
    } catch (Exception $e) {
        echo $e->getMessage();
    }
    try {
        uksort($a, function ($x, $y) { throw new Exception("k"); });
    } catch (Exception $e) {
        echo $e->getMessage();
    }
}
echo " ", count($a), ":", array_sum($a), "\n";
uasort($a, fn($x, $y) => $y <=> $x);
echo json_encode($a), "\n";
"#,
    );
    assert_eq!(out, "vkvkvk 3:60\n{\"0\":30,\"2\":20,\"1\":10}\n");
}

/// Verifies a sorted list unpacked into a required parameter and a variadic binds both.
///
/// `...$a` of the sorted list unpacks `array_values($a)`, which keeps the list type `$a` had,
/// so the first element binds the required parameter as it did for the packed list.
#[test]
fn test_sorted_list_spreads_into_required_parameters_and_a_variadic() {
    let out = compile_and_run(
        r#"<?php
function first_and_rest($first, int ...$rest) { echo $first, ":", implode(",", $rest), "\n"; }
function pair($x, $y) { echo $x, "+", $y, "\n"; }
$a = [30, 10, 20];
asort($a);
first_and_rest(...$a);
$b = [5, 1];
asort($b);
pair(...$b);
"#,
    );
    assert_eq!(out, "10:20,30\n1+5\n");
}

/// Verifies a sorted list unpacks into closures, methods, constructors, and variable calls.
///
/// Each of those calls resolves its signature on its own path. The shared argument lowering
/// unpacks the sorted list's values for all of them, as it did for the packed list.
#[test]
fn test_sorted_list_unpacks_into_every_call_form() {
    let out = compile_and_run(
        r#"<?php
function show($first, int ...$rest) { echo $first, ":", implode(",", $rest), "\n"; }
class C {
    function m($first, int ...$rest) { echo $first, ":", implode(",", $rest), "\n"; }
    function p($x, $y) { echo $x, "+", $y, "\n"; }
    static function s($first, int ...$rest) { echo $first, ":", implode(",", $rest), "\n"; }
}
class K { function __construct($first, int ...$rest) { echo $first, ":", implode(",", $rest), "\n"; } }
$a = [30, 10, 20];
asort($a);
$f = function ($first, int ...$rest) { echo $first, ":", implode(",", $rest), "\n"; };
$f(...$a);
$g = fn($first, int ...$rest) => print($first . ":" . implode(",", $rest) . "\n");
$g(...$a);
(new C())->m(...$a);
$b = [5, 1];
asort($b);
(new C())->p(...$b);
C::s(...$a);
new K(...$a);
$n = "show";
$n(...$a);
$m = [new C(), "m"];
$m(...$a);
$h = show(...);
$h(...$a);
"#,
    );
    assert_eq!(out, "10:20,30\n10:20,30\n10:20,30\n1+5\n10:20,30\n10:20,30\n10:20,30\n10:20,30\n10:20,30\n");
}

/// Verifies a sorted list unpacks with a list's arity: surplus values, two spreads, and a
/// positional argument past the required parameter.
///
/// `array_values()` of the sorted list keeps the list storage type, so a surplus value is
/// dropped as PHP drops it for a non-variadic callee, two sorted spreads merge into one list,
/// and a positional prefix joins the unpacked values.
#[test]
fn test_sorted_list_unpack_keeps_list_arity() {
    let out = compile_and_run(
        r#"<?php
function show($first, int ...$rest) { echo $first, ":", implode(",", $rest), "\n"; }
function pair($x, $y) { echo $x, "+", $y, "\n"; }
$a = [30, 10, 20];
asort($a);
$b = [5, 1, 9];
asort($b);
pair(...$b);
$x = [30, 10];
$y = [3, 1];
asort($x);
show(...$x, ...$y);
asort($y);
show(...$x, ...$y);
show(7, 8, ...$a);
show(7, ...$a);
"#,
    );
    assert_eq!(out, "1+5\n10:30,3,1\n10:30,1,3\n7:8,10,20,30\n7:10,20,30\n");
}
