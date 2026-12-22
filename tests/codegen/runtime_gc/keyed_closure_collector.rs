//! Purpose:
//! Runtime regressions for closures whose variadic collector receives string keys, and for the
//! conversion of a closure's declared variadic element type.
//!
//! Called from:
//! - The runtime GC codegen integration suite.
//!
//! Key details:
//! - The collector's ABI storage is `array<mixed>`, which holds a hash when a call passes string
//!   keys. Builtins that took that type for an indexed list crashed or lost the keys.
//! - Every fixture calls the same closure with names, with an unpacked keyed array and by
//!   position, because one compiled body serves all three layouts.
//! - Every fixture runs under heap debug: the body owns a boxed copy of the caller's collector.
//! - Expected output was produced by the PHP interpreter.

use crate::support::*;

/// Compiles `source` under heap debug and checks its output and a leak-free exit.
fn assert_clean_output(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected, "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A collector filled with string keys gives the right element to selecting and removing builtins.
#[test]
fn test_keyed_closure_collector_reads_and_removes_elements() {
    assert_clean_output(
        r#"<?php
$show = function (string $label, mixed $value): void { echo $label, '=', json_encode($value), "\n"; };
$read = function (...$r) use ($show) {
    $show('max', max($r));
    $show('min', min($r));
    $show('chunk', array_chunk($r, 2));
    $show('chunk keys', array_chunk($r, 2, true));
    $show('map', array_map(fn ($x) => $x * 2, $r));
    $show('reverse', array_reverse($r));
    $show('slice', array_slice($r, 1));
};
$remove = function (...$r) use ($show) {
    $show('pop', array_pop($r));
    $show('shift', array_shift($r));
    $show('left', $r);
};
$splice = function (...$r) use ($show) {
    $show('splice', array_splice($r, 0, 1));
    $show('left', $r);
    $show('unshift', array_unshift($r, 7));
    $show('grown', $r);
};
$unpacked = ['x' => 2, 'k' => 1, 'z' => 5];
foreach ([$read, $remove, $splice] as $callback) {
    $callback(k: 3, j: 1, l: 2);
    $callback(...$unpacked);
    $callback(4, 6, k: 3);
    $callback(2, 3, 1);
}
$read(k: 1, j: 2);
$remove(...$unpacked);
$splice(k: 3, j: 1);
echo json_encode($unpacked), "\n";
"#,
        r#"max=3
min=1
chunk=[[3,1],[2]]
chunk keys=[{"k":3,"j":1},{"l":2}]
map={"k":6,"j":2,"l":4}
reverse={"l":2,"j":1,"k":3}
slice={"j":1,"l":2}
max=5
min=1
chunk=[[2,1],[5]]
chunk keys=[{"x":2,"k":1},{"z":5}]
map={"x":4,"k":2,"z":10}
reverse={"z":5,"k":1,"x":2}
slice={"k":1,"z":5}
max=6
min=3
chunk=[[4,6],[3]]
chunk keys=[[4,6],{"k":3}]
map={"0":8,"1":12,"k":6}
reverse={"k":3,"0":6,"1":4}
slice={"0":6,"k":3}
max=3
min=1
chunk=[[2,3],[1]]
chunk keys=[[2,3],{"2":1}]
map=[4,6,2]
reverse=[1,3,2]
slice=[3,1]
pop=2
shift=3
left={"j":1}
pop=5
shift=2
left={"k":1}
pop=3
shift=4
left=[6]
pop=1
shift=2
left=[3]
splice={"k":3}
left={"j":1,"l":2}
unshift=3
grown={"0":7,"j":1,"l":2}
splice={"x":2}
left={"k":1,"z":5}
unshift=3
grown={"0":7,"k":1,"z":5}
splice=[4]
left={"0":6,"k":3}
unshift=3
grown={"0":7,"1":6,"k":3}
splice=[2]
left=[3,1]
unshift=3
grown=[7,3,1]
max=2
min=1
chunk=[[1,2]]
chunk keys=[{"k":1,"j":2}]
map={"k":2,"j":4}
reverse={"j":2,"k":1}
slice={"j":2}
pop=5
shift=2
left={"k":1}
splice={"k":3}
left={"j":1}
unshift=2
grown={"0":7,"j":1}
{"x":2,"k":1,"z":5}
"#,
    );
}

/// Sorting, set and merging builtins see the collector's string keys and renumber its list keys.
#[test]
fn test_keyed_closure_collector_sorts_and_combines() {
    assert_clean_output(
        r#"<?php
$show = function (string $label, mixed $value): void { echo $label, '=', json_encode($value), "\n"; };
$sorts = function (...$r) use ($show) {
    $list = $r;
    sort($list);
    $show('sort', $list);
    $list = $r;
    usort($list, fn ($a, $b) => $b <=> $a);
    $show('usort', $list);
    ksort($r);
    $show('ksort', $r);
};
$sets = function (...$r) use ($show) {
    $show('diff', array_diff($r, [1]));
    $show('diff key', array_diff_key($r, ['k' => 0]));
    $show('intersect', array_intersect($r, [1]));
    $show('intersect key', array_intersect_key($r, ['k' => 0]));
    $show('merge', array_merge($r, [5]));
    $show('spread', [...$r, 5]);
};
$unpacked = ['x' => 2, 'k' => 1];
$sorts(k: 3, j: 1, l: 2);
$sorts(...$unpacked);
$sets(k: 3, j: 1, l: 2);
$sets(...$unpacked);
$sets(4, 1, k: 3);
"#,
        r#"sort=[1,2,3]
usort=[3,2,1]
ksort={"j":1,"k":3,"l":2}
sort=[1,2]
usort=[2,1]
ksort={"k":1,"x":2}
diff={"k":3,"l":2}
diff key={"j":1,"l":2}
intersect={"j":1}
intersect key={"k":3}
merge={"k":3,"j":1,"l":2,"0":5}
spread={"k":3,"j":1,"l":2,"0":5}
diff={"x":2}
diff key={"x":2}
intersect={"k":1}
intersect key={"k":1}
merge={"x":2,"k":1,"0":5}
spread={"x":2,"k":1,"0":5}
diff={"0":4,"k":3}
diff key=[4,1]
intersect={"1":1}
intersect key={"k":3}
merge={"0":4,"1":1,"k":3,"2":5}
spread={"0":4,"1":1,"k":3,"2":5}
"#,
    );
}

/// A closure value escapes, so the collector is right however a call with string keys reaches it.
#[test]
fn test_keyed_closure_collector_through_every_callable_route() {
    assert_clean_output(
        r#"<?php
function invoke(callable $f): void {
    $f(k: 3, j: 1);
    $tail = ['q' => str_repeat('ab', 2), 'z' => 'c'];
    $f(...$tail);
    call_user_func_array($f, $tail);
}
class Holder {
    public function __construct(public Closure $callback) {}
    public function own(): void {
        $f = function (...$r) { echo json_encode(array_reverse($r)) . get_class($this) . "\n"; };
        $f(k: 1, j: 2);
    }
}
$largest = function (...$r) { echo json_encode(max($r)), json_encode(array_shift($r)), json_encode($r), "\n"; };
invoke($largest);
invoke($largest(...));
invoke(Closure::fromCallable($largest));
(function (...$r) { echo json_encode(array_pop($r)), "\n"; })(k: 1, j: str_repeat('s', 3));
$table = ['a' => function (...$r) { echo json_encode(array_slice($r, 1)), "\n"; }];
$table['a'](k: 1, j: [2, 3]);
$arrow = fn (...$r) => array_shift($r);
echo $arrow(k: str_repeat('t', 3), j: 9), "\n";
$identity = fn (...$r) => $r;
echo json_encode(array_reverse($identity(k: 1, j: 2))), "\n";
$captured = function (...$r) { return function () use ($r) { return max($r); }; };
echo $captured(k: 4, j: 9)(), "\n";
$lazy = function (...$r) { yield max($r); yield array_pop($r); };
foreach ($lazy(k: str_repeat('u', 2), j: 'v') as $value) { echo $value, "\n"; }
$holder = new Holder(function (...$r) { echo json_encode(array_shift($r)), json_encode($r), "\n"; });
$holder->own();
($holder->callback)(k: 1, j: 2);
$holder->callback->__invoke(z: 4);
"#,
        r#"33{"j":1}
"c""abab"{"z":"c"}
"c""abab"{"z":"c"}
33{"j":1}
"c""abab"{"z":"c"}
"c""abab"{"z":"c"}
33{"j":1}
"c""abab"{"z":"c"}
"c""abab"{"z":"c"}
"sss"
{"j":[2,3]}
ttt
{"j":2,"k":1}
9
v
v
{"j":2,"k":1}Holder
1{"j":2}
4[]
"#,
    );
}

/// Closures called only by position keep working beside closures that receive string keys.
#[test]
fn test_keyed_and_positional_closures_share_one_program() {
    assert_clean_output(
        r#"<?php
$ordered = function (...$r) { asort($r); echo json_encode($r), "\n"; };
$ordered(3, 1, 2);
$ordered(k: 3, j: 1);
$count = function (int ...$r) { arsort($r); echo json_encode($r), "\n"; };
$count(3, 1, 2);
$largest = function (...$r) { echo max($r), "\n"; };
$largest(k: 1, j: 2);
$largest(5, 4);
"#,
        r#"{"1":1,"2":2,"0":3}
{"j":1,"k":3}
{"0":3,"2":2,"1":1}
2
5
"#,
    );
}

/// Every caller fills one `array<mixed>`, so a closure converts its elements to the declared scalar on entry.
#[test]
fn test_closure_variadic_converts_declared_scalar_elements() {
    assert_clean_output(
        r#"<?php
$floats = function (float ...$r) { var_dump($r); };
$floats(1, 2.5);
$floats(a: 1, b: 2.5);
$tail = ['k' => 3];
$floats(...$tail);
call_user_func($floats, 1, 2);
call_user_func_array($floats, ['z' => 3]);
array_map($floats, [1, 2]);
$values = json_decode('["5", true, 1.0, 7]');
$ints = function (int $first, int ...$r) { var_dump($r); };
$ints(1, ...$values);
$ints(1, a: $values[0], b: 3);
$strings = function (string ...$r) { var_dump($r); };
$strings(...$values);
$strings(k: $values[3]);
$bools = function (bool ...$r) { var_dump($r); };
$bools(...$values);
$nullable = function (?float ...$r) { var_dump($r); };
$nullable(1, null);
$nullable(k: 1);
echo json_encode($values), "\n";
"#,
        r#"array(2) {
  [0]=>
  float(1)
  [1]=>
  float(2.5)
}
array(2) {
  ["a"]=>
  float(1)
  ["b"]=>
  float(2.5)
}
array(1) {
  ["k"]=>
  float(3)
}
array(2) {
  [0]=>
  float(1)
  [1]=>
  float(2)
}
array(1) {
  ["z"]=>
  float(3)
}
array(1) {
  [0]=>
  float(1)
}
array(1) {
  [0]=>
  float(2)
}
array(4) {
  [0]=>
  int(5)
  [1]=>
  int(1)
  [2]=>
  int(1)
  [3]=>
  int(7)
}
array(2) {
  ["a"]=>
  int(5)
  ["b"]=>
  int(3)
}
array(4) {
  [0]=>
  string(1) "5"
  [1]=>
  string(1) "1"
  [2]=>
  string(1) "1"
  [3]=>
  string(1) "7"
}
array(1) {
  ["k"]=>
  string(1) "7"
}
array(4) {
  [0]=>
  bool(true)
  [1]=>
  bool(true)
  [2]=>
  bool(true)
  [3]=>
  bool(true)
}
array(2) {
  [0]=>
  float(1)
  [1]=>
  NULL
}
array(1) {
  ["k"]=>
  float(1)
}
["5",true,1,7]
"#,
    );
}

