//! Purpose:
//! Integration tests for array callbacks that run after `array_splice()` or `array_push()` put
//! values of another type into a list.
//!
//! Called from:
//! - `cargo test` through Rust's test harness, via `arrays/mod.rs`.
//!
//! Key details:
//! - The checker types an inline callback's parameters from the receiver's element type. When that
//!   type stayed `int`, the callback read each spliced string as `0`.
//! - Globals are covered twice: a global whose only reader is never called is lowered as a plain
//!   local, while one that a live function reads is a boxed cell.
//! - Expected output is PHP's, and every fixture also has to end with a clean heap-debug summary.

use crate::support::*;

/// Runs `source` under heap debug and checks its output and its leak summary.
fn assert_output_without_leaks(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, expected);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// The reported program: `g()` is never called, so lowering keeps `$k` a plain local while the
/// checker still treats it as a program global.
#[test]
fn test_splice_other_type_on_uncalled_global_sorts_like_php() {
    assert_output_without_leaks(
        r#"<?php
function g() { global $k; }
$k = [3, 1, 2];
array_splice($k, 1, 1, ["z", "y"]);
usort($k, fn($a, $b) => $a <=> $b);
echo json_encode($k);
"#,
        r#"[2,3,"y","z"]"#,
    );
}

/// Every array callback sees the spliced strings on a global whose only reader is never called,
/// and the key-preserving sorts keep the keys.
#[test]
fn test_splice_other_type_reaches_every_callback_on_uncalled_global() {
    assert_output_without_leaks(
        r#"<?php
function g() { global $k; }
$k = [3, 1, 2];
array_splice($k, 1, 1, ["z", "y"]);
echo json_encode(array_map(fn($x) => gettype($x) . $x, $k)), "\n";
echo json_encode(array_filter($k, fn($x) => is_string($x))), "\n";
echo array_reduce($k, fn($carry, $x) => $carry . gettype($x)[0] . $x, ""), "\n";
array_walk($k, function ($x, $i) { echo $i, gettype($x)[0], $x, ","; }); echo "\n";
array_walk($k, function (&$x, $i) { if (is_string($x)) { $x .= $i; } }); echo json_encode($k), "\n";
uksort($k, fn($a, $b) => $b <=> $a); echo json_encode($k), "\n";
uasort($k, fn($a, $b) => strcmp((string)$a, (string)$b)); echo json_encode($k), "\n";
usort($k, fn($a, $b) => strcmp((string)$b, (string)$a)); echo json_encode($k), "\n";
"#,
        r#"["integer3","stringz","stringy","integer2"]
{"1":"z","2":"y"}
i3szsyi2
0i3,1sz,2sy,3i2,
[3,"z1","y2",2]
{"3":2,"2":"y2","1":"z1","0":3}
{"3":2,"0":3,"2":"y2","1":"z1"}
["z1","y2",3,2]
"#,
    );
}

/// The same calls on a global a live function reads, which is stored as one boxed cell.
#[test]
fn test_splice_other_type_reaches_every_callback_on_live_global() {
    assert_output_without_leaks(
        r#"<?php
function g() { global $k; echo count($k), "\n"; }
$k = [3, 1, 2];
array_splice($k, 1, 1, ["z", "y"]);
g();
echo json_encode(array_map(fn($x) => gettype($x) . $x, $k)), "\n";
echo json_encode(array_filter($k, fn($x) => is_string($x))), "\n";
echo array_reduce($k, fn($carry, $x) => $carry . gettype($x)[0] . $x, ""), "\n";
array_walk($k, function ($x, $i) { echo $i, gettype($x)[0], $x, ","; }); echo "\n";
array_walk($k, function (&$x, $i) { if (is_string($x)) { $x .= $i; } }); echo json_encode($k), "\n";
uksort($k, fn($a, $b) => $b <=> $a); echo json_encode($k), "\n";
uasort($k, fn($a, $b) => strcmp((string)$a, (string)$b)); echo json_encode($k), "\n";
usort($k, fn($a, $b) => strcmp((string)$b, (string)$a)); echo json_encode($k), "\n";
g();
"#,
        r#"4
["integer3","stringz","stringy","integer2"]
{"1":"z","2":"y"}
i3szsyi2
0i3,1sz,2sy,3i2,
[3,"z1","y2",2]
{"3":2,"2":"y2","1":"z1","0":3}
{"3":2,"0":3,"2":"y2","1":"z1"}
["z1","y2",3,2]
4
"#,
    );
}

