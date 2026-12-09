//! Purpose:
//! Regression tests for the final-round array/lowering review findings (batch 1).
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every expected output is `php -n` 8.5's own output for the same fixture.

use crate::support::*;

/// `array_merge_recursive` selected by a run-time name takes any number of arrays through its
/// callable wrapper (php-src gh17409 reaches it this way). Output is `php -n` 8.5.6.
#[test]
fn test_array_merge_recursive_through_a_runtime_name_takes_any_number_of_arrays() {
    let source = r#"<?php
$f = $argc > 0 ? 'array_merge_recursive' : 'strlen';
echo json_encode($f(['a' => [1], 5 => 'x'])), '|';
echo json_encode($f(['a' => [1], 'b' => 2], ['a' => [3], 'b' => 4])), '|';
echo json_encode($f(['k' => 'v'], ['k' => 'w'], ['k' => ['z']])), '|';
echo json_encode($f());
"#;
    for out in [compile_and_run(source), without_ir_opt(|| compile_and_run(source))] {
        assert_eq!(out, r#"{"a":[1],"0":"x"}|{"a":[1,3],"b":[2,4]}|{"k":["v","w","z"]}|[]"#);
    }
}

/// Every variadic builtin named at run time answers any number of operands, the zero- and
/// one-operand forms included, instead of the fixed count the shared descriptor lowered it with.
/// Output is `php -n` 8.5.6.
#[test]
fn test_variadic_builtins_named_at_run_time_take_any_number_of_operands() {
    let source = r#"<?php
$names = $argc > 0
    ? ['array_replace', 'array_replace_recursive', 'array_diff', 'array_intersect', 'array_diff_key', 'array_intersect_key', 'array_diff_assoc', 'array_intersect_assoc']
    : [];
foreach ($names as $n) {
    $a = ['a' => 1, 'b' => 2, 5 => 7, 6 => 8];
    echo $n, ' ', json_encode([$n($a), $n($a, ['b' => 2, 5 => 7]), $n($a, ['b' => 2], [5 => 7], ['q' => 1])]), "\n";
}
$m = $argc > 0 ? 'array_merge_recursive' : 'strlen';
$b = ['a' => [1], 'b' => 2, 5 => 7];
echo json_encode([$m(), $m($b), $m($b, ['a' => [3], 'b' => 2]), $m($b, ['b' => 2], ['a' => [1]])]), "\n";
$s = $argc > 0 ? 'sprintf' : 'strlen';
echo json_encode([$s('x'), $s('%s-%s', 'p', 'q')]), "\n";
"#;
    let expected = concat!(
        "array_replace [{\"a\":1,\"b\":2,\"5\":7,\"6\":8},{\"a\":1,\"b\":2,\"5\":7,\"6\":8},{\"a\":1,\"b\":2,\"5\":7,\"6\":8,\"q\":1}]\n",
        "array_replace_recursive [{\"a\":1,\"b\":2,\"5\":7,\"6\":8},{\"a\":1,\"b\":2,\"5\":7,\"6\":8},{\"a\":1,\"b\":2,\"5\":7,\"6\":8,\"q\":1}]\n",
        "array_diff [{\"a\":1,\"b\":2,\"5\":7,\"6\":8},{\"a\":1,\"6\":8},{\"6\":8}]\n",
        "array_intersect [{\"a\":1,\"b\":2,\"5\":7,\"6\":8},{\"b\":2,\"5\":7},[]]\n",
        "array_diff_key [{\"a\":1,\"b\":2,\"5\":7,\"6\":8},{\"a\":1,\"6\":8},{\"a\":1,\"6\":8}]\n",
        "array_intersect_key [{\"a\":1,\"b\":2,\"5\":7,\"6\":8},{\"b\":2,\"5\":7},[]]\n",
        "array_diff_assoc [{\"a\":1,\"b\":2,\"5\":7,\"6\":8},{\"a\":1,\"6\":8},{\"a\":1,\"6\":8}]\n",
        "array_intersect_assoc [{\"a\":1,\"b\":2,\"5\":7,\"6\":8},{\"b\":2,\"5\":7},[]]\n",
        "[[],{\"a\":[1],\"b\":2,\"0\":7},{\"a\":[1,3],\"b\":[2,2],\"0\":7},{\"a\":[1,1],\"b\":[2,2],\"0\":7}]\n",
        "[\"x\",\"p-q\"]\n",
    );
    for out in [compile_and_run(source), without_ir_opt(|| compile_and_run(source))] {
        assert_eq!(out, expected);
    }
}

/// The wrapper forwards the whole variadic tail: ten operands per family reach the builtin as php
/// passes them. Output is `php -n` 8.5.6.
#[test]
fn test_variadic_builtins_named_at_run_time_take_ten_operands() {
    let source = r#"<?php
$s = $argc > 0 ? 'sprintf' : 'strlen';
echo $s('%s%s%s%s%s%s%s%s%s%s%s', 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11), "\n";
$p = $argc > 0 ? 'pack' : 'strlen';
echo bin2hex($p('C*', 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11)), "\n";
$x = $argc > 0 ? 'max' : 'strlen';
echo $x(1, 5, 3, 9, 2, 8, 4, 7, 6, 0, 10), "\n";
$r = $argc > 0 ? 'array_replace' : 'strlen';
echo json_encode($r([1], [2], [3], [4], [5], [6], [7], [8], [9], [10])), "\n";
$m = $argc > 0 ? 'array_merge_recursive' : 'strlen';
echo json_encode($m(['a' => [1]], ['a' => [2]], [3], [4], [5], [6], [7], [8], [9], ['a' => [10]])), "\n";
$d = $argc > 0 ? 'array_diff' : 'strlen';
echo json_encode($d([1, 2, 3, 4, 5, 6, 7, 8, 9, 10], [1], [2], [3], [4], [5], [6], [7], [8], [9])), "\n";
$k = $argc > 0 ? 'array_intersect_key' : 'strlen';
echo json_encode($k(['a' => 1, 'b' => 2], ['a' => 1], ['a' => 1], ['a' => 1], ['a' => 1], ['a' => 1], ['a' => 1], ['a' => 1], ['a' => 1], ['a' => 1])), "\n";
$c = $argc > 0 ? 'call_user_func' : 'strlen';
echo $c('sprintf', '%s%s%s%s%s%s%s%s%s', 1, 2, 3, 4, 5, 6, 7, 8, 9), "\n";
"#;
    let expected = concat!(
        "1234567891011\n",
        "0102030405060708090a0b\n",
        "10\n",
        "[10]\n",
        "{\"a\":[1,2,10],\"0\":3,\"1\":4,\"2\":5,\"3\":6,\"4\":7,\"5\":8,\"6\":9}\n",
        "{\"9\":10}\n",
        "{\"a\":1}\n",
        "123456789\n",
    );
    for out in [compile_and_run(source), without_ir_opt(|| compile_and_run(source))] {
        assert_eq!(out, expected);
    }
}

/// `$GLOBALS['x'][] = v` inside a function appends to the global array instead of replacing it
/// with a fresh one (the alias has no local slot, so the append seeded an empty array first).
#[test]
fn test_globals_alias_append_keeps_existing_elements() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
$x = ['a', 'b'];
$n = null;
function f() { $GLOBALS['x'][] = 'c'; $GLOBALS['x'][0] = 'z'; echo count($GLOBALS['x']), "\n"; }
f();
echo implode(",", $x), "\n";
function h() { $GLOBALS['n'][] = 'q'; }
h();
echo json_encode($n), "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "3\nz,b,c\n[\"q\"]\n");
}