/// An element the declared scalar cannot bind raises a catchable `TypeError` and leaves nothing allocated.
#[test]
fn test_closure_variadic_refuses_unconvertible_elements() {
    assert_clean_output(
        r#"<?php
$ints = function (int ...$r) { echo 'called ', json_encode($r), "\n"; };
$values = json_decode('[3, "4", "word"]');
try {
    $ints(...$values);
} catch (TypeError $e) {
    $message = explode(', called', $e->getMessage())[0];
    echo substr($message, (int) strpos($message, 'Argument')), "\n";
}
try {
    call_user_func_array($ints, ['k' => $values[2]]);
} catch (TypeError $e) {
    $message = explode(', called', $e->getMessage())[0];
    echo substr($message, (int) strpos($message, 'Argument')), "\n";
}
$ints($values[0], k: $values[1]);
"#,
        r#"Argument #3 must be of type int, string given
Argument #1 must be of type int, string given
called {"0":3,"k":4}
"#,
    );
}

/// `array_splice()` clamps its window, keeps string keys, renumbers integer ones and inserts a replacement's values.
#[test]
fn test_array_splice_keeps_string_keys_of_an_exact_array() {
    assert_clean_output(
        r#"<?php
$s = function (...$r) { $x = array_splice($r, 1, 1); echo json_encode([$x, $r]), "\n"; };
$s(k: 3, j: 1, l: 2); $s(1, 2, 3); $s(1, k: 2, l: 3); $s();
$o = function (int $o, ?int $l, ...$r) { $x = array_splice($r, $o, $l); echo json_encode([$x, $r]), "\n"; };
foreach ([[0,null],[0,2],[1,-1],[-2,1],[-9,2],[9,1],[2,0],[-1,null],[0,-5]] as [$a, $b]) { $o($a, $b, 5, k: 'x', j: [1], e: 2.5); $o($a, $b, 5, 6, 7); }
$p = function (...$r) { array_splice($r, 1, 1, 'z'); echo json_encode($r); array_splice($r, 0, 0, ['q' => 8, 9]); echo json_encode($r);
 array_splice(replacement: ['w'], array: $r, offset: -1); echo json_encode($r); array_splice($r, 1); echo json_encode($r), "\n"; return array_splice($r, 0); };
echo json_encode($p(k: 3, j: str_repeat('a', 3), l: [2])), "\n"; echo json_encode($p(1, 2, 3)), "\n";
$c = function (...$r) { $copy = $r; $f = function () use (&$r) { return array_splice($r, 0, 1); }; echo json_encode($f()), json_encode($r), json_encode($copy), "\n"; };
$c(a: str_repeat('b', 2), c: 1);
$v = function (mixed $rep, ...$r) { array_splice($r, 0, 1, $rep); echo json_encode($r), "\n"; }; $v(null, a: 1, b: 2); $v(7, a: 1, b: 2); $v([4, 'x' => 5], a: 1, b: 2);
"#,
        r#"[{"j":1},{"k":3,"l":2}]
[[2],[1,3]]
[{"k":2},{"0":1,"l":3}]
[[],[]]
[{"0":5,"k":"x","j":[1],"e":2.5},[]]
[[5,6,7],[]]
[{"0":5,"k":"x"},{"j":[1],"e":2.5}]
[[5,6],[7]]
[{"k":"x","j":[1]},{"0":5,"e":2.5}]
[[6],[5,7]]
[{"j":[1]},{"0":5,"k":"x","e":2.5}]
[[6],[5,7]]
[{"0":5,"k":"x"},{"j":[1],"e":2.5}]
[[5,6],[7]]
[[],{"0":5,"k":"x","j":[1],"e":2.5}]
[[],[5,6,7]]
[[],{"0":5,"k":"x","j":[1],"e":2.5}]
[[],[5,6,7]]
[{"e":2.5},{"0":5,"k":"x","j":[1]}]
[[7],[5,6]]
[[],{"0":5,"k":"x","j":[1],"e":2.5}]
[[],[5,6,7]]
{"k":3,"0":"z","l":[2]}{"0":8,"1":9,"k":3,"2":"z","l":[2]}{"0":8,"1":9,"k":3,"2":"z","3":"w"}[8]
[8]
[1,"z",3][8,9,1,"z",3][8,9,1,"z","w"][8]
[8]
{"a":"bb"}{"c":1}{"a":"bb","c":1}
{"b":2}
{"0":7,"b":2}
{"0":4,"1":5,"b":2}
"#,
    );
}