/// The stale element type was never specific to globals: a function local behaves the same.
#[test]
fn test_splice_other_type_reaches_every_callback_on_function_local() {
    assert_output_without_leaks(
        r#"<?php
function f(): void {
$k = [3, 1, 2];
array_splice($k, 1, 1, ["z", "y"]);
echo json_encode(array_map(fn($x) => gettype($x) . $x, $k)), "\n";
echo json_encode(array_filter($k, fn($x) => is_string($x))), "\n";
echo array_reduce($k, fn($carry, $x) => $carry . gettype($x)[0] . $x, ""), "\n";
array_walk($k, function ($x, $i) { echo $i, gettype($x)[0], $x, ","; }); echo "\n";
array_walk($k, function (&$x, $i) { if (is_string($x)) { $x .= $i; } }); echo json_encode($k), "\n";
uksort($k, fn($a, $b) => $b <=> $a); echo json_encode($k), "\n";
uasort($k, fn($a, $b) => strcmp((string)$a, (string)$b)); echo json_encode($k), "\n";
usort($k, fn($a, $b) => strcmp((string)$b, (string)$a)); echo json_encode($k), "\n";
}
f();
"#,
        r#"["integer3","stringz","stringy","integer2"]
{"1":"z","2":"y"}
i3szsyi2
0i3,1sz,2sy,3i2,
[3,"z1","y2",2]
{"3":2,"2":"y2","1":"z1","0":3}
{"3":2,"0":3,"2":"y2","1":"z1"}
["z1","y2",3,2]
"#,
    );
}

/// `array_push()` of another type left the same stale element type behind as `array_splice()`.
#[test]
fn test_array_push_of_other_type_reaches_every_callback() {
    assert_output_without_leaks(
        r#"<?php
function f(): void {
$k = [3, 1, 2];
array_push($k, "z", "y");
echo json_encode(array_map(fn($x) => gettype($x) . $x, $k)), "\n";
echo json_encode(array_filter($k, fn($x) => is_string($x))), "\n";
echo array_reduce($k, fn($carry, $x) => $carry . gettype($x)[0] . $x, ""), "\n";
array_walk($k, function ($x, $i) { echo $i, gettype($x)[0], $x, ","; }); echo "\n";
array_walk($k, function (&$x, $i) { if (is_string($x)) { $x .= $i; } }); echo json_encode($k), "\n";
uksort($k, fn($a, $b) => $b <=> $a); echo json_encode($k), "\n";
uasort($k, fn($a, $b) => strcmp((string)$a, (string)$b)); echo json_encode($k), "\n";
usort($k, fn($a, $b) => strcmp((string)$b, (string)$a)); echo json_encode($k), "\n";
}
f();
$k = [3, 1];
array_push($k, "z");
uasort($k, fn($a, $b) => strcmp((string)$b, (string)$a));
echo json_encode($k), "\n";
"#,
        r#"["integer3","integer1","integer2","stringz","stringy"]
{"3":"z","4":"y"}
i3i1i2szsy
0i3,1i1,2i2,3sz,4sy,
[3,1,2,"z3","y4"]
{"4":"y4","3":"z3","2":2,"1":1,"0":3}
{"1":1,"2":2,"0":3,"4":"y4","3":"z3"}
["z3","y4",3,2,1]
{"2":"z","0":3,"1":1}
"#,
    );
}

/// A `mixed` hash holds an appended string unboxed, which the `uasort()` comparator read as a
/// boxed cell.
#[test]
fn test_uasort_of_mixed_hash_with_appended_entries_reads_every_value() {
    assert_output_without_leaks(
        r#"<?php
$k = [5 => 3, 7 => 1, 2 => "q"];
uasort($k, fn($a, $b) => strcmp(json_encode($a), json_encode($b)));
echo json_encode($k), "\n";
$k[] = "z";
array_push($k, "b", 9);
uasort($k, fn($a, $b) => strcmp(json_encode($a), json_encode($b)));
echo json_encode($k), "\n";
"#,
        r#"{"2":"q","7":1,"5":3}
{"9":"b","2":"q","8":"z","7":1,"5":3,"10":9}
"#,
    );
}

