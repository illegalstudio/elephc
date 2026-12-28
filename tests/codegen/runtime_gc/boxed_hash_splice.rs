//! Purpose:
//! Covers `array_splice()` on boxed receivers whose payload is a hash, and on boxed non-arrays.
//!
//! Called from:
//! - The runtime GC codegen integration module.
//!
//! Key details:
//! - Untyped by-reference parameters keep the receiver boxed, so only its runtime tag tells a
//!   hash from a list. Expected output comes from PHP 8.3.
//! - Every fixture also asserts a clean heap, because a splice rebuilds the receiver from copies.

use crate::support::*;

/// String keys survive on both sides of the window and integer keys restart from zero (PHP 8.3 output).
#[test]
fn test_boxed_hash_splice_keeps_string_keys_and_renumbers_integer_keys() {
    let out = compile_and_run_with_heap_debug(r#"<?php
function f(&$x, $o, $l) { $z = array_splice($x, $o, $l); echo json_encode($x), json_encode($z), "\n"; }
$q = ["a" => 1, "b" => 2, "c" => 3]; f($q, 0, 1);
$q = [5 => 1, "b" => 2, 3]; f($q, 0, 1);
foreach ([[0, null], [1, 2], [-2, 1], [-9, 2], [9, 2], [1, -1], [0, -9], [2, 0], [1, 99]] as $w) {
    $q = ["a" => "x", 10 => 1.5, "b" => [1, 2], 20 => true, 30 => null];
    f($q, $w[0], $w[1]);
}
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, r#"{"b":2,"c":3}{"a":1}
{"b":2,"0":3}[1]
[]{"a":"x","0":1.5,"b":[1,2],"1":true,"2":null}
{"a":"x","0":true,"1":null}{"0":1.5,"b":[1,2]}
{"a":"x","0":1.5,"b":[1,2],"1":null}[true]
{"b":[1,2],"0":true,"1":null}{"a":"x","0":1.5}
{"a":"x","0":1.5,"b":[1,2],"1":true,"2":null}[]
{"a":"x","0":null}{"0":1.5,"b":[1,2],"1":true}
{"a":"x","0":1.5,"b":[1,2],"1":true,"2":null}[]
{"a":"x","0":1.5,"b":[1,2],"1":true,"2":null}[]
{"a":"x"}{"0":1.5,"b":[1,2],"1":true,"2":null}
"#, "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `array_unshift()` turns the boxed payload into a hash, so a later splice on a list takes the hash path.
#[test]
fn test_boxed_splice_after_unshift_mutates_list() {
    let out = compile_and_run_with_heap_debug(r#"<?php
function g(&$x) { array_unshift($x, 7); array_splice($x, 0, 1); echo json_encode($x), "\n"; }
$q = [3, 1, 2]; g($q);
function drain(&$x) {
    array_unshift($x, "head");
    while (count($x) > 0) { foreach (array_splice($x, 0, 2) as $k => $v) { echo $k, "=", $v, ","; } }
    echo json_encode($x), "\n";
}
$q = ["a", "b", "c", "d"]; drain($q);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, r#"[3,1,2]
0=head,1=a,0=b,1=c,0=d,[]
"#, "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Every accepted replacement shape lands in the gap with fresh integer keys, whatever its own keys are.
#[test]
fn test_boxed_hash_splice_inserts_replacement_values() {
    let out = compile_and_run_with_heap_debug(r#"<?php
function row() { return ["a" => 1, 7 => str_repeat("s", 3), "b" => [1], 9 => 2.5]; }
function show($x, $z) { echo json_encode($x), json_encode($z), "\n"; }
function strings(&$x) { $z = array_splice($x, 1, 1, ["p", "q"]); show($x, $z); }
function scalar(&$x) { $z = array_splice($x, 1, 0, 9); show($x, $z); }
function text(&$x) { $z = array_splice($x, 1, 1, "str"); show($x, $z); }
function floats(&$x) { $z = array_splice($x, 1, 1, [1.5, 2.5]); show($x, $z); }
function mixed_values(&$x) { $z = array_splice($x, 0, 2, [1, "two", 3.5, null, [4]]); show($x, $z); }
function nested(&$x) { $z = array_splice($x, 0, 1, [[1, 2], [3]]); show($x, $z); }
function keyed(&$x) { $z = array_splice($x, 0, 1, ["q" => ["n" => [1]], "r" => "s"]); show($x, $z); }
function dynamic(&$x, $r) { $z = array_splice($x, 1, 1, $r); show($x, $z); }
function own(&$x) { $z = array_splice($x, 1, 1, $x); show($x, $z); }
function none(&$x) { $z = array_splice($x, -1, null, []); show($x, $z); }
$q = row(); strings($q); $q = row(); scalar($q); $q = row(); text($q); $q = row(); floats($q);
$q = row(); mixed_values($q); $q = row(); nested($q); $q = row(); keyed($q);
$q = row(); dynamic($q, ["k" => "v", 3 => 4]); $q = row(); dynamic($q, [8, 9]);
$q = row(); own($q); $q = row(); none($q);
$q = [1, 2]; keyed($q); $q = [1, 2]; nested($q);
$q = ["gone" => 1]; unset($q["gone"]); strings($q);
function append(&$x) { $x[] = "app"; array_splice($x, 0, 1, true); $x[] = "end"; echo json_encode($x), "\n"; }
$q = row(); append($q);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, r#"{"a":1,"0":"p","1":"q","b":[1],"2":2.5}["sss"]
{"a":1,"0":9,"1":"sss","b":[1],"2":2.5}[]
{"a":1,"0":"str","b":[1],"1":2.5}["sss"]
{"a":1,"0":1.5,"1":2.5,"b":[1],"2":2.5}["sss"]
{"0":1,"1":"two","2":3.5,"3":null,"4":[4],"b":[1],"5":2.5}{"a":1,"0":"sss"}
{"0":[1,2],"1":[3],"2":"sss","b":[1],"3":2.5}{"a":1}
{"0":{"n":[1]},"1":"s","2":"sss","b":[1],"3":2.5}{"a":1}
{"a":1,"0":"v","1":4,"b":[1],"2":2.5}["sss"]
{"a":1,"0":8,"1":9,"b":[1],"2":2.5}["sss"]
{"a":1,"0":1,"1":"sss","2":[1],"3":2.5,"b":[1],"4":2.5}["sss"]
{"a":1,"0":"sss","b":[1]}[2.5]
[{"n":[1]},"s",2][1]
[[1,2],[3],2][1]
["p","q"][]
{"0":true,"1":"sss","b":[1],"2":2.5,"3":"app","4":"end"}
"#, "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Copies keep the old entries, and live reference cells stay shared on both sides of the window.
#[test]
fn test_boxed_hash_splice_preserves_aliases_and_references() {
    let out = compile_and_run_with_heap_debug(r#"<?php
function s(&$x) { return array_splice($x, 0, 1); }
$q = ["a" => str_repeat("a", 3), "b" => [str_repeat("b", 3)], 4 => 3];
$copy = $q; $z = s($q);
echo json_encode([$q, $copy, $z]), $z["a"], "\n";
$v = 1; $u = 2; $r = ["a" => &$v, "b" => &$u, 4 => 3];
$z = s($r); $v = 10; $u = 20; echo json_encode($r), json_encode($z), "\n";
class Box { public mixed $m; public array $l = []; }
$p = new Box; $p->m = ["a" => 1, 5 => "x", "b" => 2]; $p->l = ["a" => 1, 5 => "x", "b" => 2];
$z = array_splice($p->m, 1, 1, ["n"]); echo json_encode($z), json_encode($p->m), "\n";
$z = array_splice($p->l, 1, 1, ["n"]); echo json_encode($z), json_encode($p->l), "\n";
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, r#"[{"b":["bbb"],"0":3},{"a":"aaa","b":["bbb"],"4":3},{"a":"aaa"}]aaa
{"b":20,"0":3}{"a":10}
["x"]{"a":1,"0":"n","b":2}
["x"]{"a":1,"0":"n","b":2}
"#, "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Removed objects live exactly as long as the result, and a discarded result destroys them at the call.
#[test]
fn test_boxed_hash_splice_transfers_object_owners() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class SpliceOwner {
    public function __construct(public int $id) {}
    public function __destruct() { echo "drop:", $this->id, "|"; }
}
function s(&$x) { return array_splice($x, 1, 1); }
$q = ["a" => new SpliceOwner(1), 5 => new SpliceOwner(2)];
$z = s($q); echo count($q), count($z), "|"; unset($z); echo "rest|"; unset($q); echo "\n";
function discard(&$x) { array_splice($x, 0, 1); echo "after|"; }
$w = ["a" => new SpliceOwner(3), "b" => 4]; discard($w); echo json_encode($w), "\n";
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, r#"11|drop:2|rest|drop:1|
drop:3|after|{"b":4}
"#, "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// An argument that assigns the by-reference receiver frees the cell loaded before it, so the call uses the new array.
#[test]
fn test_boxed_splice_reloads_receiver_assigned_by_later_argument() {
    let out = compile_and_run_with_heap_debug(r#"<?php
function clobber(&$x, $v) { $x = $v; return 0; }
function s(&$x, $v) { $z = array_splice($x, clobber($x, $v), 1); echo json_encode($x), json_encode($z), "\n"; }
$q = ["old" => str_repeat("o", 5)]; s($q, ["n" => 1, "m" => 2]);
$q = [str_repeat("o", 5)]; s($q, [1, 2]);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, r#"{"m":2}{"n":1}
[2][1]
"#, "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A boxed value that is no array raises PHP's catchable TypeError naming its type and stays unchanged.
#[test]
fn test_boxed_splice_rejects_non_arrays_with_type_error() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class Plain {}
function t(&$x) {
    try { array_splice($x, 0, 1, ["r"]); echo "no error\n"; }
    catch (TypeError $e) { echo $e->getMessage(), "|", json_encode($x), "\n"; }
}
foreach ([1, "s", 1.5, true, false, null] as $v) { $q = $v; t($q); }
$q = new Plain; t($q);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, r#"array_splice(): Argument #1 ($array) must be of type array, int given|1
array_splice(): Argument #1 ($array) must be of type array, string given|"s"
array_splice(): Argument #1 ($array) must be of type array, float given|1.5
array_splice(): Argument #1 ($array) must be of type array, true given|true
array_splice(): Argument #1 ($array) must be of type array, false given|false
array_splice(): Argument #1 ($array) must be of type array, null given|null
array_splice(): Argument #1 ($array) must be of type array, Plain given|{}
"#, "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