/// Sorts that keep keys, and `shuffle()`, change the collector whatever its layout, also when the comparator throws.
#[test]
fn test_key_preserving_sorts_and_shuffle_of_a_keyed_closure_collector() {
    assert_clean_output(
        r#"<?php
$f = function (...$r) {
  $a = $r; asort($a); echo json_encode($a); $a = $r; arsort($a); echo json_encode($a);
  $a = $r; uasort($a, fn ($x, $y) => $y <=> $x); echo json_encode($a);
  $a = $r; uksort(callback: fn ($x, $y) => strcmp((string) $y, (string) $x), array: $a); echo json_encode($a);
  $a = $r; echo shuffle($a) ? 'T' : 'F', count($a), json_encode(array_keys($a)), max($a), "\n"; echo json_encode($r), "\n";
};
$f(k: 3, j: 1, l: 2); $f(3, 1, 2); $f(1, z: 3, y: 2); $f(...['b' => 'xx', 'a' => str_repeat('y', 2)]);
$t = function (...$r) { try { uasort($r, function ($a, $b) { throw new Exception('no'); }); } catch (Exception $e) { echo $e->getMessage(), count($r), "\n"; } };
$t(a: 1, b: str_repeat('q', 3)); $t(1, 2);
$n = 0; $u = function (...$r) use (&$n) { uasort($r, function ($a, $b) use (&$n) { $n++; return $a <=> $b; }); return $r; };
echo json_encode($u(a: 2, b: 1)), $n > 0 ? 'y' : 'n', "\n";
$ref = function (...$r) { $g = function () use (&$r) { asort($r); }; $g(); echo json_encode($r), "\n"; }; $ref(a: 2, b: 1);
"#,
        r#"{"j":1,"l":2,"k":3}{"k":3,"l":2,"j":1}{"k":3,"l":2,"j":1}{"l":2,"k":3,"j":1}T3[0,1,2]3
{"k":3,"j":1,"l":2}
{"1":1,"2":2,"0":3}{"0":3,"2":2,"1":1}{"0":3,"2":2,"1":1}{"2":2,"1":1,"0":3}T3[0,1,2]3
[3,1,2]
{"0":1,"y":2,"z":3}{"z":3,"y":2,"0":1}{"z":3,"y":2,"0":1}{"z":3,"y":2,"0":1}T3[0,1,2]3
{"0":1,"z":3,"y":2}
{"b":"xx","a":"yy"}{"a":"yy","b":"xx"}{"a":"yy","b":"xx"}{"b":"xx","a":"yy"}T2[0,1]yy
{"b":"xx","a":"yy"}
no2
no2
{"b":1,"a":2}y
{"b":1,"a":2}
"#,
    );
}