/// Bare scalars, floats, `null` and boxed values all reach the comparator with their own type,
/// and a replacement of the same type keeps the list typed.
#[test]
fn test_splice_replacement_shapes_widen_the_element_type() {
    assert_output_without_leaks(
        r#"<?php
function boxed(int $n): mixed { return $n > 0 ? ["s", null, 2.5] : 0; }
function show(array $k): void { foreach ($k as $i => $v) { echo $i, "=", json_encode($v), " "; } echo "\n"; }
function f(int $n): void {
    $a = [3, 1, 2]; array_splice($a, 1, 1, "zz"); usort($a, fn($x, $y) => strcmp((string)$y, (string)$x)); show($a);
    $b = [3, 1, 2]; array_splice($b, 1, 1, [1.5]); usort($b, fn($x, $y) => $x <=> $y); show($b);
    $c = [3, 1, 2]; array_splice($c, 1, 1, [null]); usort($c, fn($x, $y) => $x <=> $y); show($c);
    $d = [3, 1, 2]; array_splice($d, 1, 1, boxed($n)); usort($d, fn($x, $y) => strcmp(json_encode($x), json_encode($y))); show($d);
    $g = [3, 1, 2]; array_splice($g, 1, 1, [9, 0]); usort($g, fn($x, $y) => $x <=> $y); show($g);
    $h = [3, 1, 2]; array_splice(replacement: ["n"], array: $h, offset: 1); usort($h, fn($x, $y) => strcmp((string)$y, (string)$x)); show($h);
}
f(1);
"#,
        r#"0="zz" 1=3 2=2 
0=1.5 1=2 2=3 
0=null 1=2 2=3 
0="s" 1=2 2=2.5 3=3 4=null 
0=0 1=2 2=3 3=9 
0="n" 1=3 
"#,
    );
}

/// A hash with integer keys is renumbered by the splice, whether or not the checker turns it into
/// a list, and its values widen too.
#[test]
fn test_splice_other_type_into_int_keyed_hash_widens_the_values() {
    assert_output_without_leaks(
        r#"<?php
$k = [5 => 3, 9 => 1];
array_splice($k, 1, 1, ["z"]);
usort($k, fn($a, $b) => $b <=> $a);
echo json_encode($k), "\n";
$m = [3, 1, 2];
asort($m);
array_splice($m, 1, 1, ["z", "a"]);
uasort($m, fn($a, $b) => strcmp((string)$a, (string)$b));
echo json_encode($m), "\n";
"#,
        r#"["z",3]
{"0":1,"3":3,"2":"a","1":"z"}
"#,
    );
}

/// A callback above the splice in a loop body runs again on the spliced list.
#[test]
fn test_splice_other_type_in_a_loop_widens_every_iteration() {
    assert_output_without_leaks(
        r#"<?php
function f(int $n): void {
    $k = [3, 1, 2];
    for ($i = 0; $i < $n; $i++) {
        usort($k, fn($a, $b) => strcmp((string)$a, (string)$b));
        echo json_encode($k), "\n";
        array_splice($k, 1, 1, ["z" . $i]);
    }
    array_walk($k, function ($v, $i) { echo $i, $v, ","; });
}
f(3);
"#,
        r#"[1,2,3]
[1,3,"z0"]
[1,"z0","z1"]
01,1z2,2z1,"#,
    );
}

/// A list that a later `array_walk()` boxes is published from an already boxed slot by the calls
/// before it. Each of those calls has to drop the box it replaces.
#[test]
fn test_boxed_walk_after_in_place_mutation_releases_every_box() {
    assert_output_without_leaks(
        r#"<?php
class Item { public int $v = 1; }
function pop(): void { $k = [new Item, new Item, new Item]; array_pop($k); array_walk($k, function ($o, $i) { echo $i, $o->v; }); echo count($k), "\n"; }
function shift(): void { $k = [new Item, new Item, new Item]; $c = $k; array_shift($k); array_walk($k, function ($o, $i) { echo $i, $o->v; }); echo count($k), count($c), "\n"; }
function splice(): void { $k = [new Item, new Item, new Item]; $r = array_splice($k, 0, 1, [new Item, new Item]); array_walk($k, function ($o, $i) { echo $i, $o->v; }); echo count($k), count($r), "\n"; }
function push(): void { $k = [new Item, new Item]; echo array_push($k, new Item, new Item); array_walk($k, function ($o, $i) { echo $i, $o->v; }); echo count($k), "\n"; }
pop(); shift(); splice(); push();
"#,
        r#"01112
011123
0111213141
4011121314
"#,
    );
}

