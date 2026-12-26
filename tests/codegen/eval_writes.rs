//! Purpose:
//! End-to-end tests for the writes and short functions of interpreted code: increments,
//! assignments used as values, destructuring, arrow functions, references and `$GLOBALS`.
//!
//! Called from:
//! - `cargo test --test codegen_tests_eval` through Rust's test harness.
//!
//! Key details:
//! - Every fragment depends on `$argc`, so the interpreter runs it instead of the compiler.
//! - Expected texts are PHP's output for the same program.

use crate::support::{compile_and_run, compile_and_run_with_heap_debug};
use super::eval_fragment_programs::*;

/// Increments, compound, `??=` and chained assignments read and write each target once.
#[test]
fn test_eval_increments_and_assignments_yield_their_values() {
    let out = evaluated(r##"$i = 1; echo $i++, ++$i, $i--, --$i, "\n";
$a = ["x" => 1, "n" => [0]]; echo $a["x"]++, ++$a["x"], $a["n"][0]++, $a["n"][0], "\n";
$i = 0; $a = [10, 20]; $a[$i++] += 1; echo $i, " ", $a[0], " ", $a[1], "\n";
$o = new ArrayObject([1]); $o[0]++; echo $o[0]++, $o[0], $o[0] += 5, "\n";
class Counter { static $n = 1; static $a = [1]; static $unset; }
echo Counter::$n++, ++Counter::$n, Counter::$a[0]++, Counter::$a[0], "\n";
Counter::$unset ??= "u"; Counter::$unset ??= "v"; echo Counter::$unset, "\n";
$none = null; echo $none ??= "n", $none, "\n";
$a = ["k" => null]; $a["k"] ??= "d"; $a["k"] ??= "e"; echo $a["k"], $a["new"] ??= "z", "\n";
function once(string $k): string { echo "key:$k "; return $k; }
$a = []; $a[once("a")] ??= once("b"); $a[once("a")] ??= once("c"); echo $a["a"], "\n";
$x = 1; $y = $x += 2; $z = []; $w = $z["k"] = $y; echo $y, $w, $z["k"], "\n";
$list = []; $last = ($list[] = 2); echo $last, count($list), "\n";
$s = "a"; echo ($s .= "c"), "\n";
"##);
    assert_eq!(out, r##"1331
1301
1 11 20
238
1312
u
nn
dz
key:a key:b key:a b
333
21
ac
"##);
}

/// Positional, keyed, nested, by-reference and `foreach` patterns; only a missing array key warns.
#[test]
fn test_eval_destructuring_fetches_each_element() {
    let out = evaluated(r##"$a = [1, [2, 3]]; [$x, [$y, $z]] = $a; echo $x, $y, $z, "\n";
list($p, , $q) = [4, 5, 6]; echo $p, $q, "\n";
$x = 1; $y = 2; [$x, $y] = [$y, $x]; echo $x, $y, "\n";
["b" => $y, "a" => $x] = ["a" => 7, "b" => 8]; echo $x, $y, "\n";
[$m, $n] = null; var_dump($m, $n);
[$m] = "ab"; var_dump($m);
[$m, $n] = [1];
foreach (["q" => [1, 2]] as $k => [0 => $p, 1 => $q]) echo $k, $p, $q, "\n";
foreach ([[3, 4]] as list($p, $q)) echo $p, $q, "\n";
$o = new stdClass; [$o->a, $o->b["c"]] = [1, 2]; echo $o->a, $o->b["c"], "\n";
$a = [1, 2]; [$a[0], $a[1]] = [$a[1], $a[0]]; echo $a[0], $a[1], "\n";
$pair = [1, [2]]; [&$first, [&$second]] = $pair; $first = 9; $second = 8; echo $pair[0], $pair[1][0], "\n";
"##);
    assert_eq!(out, r##"123
46
21
78
NULL
NULL
NULL
Undefined array key 1 @ MAIN(25) : eval()'d code:7
q12
34
12
21
98
"##);
}

/// Arrow functions capture the variables they read, `$this` included; an absent one warns when read.
#[test]
fn test_eval_arrow_functions_capture_by_value() {
    let out = evaluated(r##"$y = 10; $f = fn($x) => fn($z) => $x + $y + $z; echo $f(1)(2), "\n";
$a = [3, 1, 2]; usort($a, fn($p, $q) => $p <=> $q); echo implode("", $a), "\n";
echo array_sum(array_map(static fn(int $v): int => $v * 2, [1, 2])), "\n";
$x = 1; $f = fn() => $x++; $f(); echo $x, "\n";
class Holder { public $v = 4; function get() { return fn() => $this->v; } }
echo (new Holder)->get()(), "\n";
$read = fn() => $missing; var_dump($read());
$use = function () use ($absent) { return 1; }; echo $use(), "\n";
"##);
    assert_eq!(out, r##"13
123
6
1
4
Undefined variable $missing @ MAIN(21) : eval()'d code:7
NULL
Undefined variable $absent @ MAIN(21) : eval()'d code:8
1
"##);
}

/// References to elements, from elements, and `foreach` by reference over the live array.
#[test]
fn test_eval_references_to_array_elements() {
    let out = evaluated(r##"$a = [1]; $r = &$a[0]; $r = 7; echo $a[0]; $a[0] = 8; echo $r, "\n";
$a = [1]; $y = 2; $a[0] = &$y; $y = 9; echo $a[0]; $a[0] = 5; echo $y, "\n";
$a = [[1, 2]]; $r = &$a[0][1]; $r = 5; echo $a[0][1], "\n";
$a = []; $r = &$a["n"]; $r = 3; echo $a["n"], count($a), "\n";
$a = [1, 2]; $copy = $a; foreach ($a as $k => &$v) $v += $k + 1; unset($v); echo implode(",", $a), " ", implode(",", $copy), "\n";
$a = [1]; foreach ($a as &$v) { if (count($a) < 3) $a[] = $v + 1; } unset($v); echo implode($a), "\n";
function tenfold(array &$x) { foreach ($x as &$v) $v *= 10; } $a = [1, 2]; tenfold($a); echo implode(",", $a), "\n";
foreach ([3, 4] as &$w) echo $w; echo "\n";
$none = null; foreach ($none as &$n) {} echo "done\n";
"##);
    assert_eq!(out, r##"78
95
5
31
2,4 1,2
123
10,20
34
foreach() argument must be of type array|object, null given @ MAIN(22) : eval()'d code:9
done
"##);
}

/// `$GLOBALS` elements are the global variables, for reads, writes, `unset()` and probes.
#[test]
fn test_eval_globals_are_read_and_written() {
    let out = evaluated(r##"function bump() { $GLOBALS["n"]++; $GLOBALS["list"][] = 2; $GLOBALS["list"][0] += 10; }
$n = 1; $list = [1]; bump(); echo $n, " ", implode(",", $list), "\n";
function make(string $k) { $GLOBALS[$k] = 7; $r = &$GLOBALS["ref"]; $r = 4; }
make("dyn"); echo $dyn, $ref, "\n";
function probe() { return isset($GLOBALS["q"]) ? "y" : "n"; }
echo probe(); $q = 1; echo probe(), empty($GLOBALS["q"]) ? "e" : "f", $GLOBALS["nope"] ?? "d", "\n";
function drop() { unset($GLOBALS["q"], $GLOBALS["list"][0]); }
drop(); var_dump(isset($q)); echo count($list), "\n";
function read() { echo $GLOBALS["missing"]; }
read();
function all() { foreach ($GLOBALS as $k => $v) if ($k === "n") echo $v; array_push($GLOBALS["list"], 9); }
all(); echo " ", implode(",", $list), "\n";
function twice() { foreach ($GLOBALS["list"] as &$v) $v *= 2; }
twice(); echo implode(",", $list), "\n";
"##);
    assert_eq!(out, r##"2 11,2
74
nyfd
bool(false)
1
Undefined global variable $missing @ MAIN(27) : eval()'d code:9
2 2,9
4,18
"##);
}

/// A variable used as a key of a compound assignment is read after the right-hand side, as PHP
/// reads its compiled variables when the write happens; any other key is computed first.
#[test]
fn test_eval_reads_variable_keys_after_the_right_side() {
    let out = compile_and_run(r##"<?php
eval($argc > 9 ? '' : <<<'CODE'
$items = [10, 20]; $i = 0; echo ($items[$i] += ($i = 1)), " ", implode(",", $items), "\n";
$items = [10, 20]; $i = 0; $items[$i] += ($i = 1); echo implode(",", $items), "\n";
$items = [10, 20]; $i = 0; echo ($items[$i] = ($i = 1)), " ", implode(",", $items), "\n";
$items = [10, 20]; $i = 0; echo ($items[$i + 0] += ($i = 1)), " ", implode(",", $items), "\n";
$items = [null, null]; $i = 0; echo ($items[$i] ??= ($i = 1)), " ", json_encode($items), "\n";
$items = [[1, 2], [3, 4]]; $i = 0; $j = 0; echo ($items[$i][$j] .= ($i = 1) . ($j = 1)), " ", json_encode($items), "\n";
$o = new stdClass; $o->a = 1; $o->b = 2; $n = "a"; echo ($o->$n += strlen($n = "b")), " ", json_encode($o), "\n";
CODE);
"##);
    assert_eq!(out, r##"21 10,21
10,21
1 10,1
11 11,20
1 [null,1]
411 [[1,2],[3,"411"]]
3 {"a":1,"b":3}
"##);
}

/// Verifies that an element assignment used as an expression yields the byte a string offset
/// stored, or null for a refused offset, as PHP does, while arrays and ArrayAccess objects
/// keep yielding the assigned value.
#[test]
fn test_eval_string_offset_assignment_yields_the_written_byte() {
    let out = compile_and_run_with_heap_debug(r##"<?php
eval($argc > 9 ? '' : <<<'CODE'
$s = "abc";
var_dump($r = ($s[1] = "hello"), $s);
var_dump(@($s[-20] = "q"));
$a = ["k" => "foo", "n" => []];
var_dump(@($a["k"][2] = "ba"), $a["n"][0] = "full");
class StringWritingOffsets implements ArrayAccess {
    public $v = "aaa";
    public function offsetExists($offset): bool { return true; }
    public function offsetGet($offset): mixed { return null; }
    public function offsetSet($offset, $value): void { @($this->v[0] = "w"); }
    public function offsetUnset($offset): void {}
}
$object = new StringWritingOffsets;
var_dump($object[1] = "kept");
unset($r, $s, $a, $object);
CODE);
"##);
    assert!(out.success, "{}{}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        "string(1) \"h\"\nstring(3) \"ahc\"\nNULL\nstring(1) \"b\"\nstring(4) \"full\"\n\
         string(4) \"kept\"\n"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A generator key `"0"` unpacked into a variadic stays a string name, in eval() and in a
/// compiled callee, and a fixed parameter list refuses it as PHP does.
#[test]
fn test_eval_unpacked_numeric_name_stays_a_string_key() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function compiled(...$a) { var_dump($a); foreach ($a as $k => $v) { var_dump($k); } }
function regular($x = 1) {}
eval($argc > 9 ? '' : <<<'CODE'
function g() { yield 5; yield "0" => 6; }
function ev(...$a) { echo json_encode($a), $a["0"], $a[0], ";"; foreach ($a as $k => $v) { echo gettype($k), " "; } }
ev(...g());
compiled(...g());
try { regular(...g()); } catch (Error $e) { echo $e->getMessage(); }
CODE);
"#,
    );
    assert_eq!(
        out.stdout,
        "{\"0\":5,\"0\":6}55;integer string array(2) {\n  [0]=>\n  int(5)\n  [\"0\"]=>\n  int(6)\n}\nint(0)\nstring(1) \"0\"\nUnknown named parameter $0",
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Array functions, union, unpacking and by-reference loops keep the collected name `"0"` a
/// string key, as PHP does, while a variable holding it still reads as the integer key.
#[test]
fn test_eval_array_operations_keep_an_unpacked_numeric_name() {
    let out = compile_and_run(
        r#"<?php
eval($argc > 9 ? '' : <<<'CODE'
function v(...$a) { return $a; }
function g() { yield 5; yield "0" => 6; }
function j($x) { echo json_encode($x), ";"; }
$a = v(...g());
j(array_slice($a, 0));
j(array_filter($a, fn($x) => true));
j(array_merge($a, []));
j(array_reverse($a));
j(array_diff_key($a, []));
j(array_intersect_key($a, $a));
$s = $a; arsort($s); j($s);
j(array_chunk($a, 2, true));
j(array_map(fn($x) => $x, $a));
j([...$a]);
j([] + $a);
j($a + []);
j(array_pad($a, 1, 0));
j(array_pad(["k" => 1, 9 => 2], 3, 0));
$w = [];
foreach ($a as $k => $value) { $w[$k] = $value; }
j($w);
foreach ($a as &$r) { $r++; }
unset($r);
j($a);
array_walk($a, function (&$x) { $x++; });
j($a);
$s = $a; array_shift($s); j($s);
$s = $a; $s[] = 1; j($s);
CODE);
"#,
    );
    let kept = r#"{"0":5,"0":6};"#;
    let swapped = r#"{"0":6,"0":5};"#;
    let expected = [
        kept, kept, kept, swapped, kept, kept, swapped,
        r#"[{"0":5,"0":6}];"#, kept, kept, kept, kept, kept,
        r#"{"k":1,"0":2,"1":0};[6];"#,
        r#"{"0":6,"0":7};{"0":7,"0":8};{"0":8};{"0":7,"0":8,"1":1};"#,
    ]
    .concat();
    assert_eq!(out, expected);
}

/// A collected name a builtin hands back is an ordinary string: used as a key it becomes the
/// integer key, as in PHP.
#[test]
fn test_eval_returned_keys_are_ordinary_strings() {
    let out = compile_and_run(
        r#"<?php
eval($argc > 9 ? '' : <<<'CODE'
function v(...$a) { return $a; }
function g() { yield "0" => 65; }
$a = v(...g());
$k = key($a);
echo json_encode([key($a) => 7]), json_encode([array_search(65, $a) => 8]), json_encode([$k => 9]), ";";
$b = []; $b[key($a)] = 1; echo json_encode($b), json_encode($a);
CODE);
"#,
    );
    assert_eq!(out, r#"[7][8][9];[1]{"0":65}"#);
}

/// `++`, `--` and a compound assignment used as a value refuse a string offset before writing,
/// with PHP's messages, while `??=` and array elements still update.
#[test]
fn test_eval_refuses_updates_of_a_string_offset() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
eval($argc > 9 ? '' : <<<'CODE'
function t($f) { try { $f(); } catch (Error $e) { echo $e->getMessage(), ";"; } }
t(function () { $s = "abc"; $s[0]++; echo $s; });
t(function () { $s = "abc"; --$s[5]; echo $s; });
t(function () { $s = "abc"; echo $s[0] .= "x"; });
t(function () { $o = new stdClass; $o->s = "abc"; $o->s[0]++; echo $o->s; });
t(function () { $s = "abc"; $s[5] ??= "z"; echo $s, ";"; });
t(function () { $a = [1, 2]; $a[0]++; $a[1] .= "x"; echo json_encode($a); });
CODE);
"#,
    );
    let inc = "Cannot increment/decrement string offsets;";
    let op = "Cannot use assign-op operators with string offsets;";
    assert_eq!(out.stdout, format!("{inc}{inc}{op}{inc}abc  z;[2,\"2x\"]"));
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// An unpacked name that begins with a NUL byte stays distinct from the integer-like name it
/// ends with.
#[test]
fn test_eval_unpacked_names_keep_their_bytes() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
eval($argc > 9 ? '' : <<<'CODE'
function g() { yield "0" => 1; yield "\0" . "0" => 2; }
function v(...$a) { foreach ($a as $k => $x) echo bin2hex($k), "=", $x, " "; }
v(...g()); v(...["\0" . "1" => 5]);
CODE);
"#,
    );
    assert_eq!(out.stdout, "30=1 0030=2 0031=5 ");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `$a["0"]` names the integer key in reads, `isset()`, `empty()` and `unset()`, also beside an
/// argument a variadic collected under the name "0", which `unset()` leaves in place.
#[test]
fn test_eval_integer_like_offsets_skip_a_collected_name() {
    let out = compile_and_run(
        r#"<?php
eval($argc > 9 ? '' : <<<'CODE'
function g() { yield null; yield "0" => 6; }
function v(...$a) {
    $k = "0";
    echo var_export($a[$k], true), var_export(isset($a[$k]), true), var_export(empty($a[$k]), true), " ";
    unset($a[$k]);
    echo json_encode($a);
}
v(...g());
CODE);
"#,
    );
    assert_eq!(out, "NULLfalsetrue {\"0\":6}");
}

/// A fractional float key reports PHP's deprecation when the element is only written, and once
/// when it is read and written by one compound assignment.
#[test]
fn test_eval_float_key_of_a_written_element_is_reported() {
    let out = compile_and_run(
        r#"<?php
eval($argc > 9 ? '' : <<<'CODE'
set_error_handler(function ($n, $m) { echo "!"; return true; });
$a = [3 => 1];
echo ($a[1.5] = 7), " ";
$a[3.5] += 1;
echo " ", json_encode($a);
CODE);
"#,
    );
    assert_eq!(out, "!7 ! {\"3\":2,\"1\":7}");
}

/// An error handler throwing on a float key's deprecation still removes the element, and the
/// converted key is released, as PHP does.
#[test]
fn test_eval_unset_float_key_under_a_throwing_handler() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Holder { public static array $items = [1, 2, 3]; }
eval($argc > 9 ? '' : <<<'CODE'
set_error_handler(function ($n, $m) { throw new Exception("t"); });
$a = [1, 2, 3];
for ($i = 0; $i < 3; $i++) { try { unset($a[$i + 0.5]); } catch (Exception $e) { echo $e->getMessage(); } }
try { unset(Holder::$items[1.5]); } catch (Exception $e) { echo $e->getMessage(); }
restore_error_handler();
echo count($a), count(Holder::$items);
CODE);
"#,
    );
    assert_eq!(out.stdout, "tttt02");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `array_pad()` keeps string keys and releases every cell it reads or builds on the way.
#[test]
fn test_eval_array_pad_releases_its_temporary_cells() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
eval($argc > 9 ? '' : <<<'CODE'
function v(...$a) { return $a; }
for ($i = 0; $i < 3; $i++) {
    $r = array_pad(["x" => "a", 5 => "b", "c"], 5, "z" . $i);
    echo json_encode($r), json_encode(array_pad(["k" => str_repeat("s", 3)], -3, 0)), ";";
}
CODE);
"#,
    );
    assert_eq!(out.stdout, "{\"x\":\"a\",\"0\":\"b\",\"1\":\"c\",\"2\":\"z0\",\"3\":\"z0\"}{\"0\":0,\"1\":0,\"k\":\"sss\"};{\"x\":\"a\",\"0\":\"b\",\"1\":\"c\",\"2\":\"z1\",\"3\":\"z1\"}{\"0\":0,\"1\":0,\"k\":\"sss\"};{\"x\":\"a\",\"0\":\"b\",\"1\":\"c\",\"2\":\"z2\",\"3\":\"z2\"}{\"0\":0,\"1\":0,\"k\":\"sss\"};");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// An element update through a property only `__get()` provides reads it once and leaves it
/// as it was, after PHP's notice.
#[test]
fn test_eval_element_updates_read_an_overloaded_property_once() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
eval($argc > 9 ? '' : <<<'CODE'
class Box {
    private $data = ["items" => [1]];
    public function __get($n) { echo "get;"; return $this->data[$n]; }
    public function peek() { return json_encode($this->data); }
}
set_error_handler(function ($n, $m) { echo "[$m]"; return true; });
$box = new Box;
$box->items[0]++;
echo $box->items[0]++, ";", ($box->items[0] += 5), ";";
$box->items[] = 3;
$box->items["a"]["b"] = 3;
unset($box->items[0]);
$r = &$box->items[0];
$r = 9;
echo $box->peek();
restore_error_handler();
CODE);
"#,
    );
    let notice = "get;[Indirect modification of overloaded property Box::$items has no effect]";
    assert_eq!(
        out.stdout,
        format!("{notice}{notice}1;{notice}6;{notice}{notice}{notice}{notice}{{\"items\":[1]}}"),
        "{}",
        out.stderr
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// An update of a missing nested element names the missing keys, as PHP does.
#[test]
fn test_eval_updates_of_missing_nested_elements_name_the_keys() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
eval($argc > 9 ? '' : <<<'CODE'
set_error_handler(function ($n, $m) { echo "[$m]"; return true; });
$a = [];
$a["a"]["b"]++;
echo json_encode($a);
restore_error_handler();
CODE);
"#,
    );
    assert_eq!(out.stdout, "[Undefined array key \"a\"][Undefined array key \"b\"]{\"a\":{\"b\":1}}", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Taking a reference checks access even when the property already shares a cell.
#[test]
fn test_eval_references_to_shared_properties_check_access() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
eval($argc > 9 ? '' : <<<'CODE'
class P {
    private $p = 1;
    public $r;
    public function share() { $this->r = &$this->p; }
}
class G extends P { public function __get($n) { echo "get;"; return 5; } }
set_error_handler(function ($n, $m) { echo "[$m]"; return true; });
$o = new P;
$o->share();
try { $z = &$o->p; echo "no"; } catch (Error $e) { echo $e->getMessage(), ";"; }
$g = new G;
$g->share();
$y = &$g->p;
$y = 9;
echo $g->p, $g->r;
restore_error_handler();
CODE);
"#,
    );
    assert_eq!(
        out.stdout,
        "Cannot access private property P::$p;get;[Indirect modification of overloaded property G::$p has no effect]get;51",
        "{}",
        out.stderr
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