/// A declared `array` parameter holds a list or a hash too, so it takes the same paths.
#[test]
fn test_builtins_on_plain_array_parameters_read_either_layout() {
    assert_clean_output(
        r#"<?php
function p(array $r) { asort($r); echo json_encode($r); arsort($r); echo json_encode($r); uksort($r, fn ($a, $b) => $a <=> $b); echo json_encode($r);
 echo json_encode(array_diff($r, [1])), json_encode(array_diff([1, 3], $r)), json_encode(array_intersect_key($r, $r)), json_encode(array_chunk($r, 2, true));
 $x = array_splice($r, 1, 1); echo json_encode([$x, $r]), "\n"; }
p([3, 1, 2]); p(['a' => 3, 'b' => 1, 'c' => 2]); p([1 => 'q', 'z' => 'r', 5 => 's']); p([]); p([1.5, 0.5]); p([true, false]);
function s(array &$r) { $x = array_splice($r, 0, 1); asort($r); return $x; }
function m(array $v) { echo json_encode(s($v)), json_encode($v), "\n"; } m(['a' => 5, 'b' => 4, 'c' => 1]); m([5, 4, 1]);
class Q { public array $items = []; function t() { $x = array_splice($this->items, 0, 1); echo json_encode([$x, $this->items]), "\n"; } }
(new Q)->t(); $x = array_slice($argv, 1, 1, true); function q(array $r) { echo json_encode(array_slice($r, 1, 1, true)), json_encode(array_slice($r, -1, null, true)); } q([1, 2]); q(["a" => 1, 5 => 2, 6 => 3]);
"#,
        r#"{"1":1,"2":2,"0":3}{"0":3,"2":2,"1":1}[3,1,2]{"0":3,"2":2}[][3,1,2][[3,1],{"2":2}][[1],[3,2]]
{"b":1,"c":2,"a":3}{"a":3,"c":2,"b":1}{"a":3,"b":1,"c":2}{"a":3,"c":2}[]{"a":3,"b":1,"c":2}[{"a":3,"b":1},{"c":2}][{"b":1},{"a":3,"c":2}]
{"1":"q","z":"r","5":"s"}{"5":"s","z":"r","1":"q"}{"1":"q","5":"s","z":"r"}{"1":"q","5":"s","z":"r"}[1,3]{"1":"q","5":"s","z":"r"}[{"1":"q","5":"s"},{"z":"r"}][["s"],{"0":"q","z":"r"}]
[][][][][1,3][][][[],[]]
{"1":0.5,"0":1.5}[1.5,0.5][1.5,0.5][1.5,0.5][1,3][1.5,0.5][[1.5,0.5]][[0.5],[1.5]]
{"1":false,"0":true}[true,false][true,false]{"1":false}{"1":3}[true,false][[true,false]][[false],[true]]
{"a":5}{"c":1,"b":4}
[5]{"1":1,"0":4}
[[],[]]
{"1":2}{"1":2}{"5":2}{"6":3}"#,
    );
}