/// A key-preserving sort of a global list keeps its keys for the top level and for functions that
/// read or write the global.
#[test]
fn test_key_preserving_sorts_keep_keys_on_program_globals() {
    assert_output_without_leaks(
        r#"<?php
function unused() { global $d; return $d; }
function show(): void { global $k; echo json_encode($k), $k[1], count($k), implode(",", $k), "\n"; }
function add(): void { global $k; $k[] = 9; }
$d = [3, 1, 2]; uasort($d, fn($a, $b) => $a <=> $b); echo json_encode($d), "\n";
$d[] = 5; arsort($d); echo json_encode($d), $d[0], "\n";
$k = [3, 1, 2]; asort($k); show(); add(); show();
uasort($k, fn($a, $b) => $b <=> $a); show();
krsort($k); show();
usort($k, fn($a, $b) => $a <=> $b); show();
"#,
        r#"{"1":1,"2":2,"0":3}
{"3":5,"0":3,"2":2,"1":1}3
{"1":1,"2":2,"0":3}131,2,3
{"1":1,"2":2,"0":3,"3":9}141,2,3,9
{"3":9,"0":3,"2":2,"1":1}149,3,2,1
{"3":9,"2":2,"1":1,"0":3}149,2,1,3
[1,2,3,9]241,2,3,9
"#,
    );
}

/// Integer arithmetic can overflow to a float, so a list it is pushed to is not typed `int` for
/// its callbacks. A `for` counter cannot, and its list stays typed.
#[test]
fn test_array_push_of_integer_arithmetic_keeps_overflowed_floats() {
    assert_output_without_leaks(
        r#"<?php
function f(int $n): void {
    $k = [1]; $t = $n + $n;
    array_push($k, $t, $n * 3);
    usort($k, fn($a, $b) => $b <=> $a); echo json_encode($k);
    echo json_encode(array_map(fn($x) => $x * 2, $k)), "\n";
    $c = [];
    for ($i = 0; $i < 4; $i++) { array_push($c, $i); }
    usort($c, fn($a, $b) => $b <=> $a); echo json_encode($c), "\n";
}
f(2); f(9000000000000000000);
"#,
        r#"[6,4,1][12,8,2]
[3,2,1,0]
[2.7e+19,1.8e+19,1][5.4e+19,3.6e+19,2]
[3,2,1,0]
"#,
    );
}

/// A splice in one branch joins with the untouched list, and both paths reach the same callbacks.
#[test]
fn test_splice_other_type_in_one_branch_joins_with_the_unspliced_list() {
    let runs = compile_and_run_with_heap_debug_per_argv(
        r#"<?php
function f(int $n): void {
    $k = [3, 1, 2];
    if ($n > 1) { array_splice($k, 1, 1, ["z", "y"]); } else { echo "kept "; }
    uasort($k, fn($a, $b) => strcmp((string)$a, (string)$b)); echo json_encode($k), "\n";
    usort($k, fn($a, $b) => strcmp((string)$b, (string)$a)); echo json_encode($k), "\n";
    array_walk($k, function (&$v, $i) { $v = $v . "!"; }); echo json_encode($k), "\n";
    array_walk($k, function ($v, $i) { echo $i, $v; }); echo "\n";
}
f($argc);
"#,
        &[&[], &["x"]],
    );
    let expected = [
        r#"kept {"1":1,"2":2,"0":3}
[3,2,1]
["3!","2!","1!"]
03!12!21!
"#,
        r#"{"3":2,"0":3,"2":"y","1":"z"}
["z","y",3,2]
["z!","y!","3!","2!"]
0z!1y!23!32!
"#,
    ];
    for (run, expected) in runs.iter().zip(expected) {
        assert!(run.success, "{}", run.stderr);
        assert_eq!(run.stdout, expected);
        assert!(run.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", run.stderr);
    }
}