/// `unset($a[$k][$j])` over a nested typed array shortens the child into a sparse hash; the
/// parent used to be typed `array<array<int>>` and the write-back was refused at codegen.
#[test]
fn test_nested_unset_over_typed_child_arrays() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
$dp = [[1,2],[3,4]]; unset($dp[1][0]); unset($dp[0][5]); unset($dp[9][1]);
echo json_encode($dp), "\n";
$h = ['a' => [1,2], 'b' => ['x' => 1]]; unset($h['a'][0]); unset($h['b']['x']);
echo json_encode($h), "\n";
$ao = [new ArrayObject([1,2,3]), 5]; unset($ao[0][1]);
echo count($ao[0]), "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        "[[1,2],{\"1\":4}]\n{\"a\":{\"1\":2},\"b\":[]}\n2\n"
    );
}

/// A boxed `mixed` receiver's nested unset linked `Phar::offsetUnset` without its archive
/// library; the non-array child path now answers through the runtime `OffsetUnset` helper.
#[test]
fn test_nested_unset_over_mixed_receiver_links() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function g(mixed $m) { unset($m[1][0]); return $m; }
echo json_encode(g([[1,2],[3,4]])), "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "[[1,2],{\"1\":4}]\n");
}

/// A named `str_replace()` / `str_ireplace()` call binds by name (no stray fourth operand), and
/// `str_ireplace()` fills its by-reference `$count` as php does.
#[test]
fn test_named_str_replace_and_ireplace_count() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
echo str_replace(subject: "aab", search: "b", replace: "c"), "\n";
echo implode(",", str_replace(subject: ["aab", "bb"], search: "b", replace: "c")), "\n";
echo str_ireplace(subject: "aBb", search: "b", replace: "c"), "\n";
echo str_ireplace("B", "c", "aBb", $n), $n, "\n";
echo str_replace(search: "b", replace: "c", subject: "aab", count: $m), $m, "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "aac\naac,cc\nacc\nacc2\naac1\n");
}