/// Set and merging builtins read the collector's keys as a later operand too.
#[test]
fn test_keyed_closure_collector_as_second_operand() {
    assert_clean_output(
        r#"<?php
$f = function (...$r) { $l = [3, 'k' => 1]; $l2 = ['k' => 9, 'x' => 2]; echo json_encode(array_diff($l, $r)), json_encode(array_diff_key($l2, $r)), json_encode(array_intersect($l2, $r)), json_encode(array_intersect_key($l2, $r)), json_encode(array_merge([1, 2], $r)), json_encode(array_merge(['k' => 1], $r)), json_encode(array_diff_key($r, $r)), json_encode($r + ['m' => 1]), in_array(2, $r) ? 'y' : 'n', array_key_exists('k', $r) ? 'y' : 'n', implode(',', $r), "\n"; };
$f(k: 1, j: 2); $f(1, 2); $f(2, k: 1); $t = ['x' => 2]; $f(...$t);
"#,
        r#"[3]{"x":2}{"x":2}{"k":9}{"0":1,"1":2,"k":1,"j":2}{"k":1,"j":2}[]{"k":1,"j":2,"m":1}yy1,2
[3]{"k":9,"x":2}{"x":2}[][1,2,1,2]{"k":1,"0":1,"1":2}[]{"0":1,"1":2,"m":1}yn1,2
[3]{"x":2}{"x":2}{"k":9}{"0":1,"1":2,"2":2,"k":1}{"k":1,"0":2}[]{"0":2,"k":1,"m":1}yy2,1
{"0":3,"k":1}{"k":9}{"x":2}{"x":2}{"0":1,"1":2,"x":2}{"k":1,"x":2}[]{"x":2,"m":1}yn2
"#,
    );
}

/// A slice or splice of a hash with PHP references owns the cells it copies, so releasing it leaves the referenced variables alone.
#[test]
fn test_slicing_a_keyed_array_retains_its_reference_cells() {
    assert_clean_output(
        r#"<?php
function s(array &$a) { return array_splice($a, 0, 1); }
$v = str_repeat('v', 2); $w = str_repeat('w', 2);
$h = ['a' => &$v, 'b' => 2, 'c' => &$w];
echo json_encode(s($h)), json_encode($h), "\n";
$l = [1, 2, 3]; $r = &$l[1]; $r = 9; echo json_encode(s($l)), json_encode($l), "\n"; $r = 5; echo json_encode($l), $v, $w, "\n";
$f = function (array $a) { $x = array_slice($a, 0, 2); $a = [1]; return $x; };
$p = ['a' => &$v, 'b' => &$w, 'c' => 3]; $f($p); $z = $f($p); $n = [1, 2]; $q = &$n[0]; $q = 7; echo json_encode($z), $v, $w, "\n"; $v = 'new'; echo json_encode($p), "\n";
"#,
        r#"{"a":"vv"}{"b":2,"c":"ww"}
[1][9,3]
[5,3]vvww
{"a":"vv","b":"ww"}vvww
{"a":"new","b":"ww","c":3}
"#,
    );
}

/// A nullable array that lost its null in a `??` keeps its keys in the same builtins, typed or not.
#[test]
fn test_key_preserving_builtins_on_a_coalesced_nullable_array() {
    assert_clean_output(
        r#"<?php
function c(?array $a, bool $n) { $x = $n ? null : [1, 2, 3]; $y = $x ?? [4, 5]; echo json_encode(array_chunk($y, 2, true)), json_encode(array_slice($y, 1, 1, true)), "\n"; $a = $a ?? ['z' => 1, 'q' => 2]; echo json_encode(array_chunk($a, 1, true)), "\n"; }
c(null, true); c([3, 4], false); c(['a' => 5], false);
function d(?array $a) { $a = $a ?? ['z' => 1, 'q' => 2]; echo json_encode(array_diff($a, [1])), json_encode(array_intersect_key($a, ['z' => 0])), json_encode(array_slice($a, 1, null, true)), "\n"; asort($a); echo json_encode($a), json_encode(array_splice($a, 0, 1)), json_encode($a), "\n"; }
d(null); d([3, 1]); d(['a' => 5, 'z' => 1]);
"#,
        r#"[[4,5]]{"1":5}
[{"z":1},{"q":2}]
[[1,2],{"2":3}]{"1":2}
[[3],{"1":4}]
[[1,2],{"2":3}]{"1":2}
[{"a":5}]
{"q":2}{"z":1}{"q":2}
{"z":1,"q":2}{"z":1}{"q":2}
[3][]{"1":1}
{"1":1,"0":3}[1][3]
{"a":5}{"z":1}{"z":1}
{"z":1,"a":5}{"z":1}{"a":5}
"#,
    );
}

/// A `mixed` offset is converted before it is compared or added, for a hash and a list.
#[test]
fn test_array_splice_binds_its_offset_as_an_integer() {
    assert_clean_output(
        r#"<?php
function f(array $a, mixed $o, mixed $l) { $r = array_splice($a, $o, $l); echo json_encode($r), json_encode($a), "\n"; }
$h = ['a' => 1, 'b' => 2, 'c' => 3, 'd' => 4];
f($h, -1.5, 1); f($h, "-2", "1"); f($h, 1.9, null); f([1, 2, 3, 4], -1.5, 1); f($h, true, 1);
"#,
        r#"{"d":4}{"a":1,"b":2,"c":3}
{"c":3}{"a":1,"b":2,"d":4}
{"b":2,"c":3,"d":4}{"a":1}
[4][1,2,3]
{"b":2}{"a":1,"c":3,"d":4}
"#,
    );
}

/// An argument that replaces the array by reference decides what `uasort()` and `uksort()` sort.
#[test]
fn test_key_preserving_user_sorts_read_the_array_after_their_arguments() {
    assert_clean_output(
        r#"<?php
function prepare(array &$a) { $a = ['q' => 9, 'p' => 4]; return fn($x, $y) => $x <=> $y; }
function f(array $a) { uasort($a, prepare($a)); echo json_encode($a), "\n"; }
function g(array $a) { uksort($a, prepare($a)); echo json_encode($a), "\n"; }
f(['x' => 3, 'y' => 1]); g(['x' => 3, 'y' => 1]);
"#,
        r#"{"p":4,"q":9}
{"p":4,"q":9}
"#,
    );
}

/// The working array wins over a replacement the throwing comparator made.
#[test]
fn test_key_preserving_user_sorts_publish_when_the_comparator_throws() {
    assert_clean_output(
        r#"<?php
function f(array $a) { try { uasort($a, function ($x, $y) use (&$a) { $a = ['new' => 1]; throw new Exception("t"); }); } catch (Exception $e) { echo $e->getMessage(), json_encode($a), "\n"; } }
function g(array $a) { try { uksort($a, function ($x, $y) use (&$a) { $a = ['new' => 1]; throw new Exception("t"); }); } catch (Exception $e) { echo $e->getMessage(), json_encode($a), "\n"; } }
f(['x' => 3, 'y' => 1]); g(['x' => 3, 'y' => 1]);
"#,
        r#"t{"x":3,"y":1}
t{"x":3,"y":1}
"#,
    );
}

/// A generator closure raises the `TypeError` before its body starts, and still converts its elements.
#[test]
fn test_scalar_variadic_of_a_generator_closure_is_checked_at_the_call() {
    assert_clean_output(
        r#"<?php
$f = function (int ...$r) { echo "body\n"; foreach ($r as $k => $v) { yield $k => $v; } };
$v = $argc > 0 ? ["zz"] : [1];
try { $g = $f(...$v); echo "made\n"; foreach ($g as $x) {} } catch (TypeError $e) { echo "TypeError\n"; }
$w = $argc > 0 ? ["5", "k" => "6"] : [1];
$g = $f(...$w); echo "made\n"; foreach ($g as $k => $x) { var_dump($k, $x); }
"#,
        r#"TypeError
made
body
int(0)
int(5)
string(1) "k"
int(6)
"#,
    );
}

/// Named arguments, properties, builtin comparator names and a coalesced nullable array.
#[test]
fn test_named_splice_and_user_sort_arguments_on_an_exact_array() {
    assert_clean_output(
        r#"<?php
function f(array $a) { $r = array_splice(length: 1, array: $a, offset: 1); echo json_encode($r), json_encode($a); $r = array_splice($a, replacement: ["n", "m"], offset: 1); echo json_encode($r), json_encode($a), "\n"; }
f(['a' => 1, 'b' => 2, 'c' => 3]); f([1, 2, 3]);
class P { public array $h = ['x' => 3, 'y' => 1]; public static array $s = ['x' => 3, 'y' => 1]; function go() { uasort($this->h, fn($a, $b) => $a <=> $b); uksort(P::$s, fn($a, $b) => strcmp($b, $a)); echo json_encode([$this->h, P::$s]), "\n"; } }
(new P)->go();
function g(array $a) { uasort(callback: fn(int $x, int $y) => $x <=> $y, array: $a); echo json_encode($a); uksort($a, 'strcmp'); echo json_encode($a), "\n"; }
g(['x' => 3, 'y' => 1]); g(['b' => 'q', 'a' => 'r'] === [] ? [] : ['b' => 7, 'a' => 5]);
function n(?array $a) { $a = $a ?? ['z' => 2, 'q' => 1]; uasort($a, fn($x, $y) => $x <=> $y); echo json_encode($a), "\n"; } n(null); n([3, 1]);
function s(array $a) { usort($a, 'strcmp'); echo json_encode($a); uksort($a, 'strcmp'); echo json_encode($a); $f = 'strcmp'; uasort($a, $f); echo json_encode($a), "\n"; }
s(["b", "a", "c"]);
"#,
        r#"{"b":2}{"a":1,"c":3}{"c":3}{"a":1,"0":"n","1":"m"}
[2][1,3][3][1,"n","m"]
[{"y":1,"x":3},{"y":1,"x":3}]
{"y":1,"x":3}{"x":3,"y":1}
{"a":5,"b":7}{"a":5,"b":7}
{"q":1,"z":2}
{"1":1,"0":3}
["a","b","c"]["a","b","c"]["a","b","c"]
"#,
    );
}

/// `__toString()` runs, and may throw, before the generator is returned, even if it is never read.
#[test]
fn test_generator_closure_converts_its_scalar_variadic_at_the_call() {
    assert_clean_output(
        r#"<?php
class T { function __toString(): string { echo "conv "; return "t"; } }
class X { function __toString(): string { throw new Exception("boom"); } }
$f = function (string ...$r) { echo "body "; foreach ($r as $k => $v) { yield $k => $v; } };
function id(mixed $m): mixed { return $m; }
$g = $f(id(new T), k: id(new T)); echo "made\n"; foreach ($g as $k => $v) { var_dump($k, $v); }
$g = $f(id(new T)); echo "unread\n";
try { $g = $f(id(new X)); echo "made\n"; } catch (Exception $e) { echo $e->getMessage(), "\n"; }
"#,
        r#"conv conv made
body int(0)
string(1) "t"
string(1) "k"
string(1) "t"
conv unread
boom
"#,
    );
}