/// `array_merge_recursive()` appends the lists of a shared key (php renumbers them) instead of
/// nesting them.
#[test]
fn test_array_merge_recursive_merges_nested_lists() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
echo json_encode(array_merge_recursive([1, 2], [3])), "\n";
echo json_encode(array_merge_recursive(['a' => [1, 2]], ['a' => [3]])), "\n";
echo json_encode(array_merge_recursive(['a' => 1], ['a' => 2], ['b' => 'x'])), "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "[1,2,3]\n{\"a\":[1,2,3]}\n{\"a\":[1,2],\"b\":\"x\"}\n");
}

/// `print_r()` and `var_dump()` over a variadic slot that collected string-keyed named
/// arguments walk the hash (the slot is typed `iterable`; they used to print an empty body).
#[test]
fn test_print_r_and_var_dump_of_named_variadic_tail() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function f(...$rest) { print_r($rest); var_dump($rest); }
f(1, x: "s");
f(y: 2);
function g(iterable $it) { print_r($it); var_dump($it); }
g([1, 2]);
g(new ArrayIterator([5]));
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert!(out.stdout.starts_with("Array\n(\n    [0] => 1\n    [x] => s\n)\narray(2) {\n  [0]=>\n  int(1)\n  [\"x\"]=>\n  string(1) \"s\"\n}\n"), "{}", out.stdout);
    assert!(out.stdout.contains("ArrayIterator Object"), "{}", out.stdout);
}

/// By-reference list destructuring (`[$a, &$b] = $arr`) aliases the source elements, nested
/// patterns, keyed entries and a by-reference parameter source included.
#[test]
fn test_by_reference_list_destructuring() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
$arr = [1, 2, [3, 4]];
[$a, &$b] = $arr; $b = 9;
[, , [, &$c]] = $arr; $c = 7;
$m = ['k' => 5, 'j' => 6];
['k' => &$e, 'j' => $f] = $m; $e = 50;
echo json_encode($arr), json_encode($m), $a, $f, "\n";
function g(array &$p) { [&$x] = $p; $x = 'z'; }
$q = [1]; g($q); echo json_encode($q), "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "[1,9,[3,7]]{\"k\":50,\"j\":6}16\n[\"z\"]\n");
}

/// `array_column()` over an untyped parameter whose only call site passes integer columns compiles
/// (the checker's `array<int>` describes the specialized parameter, not the boxed one lowered).
#[test]
fn test_array_column_over_untyped_receiver_with_int_column() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function g($r) { return array_column($r, 'a'); }
echo json_encode(g([['a' => 1], ['a' => 2]])), "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "[1,2]\n");
}

/// `ArrayObject::getIterator()` iterates the object's live storage: an element added after the
/// iterator was handed out is seen when the iteration starts.
#[test]
fn test_array_object_iterator_follows_live_storage() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
$o = new ArrayObject([1, 2]);
$it = $o->getIterator();
$o[] = 3;
foreach ($it as $k => $v) echo "$k=$v,";
echo "\n";
$o['x'] = 'y';
$it->rewind();
echo count($it), $it->key(), "\n";
foreach ($o as $v) echo $v;
echo "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "0=1,1=2,2=3,\n40\n123y\n");
}

/// `array_walk_recursive()` reached through a callable spelling (a string callable and a
/// first-class callable) walks nested and string elements like the direct call.
#[test]
fn test_array_walk_recursive_through_callable_spellings() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
$a = [1, [2, 3], "x"];
$name = 'array_walk_recursive'; $name($a, function ($v, $k) { echo "$k=>$v,"; });
echo "\n";
$f = array_walk_recursive(...);
$f($a, function ($v) { echo $v; });
echo "\n";
"#,
    );
    assert_eq!(out.stdout, "0=>1,0=>2,1=>3,2=>x,\n123x\n");
}

/// `$object[$i++] ?? $d` over an `ArrayAccess` evaluates the offset once and asks
/// `offsetExists()` before `offsetGet()`, as php does.
#[test]
fn test_array_access_coalesce_pins_a_side_effect_offset() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class A implements ArrayAccess {
    public $n = 0;
    public function offsetExists($o): bool { $this->n++; return true; }
    public function offsetGet($o): mixed { return $this->n . ":" . $o; }
    public function offsetSet($o, $v): void {}
    public function offsetUnset($o): void {}
}
$a = new A;
$i = 0;
echo $a[$i++] ?? 'd', "\n";
echo $i, "\n";
$arr = [5, 6];
$j = 0;
echo $arr[$j++] ?? 'd', $arr[$j++] ?? 'd', $arr[$j++] ?? 'd', "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "1:0\n1\n56d\n");
}

/// `unset($array[$object])` over a native array throws php's TypeError naming the key's class
/// (it reached an `offsetUnset()` call on the array); an `ArrayAccess` receiver still unsets.
#[test]
fn test_unset_array_element_with_an_object_key() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class C {}
$arr = [1];
$o = new C;
try { unset($arr[$o]); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
echo count($arr), "\n";
$map = new WeakMap();
$map[$o] = 5;
unset($map[$o]);
echo count($map), "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "Cannot unset offset of type C on array\n1\n0\n");
}