/// Captures, a reference, nullable elements and stack-passed parameters survive the conversion.
#[test]
fn test_generator_closure_keeps_its_other_arguments_beside_a_converted_variadic() {
    assert_clean_output(
        r#"<?php
class T { function __construct(public string $n) {} function __toString(): string { echo "conv{$this->n} "; return "t" . $this->n; } }
function id(mixed $m): mixed { return $m; }
$c = "cap" . strlen("abc"); $ref = 1;
$f = function (int $a, string $s, ?string ...$r) use ($c, &$ref) { $ref++; $r["z"] = "added"; yield $a . $s . $c; foreach ($r as $k => $v) { yield $k => $v; } return count($r); };
$g = $f(1, "s", id(new T("1")), null, id(5), k: id(new T("2"))); echo "made $ref\n"; foreach ($g as $k => $v) { echo $k, "=", var_export($v, true), "\n"; } echo $ref, $g->getReturn(), "\n";
$h = $f(2, "u"); foreach ($h as $v) { echo $v, "\n"; }
$l = $f(3, "w", id(new T("3"))); unset($l); echo "dropped\n";
$many = function (int $a, int $b, int $c, int $d, int $q, float $x, float ...$r) { yield $a + $q + $x; yield $r; };
foreach ($many(1, 2, 3, 4, 6, 0.5, id(1), id("2.5"), n: id(3)) as $v) { var_dump($v); }
$pos = function (bool ...$r) { yield $r; }; foreach ($pos(id(1), id("")) as $v) { var_dump($v); }
class K { public $p = "p"; function go() { return function (int ...$r) { $q = $this->p; yield $q; yield array_sum($r); }; } }
foreach ((new K)->go()(id("4"), id(5)) as $v) { echo $v, "\n"; }
"#,
        r#"conv1 conv2 made 1
0='1scap3'
0='t1'
1=NULL
2='5'
k='t2'
z='added'
25
2ucap3
added
conv3 dropped
float(7.5)
array(3) {
  [0]=>
  float(1)
  [1]=>
  float(2.5)
  ["n"]=>
  float(3)
}
array(2) {
  [0]=>
  bool(true)
  [1]=>
  bool(false)
}
p
9
"#,
    );
}

/// A nullable array that lost its null in a `??` works after the first operand too.
#[test]
fn test_hash_set_builtins_take_a_coalesced_array_as_a_later_operand() {
    assert_clean_output(
        r#"<?php
function f(array $a, ?array $b) { return array_diff($a, $b ?? []); }
function g(array $a, ?array $b) { return array_intersect_key($a, $b ?? ['z' => 1]); }
function h(?array $b) { return [array_diff_key(['p' => 1, 'q' => 3], $b ?? []), array_intersect([1, 2], $b ?? [2])]; }
echo json_encode([f([1, 2], null), f(['a' => 1, 'b' => 2], [1]), g(['z' => 5, 'y' => 6], null), g(['z' => 5, 'y' => 6], ['y' => 0]), h(null), h(['q' => 1])]), "\n";
"#,
        r#"[[1,2],{"b":2},{"z":5},{"y":6},[{"p":1,"q":3},{"1":2}],[{"p":1},[1]]]
"#,
    );
}

/// A `mixed` operand is checked at run time and raises the `TypeError` PHP does.
#[test]
fn test_hash_set_builtins_reject_a_later_operand_that_is_not_an_array() {
    assert_clean_output(
        r#"<?php
function f(array $a, mixed $b) { return array_diff($a, $b); }
function g(array $a, mixed $b) { return array_intersect_key($a, $b); }
function id(mixed $m): mixed { return $m; }
foreach ([5, "x", null, [1], ['a' => 1]] as $m) {
  try { echo json_encode(f(['a' => 1, 'b' => str_repeat("z", 3)], $m)), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
  try { echo json_encode(g(['a' => 1, 'b' => 2], $m)), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
"#,
        r#"array_diff(): Argument #2 must be of type array, int given
array_intersect_key(): Argument #2 must be of type array, int given
array_diff(): Argument #2 must be of type array, string given
array_intersect_key(): Argument #2 must be of type array, string given
array_diff(): Argument #2 must be of type array, null given
array_intersect_key(): Argument #2 must be of type array, null given
{"b":"zzz"}
[]
{"b":"zzz"}
{"a":1}
"#,
    );
}

/// A program with positional calls only reads the raw collector, which must stay a list.
#[test]
fn test_generator_closure_converts_a_positional_variadic_in_place() {
    assert_clean_output(
        r#"<?php
function id(mixed $m): mixed { return $m; }
$f = function (int ...$r) { yield array_sum($r); foreach ($r as $k => $v) { yield $k => $v; } };
foreach ($f(id("4"), 5) as $k => $v) { var_dump($k, $v); }
$s = function (string ...$r) { yield count($r); yield $r[0]; yield $r[1]; $r[] = "z"; yield implode(",", $r); };
foreach ($s(id(4), id("a")) as $v) { var_dump($v); }
$l = [id(1), id("2")]; foreach ($f(...$l) as $v) { echo $v, ";"; } var_dump($l);
$n = function (?float ...$r) { yield $r; }; foreach ($n(id(1), null) as $v) { var_dump($v); }
foreach ($f() as $v) { var_dump($v); }
class K { public $p = "p"; function go() { return function (int ...$r) { $q = $this->p; yield $q; yield $r[1]; }; } }
foreach ((new K)->go()(id("4"), id(5)) as $v) { var_dump($v); }
"#,
        r#"int(0)
int(9)
int(0)
int(4)
int(1)
int(5)
int(2)
string(1) "4"
string(1) "a"
string(5) "4,a,z"
3;1;2;array(2) {
  [0]=>
  int(1)
  [1]=>
  string(1) "2"
}
array(2) {
  [0]=>
  float(1)
  [1]=>
  NULL
}
int(0)
string(1) "p"
int(5)
"#,
    );
}

/// Converting elements keeps a positional collector a list for the body and for what it returns.
#[test]
fn test_closure_converts_a_positional_variadic_in_place() {
    assert_clean_output(
        r#"<?php
function id(mixed $m): mixed { return $m; }
$f = function (int ...$r) { return $r; };
$x = $f(id("4"), 5); var_dump($x[0], $x[1], $x);
$s = function (string ...$r) { sort($r); $r[] = "z"; return implode(",", $r); };
echo $s(id(4), "a", id(1)), "\n";
$m = function (float ...$r) { return array_map(fn($v) => $v * 2, $r); };
var_dump($m(id(1), id("2.5"))); $l = [id(1), id(2)]; var_dump(max($f(...$l)), $l);
$n = function (?bool ...$r) { foreach ($r as $k => $v) { var_dump($k, $v); } }; $n(id(1), null, id("")); $n();
class K { public $p = "p"; function go() { return function (int ...$r) { $q = $this->p; return $r; }; } }
var_dump((new K)->go()(id("4"), 5)[0]);
"#,
        r#"int(4)
int(5)
array(2) {
  [0]=>
  int(4)
  [1]=>
  int(5)
}
1,4,a,z
array(2) {
  [0]=>
  float(2)
  [1]=>
  float(5)
}
int(2)
array(2) {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
int(0)
bool(true)
int(1)
NULL
int(2)
bool(false)
int(4)
"#,
    );
}

/// Only the first operand of a slice or chunk is an array: a `mixed` offset, length or size is not.
#[test]
fn test_key_preserving_slices_take_boxed_bounds() {
    assert_clean_output(
        r#"<?php
function f(array $a, mixed $offset) { return array_slice($a, $offset, null, true); }
function g(array $a, mixed $offset, mixed $length) { return array_slice($a, $offset, $length, true); }
function h(array $a, mixed $size) { return array_chunk($a, $size, true); }
function i(array $a, mixed $size) { return array_chunk($a, $size); }
function j(array $a, ?int $offset, ?int $length) { return array_slice($a, $offset ?? 1, $length, true); }
foreach ([[1, 2, 3], ['a' => 1, 'b' => str_repeat("z", 3), 'c' => 3]] as $a) {
  echo json_encode([f($a, 1), g($a, 1, 1), g($a, "1", null), h($a, 2), i($a, 2), j($a, null, 1), j($a, 2, null)]), "\n";
}
$r = function (...$r) { return [f($r, 1), g($r, 0, 2), h($r, 2)]; };
echo json_encode([$r(1, 2, 3), $r(x: 1, y: 2, z: 3)]), "\n";
"#,
        r#"[{"1":2,"2":3},{"1":2},{"1":2,"2":3},[[1,2],{"2":3}],[[1,2],[3]],{"1":2},{"2":3}]
[{"b":"zzz","c":3},{"b":"zzz"},{"b":"zzz","c":3},[{"a":1,"b":"zzz"},{"c":3}],[[1,"zzz"],[3]],{"b":"zzz"},{"c":3}]
[[{"1":2,"2":3},[1,2],[[1,2],{"2":3}]],[{"y":2,"z":3},{"x":1,"y":2},[{"x":1,"y":2},{"z":3}]]]
"#,
    );
}

/// A `mixed` size is converted to an integer; its cell address used to be read as the size.
#[test]
fn test_array_chunk_takes_a_boxed_size() {
    assert_clean_output(
        r#"<?php
function id(mixed $m): mixed { return $m; }
function by(mixed $s) { return [array_chunk([1, 2, 3], $s), array_chunk([1, 2, 3], $s, true), array_chunk(["a" => 1, "b" => 2, "c" => 3], $s), array_chunk(["a" => 1, "b" => 2, "c" => 3], $s, true)]; }
echo json_encode(by(2)), json_encode(by("1")), "\n";
echo json_encode(array_chunk([1.5, 2.5, 3.5], id(2))), json_encode(array_chunk([1.5, 2.5, 3.5], id("2"), true)), "\n";
$r = function (...$r) { return [array_chunk($r, id(2)), array_chunk($r, id("2"), true)]; };
echo json_encode([$r(1, 2, 3), $r(x: 1, y: 2, z: 3)]), "\n";
function one(mixed $s) { return array_chunk([1, 2, 3], $s); }
foreach ([0, -1] as $bad) { try { one($bad); } catch (ValueError $e) { echo $e->getMessage(), "\n"; } }
"#,
        r#"[[[1,2],[3]],[[1,2],{"2":3}],[[1,2],[3]],[{"a":1,"b":2},{"c":3}]][[[1],[2],[3]],[[1],{"1":2},{"2":3}],[[1],[2],[3]],[{"a":1},{"b":2},{"c":3}]]
[[1.5,2.5],[3.5]][[1.5,2.5],{"2":3.5}]
[[[[1,2],[3]],[[1,2],{"2":3}]],[[[1,2],[3]],[{"x":1,"y":2},{"z":3}]]]
array_chunk(): Argument #2 ($length) must be greater than 0
array_chunk(): Argument #2 ($length) must be greater than 0
"#,
    );
}

/// A lossy `int` element raises PHP's precision deprecation, at the call for a generator.
///
/// Not run under heap debug: an installed error handler is still live at exit.
#[test]
fn test_closure_int_variadic_reports_lossy_conversions() {
    let out = compile_and_run(
        r#"<?php
set_error_handler(function ($n, $m) { echo "[$n $m]\n"; return true; });
$f = function (int ...$r) { var_dump($r[0]); };
$v = $argc > 0 ? [1.5] : [1]; $w = $argc > 0 ? ["2.5"] : [1]; $x = $argc > 0 ? [3.0] : [1];
$f(...$v); $f(...$w); $f(...$x);
$g = function (int ...$r) { yield $r[0]; };
$h = $g(...$v); echo "made\n"; foreach ($h as $x) { var_dump($x); }
"#,
    );
    assert_eq!(
        out,
        r#"[8192 Implicit conversion from float 1.5 to int loses precision]
int(1)
[8192 Implicit conversion from float-string "2.5" to int loses precision]
int(2)
int(3)
[8192 Implicit conversion from float 1.5 to int loses precision]
made
int(1)
"#,
    );
}
