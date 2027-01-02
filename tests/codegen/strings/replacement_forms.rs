//! Purpose:
//! End-to-end tests for the array and `$count` forms of `str_replace()`/`str_ireplace()` and for
//! `strtr()` pairs with non-string values, including php-src cases.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every expected output is what reference PHP prints for the same program.

use super::*;

/// `$search`/`$replace` arrays pair by position, run in order, and a missing replacement is empty.
#[test]
fn test_str_replace_array_search_and_replace() {
    let out = compile_and_run(
        r#"<?php
var_dump(str_replace(["a", "b"], ["1", "2"], "abab"));
var_dump(str_replace(["a", "b"], ["1"], "abab"));
var_dump(str_replace(["a", "b"], "z", "abab"));
var_dump(str_replace(["a", "X"], ["X", "Z"], "a"));
$keys = ["x" => "{a}", "y" => "{b}"]; $vals = ["p" => "1", "q" => 2];
echo str_replace($keys, $vals, "{a}-{b}"), "\n";
echo strlen(str_replace(["a"], "bb", "aaa")), "\n";
try { str_replace("a", ["b"], "a"); } catch (\TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(
        out,
        r#"string(4) "1212"
string(2) "11"
string(4) "zzzz"
string(1) "Z"
1-2
6
str_replace(): Argument #2 ($replace) must be of type string when argument #1 ($search) is a string
"#
    );
}

/// An array subject answers an array with its keys, and converts each entry to a string.
#[test]
fn test_str_replace_array_subject() {
    let out = compile_and_run(
        r#"<?php
var_dump(str_replace("a", "x", ["k" => "aa", 5 => "ba", 12, null, 1.5, true]));
var_dump(str_replace(["a"], ["x"], ["aa", "ba"]));
function f(array $names): array { return str_replace("_", " ", $names); }
echo implode(",", f(["a_b", "c_d"])), "\n";
[$p, $q] = str_replace("a", "o", ["aa", "ba"]); echo "$p $q\n";
"#,
    );
    assert_eq!(
        out,
        r#"array(6) {
  ["k"]=>
  string(2) "xx"
  [5]=>
  string(2) "bx"
  [6]=>
  string(2) "12"
  [7]=>
  string(0) ""
  [8]=>
  string(3) "1.5"
  [9]=>
  string(1) "1"
}
array(2) {
  [0]=>
  string(2) "xx"
  [1]=>
  string(2) "bx"
}
a b,c d
oo bo
"#
    );
}

/// `$count` receives the replacements of every search over every subject entry.
#[test]
fn test_str_replace_count() {
    let out = compile_and_run(
        r#"<?php
$n = 7; $r = str_replace(["a", "b"], ["b", "c"], "abc", $n); var_dump($r, $n);
str_replace("a", "x", ["aa", "ba"], $m); var_dump($m);
var_dump(str_ireplace(["A", "b"], ["1", "2"], "abAB", $k), $k);
var_dump(str_replace("", "x", "ab", $z), $z);
echo str_replace(search: "a", replace: "o", subject: "banana", count: $d), " $d\n";
"#,
    );
    assert_eq!(
        out,
        r#"string(3) "ccc"
int(3)
int(3)
string(4) "1212"
int(4)
string(2) "ab"
int(0)
bonono 3
"#
    );
}

/// Untyped operands are dispatched on their run-time value, also with named and spread arguments.
#[test]
fn test_str_replace_gradual_and_named_operands() {
    let out = compile_and_run(
        r#"<?php
function u($x) { return $x; }
var_dump(str_replace(u("a"), u("b"), u("banana")));
var_dump(str_replace(u(["a"]), u(["o"]), u(["k" => "banana"])));
var_dump(str_replace(search: "a", replace: "o", subject: ["aa"]));
$args = [["a"], ["o"], "banana"]; var_dump(str_replace(...$args));
"#,
    );
    assert_eq!(
        out,
        r#"string(6) "bbnbnb"
array(1) {
  ["k"]=>
  string(6) "bonono"
}
array(1) {
  [0]=>
  string(2) "oo"
}
string(6) "bonono"
"#
    );
}

/// Callable spellings of the array forms reach the same helpers.
#[test]
fn test_str_replace_callable_forms() {
    let out = compile_and_run(
        r#"<?php
var_dump(call_user_func("str_replace", ["a"], ["o"], "banana"));
var_dump(call_user_func_array("str_replace", [["a"], ["o"], "banana"]));
$f = str_replace(...); var_dump($f("a", "o", ["a"]));
$g = "str_replace"; var_dump($g(["a"], ["o"], "banana"));
var_dump(array_map(fn($s) => str_replace(["a"], "o", $s), ["aa", "ab"]));
"#,
    );
    assert_eq!(
        out,
        r#"string(6) "bonono"
string(6) "bonono"
array(1) {
  [0]=>
  string(1) "o"
}
string(6) "bonono"
array(2) {
  [0]=>
  string(2) "oo"
  [1]=>
  string(2) "ob"
}
"#
    );
}

/// `eval()` accepts the array forms and writes `$count` for direct, named and callable calls.
#[test]
fn test_str_replace_eval_forms() {
    let out = compile_and_run(
        r#"<?php
$code = '
$n = 0; echo str_replace("a", "o", "banana", $n), " $n\n";
var_dump(str_ireplace(["A","b"], ["1"], ["k"=>"abAB", 5=>"b"], $c), $c);
echo str_replace(search: "a", replace: "o", subject: "aaa", count: $d), " $d\n";
$f = "str_replace"; echo $f(["a","n"], ["1","2"], "banana"), "\n";
echo call_user_func("str_replace", "a", "o", "banana"), "\n";
$args = ["a","o","banana"]; echo str_replace(...$args), "\n";
';
eval($argc > 0 ? $code : "");
"#,
    );
    assert_eq!(
        out,
        r#"bonono 3
array(2) {
  ["k"]=>
  string(2) "11"
  [5]=>
  string(0) ""
}
int(5)
ooo 3
b12121
bonono
bonono
"#
    );
}

/// Pair values of any type are converted once each, as php does.
#[test]
fn test_strtr_pairs_convert_non_string_values() {
    let out = compile_and_run(
        r#"<?php
function u($x) { return $x; }
var_dump(strtr("abc", ["a" => 5, "b" => 1.5, "c" => true]));
var_dump(strtr("abc", u(["a" => "x", "b" => null])));
var_dump(strtr("a1b", [1 => "one", "a" => "A"]));
class S { public function __toString(): string { echo "[conv]"; return "obj"; } }
var_dump(strtr("xx-yy-xx", ["xx" => new S(), "yy" => "z"]));
$p = ["a" => "1"]; $p["b"] = 2; var_dump(strtr("ab", $p));
var_dump(strtr("ab", []), strtr("abc", "ab", "xy"));
var_dump(strtr(u("Hi :name, :n"), u([":name" => "Bob", ":n" => 3])));
var_dump(call_user_func("strtr", "ab", ["a" => 7]));
try { strtr("a", u("b")); } catch (\TypeError $e) { echo $e->getMessage(), "\n"; }
echo eval('return strtr("abc", ["a"=>5, "b"=>1.5]);'), "\n";
"#,
    );
    assert_eq!(
        out,
        r#"string(5) "51.51"
string(2) "xc"
string(5) "Aoneb"
[conv][conv]string(9) "obj-z-obj"
string(2) "12"
string(2) "ab"
string(3) "xyc"
string(9) "Hi Bob, 3"
string(2) "7b"
strtr(): Argument #2 ($from) must be of type array, string given
51.5c
"#
    );
}

/// php-src `ext/standard/tests/strings/str_replace_basic.phpt`.
#[test]
fn test_str_replace_php_src_basic() {
    let out = compile_and_run(
        r#"<?php
echo "\n*** Testing str_replace() on basic operations ***\n";

var_dump( str_replace("", "", "") );

var_dump( str_replace("e", "b", "test") );

var_dump( str_replace("", "", "", $count) );
var_dump( $count );

var_dump( str_replace("q", "q", "q", $count) );
var_dump( $count );

var_dump( str_replace("long string here", "", "", $count) );
var_dump( $count );

?>
"#,
    );
    assert_eq!(
        out,
        r#"
*** Testing str_replace() on basic operations ***
string(0) ""
string(4) "tbst"
string(0) ""
int(0)
string(1) "q"
int(1)
string(0) ""
int(0)
"#
    );
}

/// php-src `ext/standard/tests/strings/str_ireplace.phpt`.
#[test]
fn test_str_ireplace_php_src() {
    let out = compile_and_run(
        r#"<?php

var_dump(str_ireplace("", "", ""));

var_dump(str_ireplace("tt", "a", "ttttTttttttttTT"));
var_dump(str_ireplace("tt", "a", "ttttTttttttttTT", $count));
var_dump($count);

var_dump(str_ireplace("tt", "aa", "ttttTttttttttTT"));
var_dump(str_ireplace("tt", "aa", "ttttTttttttttTT", $count));
var_dump($count);

var_dump(str_ireplace("tt", "aaa", "ttttTttttttttTT"));
var_dump(str_ireplace("tt", "aaa", "ttttTttttttttTT", $count));
var_dump($count);

var_dump(str_ireplace("tt", "aaa", "ttttTttttttttTT"));
var_dump(str_ireplace("tt", "aaa", "ttttTttttttttTT", $count));
var_dump($count);

var_dump(str_ireplace(array("tt", "tt"), "aaa", "ttttTttttttttTT"));
var_dump(str_ireplace(array("tt", "tt"), array("aaa"), "ttttTttttttttTT"));
var_dump(str_ireplace(array("tt", "y"), array("aaa", "bbb"), "ttttTttttttttTT"));

var_dump(str_ireplace(array("tt", "tt"), "aaa", "ttttTttttttttTT"));
var_dump(str_ireplace(array("tt", "tt"), array("aaa"), "ttttTttttttttTT"));
var_dump(str_ireplace(array("tt", "y"), array("aaa", "bbb"), "ttttTttttttttTT"));

var_dump(str_ireplace(array("tt", "y"), array("aaa", "bbb"), array("ttttTttttttttTT", "aayyaayasdayYahsdYYY")));
var_dump(str_ireplace(array("tt", "y"), array("aaa", "bbb"), array("key"=>"ttttTttttttttTT", "test"=>"aayyaayasdayYahsdYYY")));
var_dump(str_ireplace(array("t"=>"tt", "y"=>"y"), array("a"=>"aaa", "b"=>"bbb"), array("key"=>"ttttTttttttttTT", "test"=>"aayyaayasdayYahsdYYY")));

/* separate testcase for str_ireplace() off-by-one */

$Data = "Change tracking and management software designed to watch
    for abnormal system behavior.\nSuggest features, report bugs, or ask
    questions here.";
var_dump($Data = str_ireplace("\r\n", "<br>", $Data));
var_dump($Data = str_ireplace("\n", "<br>", $Data));


echo "Done\n";
?>
"#,
    );
    assert_eq!(
        out,
        r#"string(0) ""
string(8) "aaaaaaaT"
string(8) "aaaaaaaT"
int(7)
string(15) "aaaaaaaaaaaaaaT"
string(15) "aaaaaaaaaaaaaaT"
int(7)
string(22) "aaaaaaaaaaaaaaaaaaaaaT"
string(22) "aaaaaaaaaaaaaaaaaaaaaT"
int(7)
string(22) "aaaaaaaaaaaaaaaaaaaaaT"
string(22) "aaaaaaaaaaaaaaaaaaaaaT"
int(7)
string(22) "aaaaaaaaaaaaaaaaaaaaaT"
string(22) "aaaaaaaaaaaaaaaaaaaaaT"
string(22) "aaaaaaaaaaaaaaaaaaaaaT"
string(22) "aaaaaaaaaaaaaaaaaaaaaT"
string(22) "aaaaaaaaaaaaaaaaaaaaaT"
string(22) "aaaaaaaaaaaaaaaaaaaaaT"
array(2) {
  [0]=>
  string(22) "aaaaaaaaaaaaaaaaaaaaaT"
  [1]=>
  string(36) "aabbbbbbaabbbasdabbbbbbahsdbbbbbbbbb"
}
array(2) {
  ["key"]=>
  string(22) "aaaaaaaaaaaaaaaaaaaaaT"
  ["test"]=>
  string(36) "aabbbbbbaabbbasdabbbbbbahsdbbbbbbbbb"
}
array(2) {
  ["key"]=>
  string(22) "aaaaaaaaaaaaaaaaaaaaaT"
  ["test"]=>
  string(36) "aabbbbbbaabbbasdabbbbbbahsdbbbbbbbbb"
}
string(149) "Change tracking and management software designed to watch
    for abnormal system behavior.
Suggest features, report bugs, or ask
    questions here."
string(158) "Change tracking and management software designed to watch<br>    for abnormal system behavior.<br>Suggest features, report bugs, or ask<br>    questions here."
Done
"#
    );
}

/// php-src `ext/standard/tests/strings/str_replace_array_refs.phpt`.
#[test]
fn test_str_replace_php_src_array_refs() {
    let out = compile_and_run(
        r#"<?php
$data = ['a' => 'b', 'numeric' => 1];
$ref = &$data;
$b = &$ref['a'];
$numeric = &$ref['numeric'];
var_dump(str_replace(array_keys($data), $data, "a numeric"));
var_dump($numeric);
var_dump($data['numeric']);
?>
"#,
    );
    assert_eq!(
        out,
        r#"string(3) "b 1"
int(1)
int(1)
"#
    );
}

/// php-src `ext/standard/tests/strings/strtr_basic.phpt`.
#[test]
fn test_strtr_php_src_basic() {
    let out = compile_and_run(
        r#"<?php
echo "*** Testing strtr() : basic functionality ***\n";
//definitions of required input variables
$trans1_arr = array("t" => "T", "e" => "E", "st" => "ST");
$trans2_arr = array('t' => 'T', 'e' => 'E', 'st' => 'ST');
$heredoc_str = <<<EOD
test strtr
EOD;

//translating single char
var_dump( strtr("test strtr", "t", "T") );
var_dump( strtr('test strtr', 't', 'T') );
var_dump( strtr($heredoc_str, "t", "T") );

//translating set of chars
//$from and $to are of same length
var_dump( strtr("test strtr", "test", "TEST") );
var_dump( strtr('test strtr', 'test', 'TEST') );
var_dump( strtr($heredoc_str, "test", "TEST") );

//$from and $to are of different lengths, extra chars in the longer one are ignored
var_dump( strtr("test strtr", "test", "TESTz") );
var_dump( strtr('test strtr', 'testz', 'TEST') );
var_dump( strtr($heredoc_str, "test", "TESTz") );

//by using replace_pairs array
var_dump( strtr("test strtr", $trans1_arr) );
var_dump( strtr('test strtr', $trans2_arr) );
var_dump( strtr($heredoc_str, $trans1_arr) );
echo "*** Done ***";
?>
"#,
    );
    assert_eq!(
        out,
        r#"*** Testing strtr() : basic functionality ***
string(10) "TesT sTrTr"
string(10) "TesT sTrTr"
string(10) "TesT sTrTr"
string(10) "TEST STrTr"
string(10) "TEST STrTr"
string(10) "TEST STrTr"
string(10) "TEST STrTr"
string(10) "TEST STrTr"
string(10) "TEST STrTr"
string(10) "TEST STrTr"
string(10) "TEST STrTr"
string(10) "TEST STrTr"
*** Done ***"#
    );
}

/// php-src `ext/standard/tests/strings/strtr_variation1.phpt`.
#[test]
fn test_strtr_php_src_variation() {
    let out = compile_and_run(
        r#"<?php
/* Testing strtr() function by passing the
 *   combination of numeric & regular strings for 'str' argument and
 *   corresponding translation pair of chars for 'from', 'to' & 'replace_pairs' arguments
*/

echo "*** Testing strtr() : numeric & regular double quoted strings ***\n";
/* definitions of required input variables */
$count = 1;
$heredoc_str = <<<EOD
123
abc
1a2b3c
EOD;
//array of string inputs for $str
$str_arr = array(
  //double quoted strings
  "123",
  "abc",
  "1a2b3c",

  //single quoted strings
  '123',
  'abc',
  '1a2b3c',

  //heredoc string
  $heredoc_str
);
$from = "123abc";
$to = "abc123";
$replace_pairs = array("1" => "a", "a" => 1, "2b3c" => "b2c3", "b2c3" => "3c2b");

/* loop through to test strtr() with each element of $str_arr */
for($index = 0; $index < count($str_arr); $index++) {
  echo "-- Iteration $count --\n";

  $str = $str_arr[$index];  //getting the $str_arr element in $str variable

  //strtr() call in three args syntax form
  var_dump( strtr($str, $from, $to) );

  //strtr() call in two args syntax form
  var_dump( strtr($str, $replace_pairs) );

  $count++;
}
echo "*** Done ***";
?>
"#,
    );
    assert_eq!(
        out,
        r#"*** Testing strtr() : numeric & regular double quoted strings ***
-- Iteration 1 --
string(3) "abc"
string(3) "a23"
-- Iteration 2 --
string(3) "123"
string(3) "1bc"
-- Iteration 3 --
string(6) "a1b2c3"
string(6) "a1b2c3"
-- Iteration 4 --
string(3) "abc"
string(3) "a23"
-- Iteration 5 --
string(3) "123"
string(3) "1bc"
-- Iteration 6 --
string(6) "a1b2c3"
string(6) "a1b2c3"
-- Iteration 7 --
string(14) "abc
123
a1b2c3"
string(14) "a23
1bc
a1b2c3"
*** Done ***"#
    );
}

/// An array search beside a run-time, named or spread operand is replaced, not refused.
#[test]
fn test_str_replace_array_search_with_runtime_named_and_spread_operands() {
    let out = compile_and_run(
        r#"<?php
function replace_runtime(string $replacement): string {
    return str_replace(["a", "b"], $replacement, "ab");
}
echo replace_runtime("y"), "|", str_replace(search: ["a", "b"], replace: "x", subject: "ab"), "|",
    str_replace(...[["a", "b"], "z", "ab"]);"#,
    );
    assert_eq!(out, "yy|xx|zz");
}

/// Verifies json_encode(), json_decode() and yield operands keep their run-time type.
#[test]
fn test_str_replace_reads_the_run_time_type_of_builtin_and_yield_operands() {
    let out = compile_and_run(
        r#"<?php
echo str_replace("\\/", "/", json_encode("a/b")), "\n";
var_dump(str_replace("a", "b", json_decode('["a"]', true)));
echo strtr("a", json_decode('{"a":1}', true)), "\n";
function gen() { echo str_replace("a", "b", yield), "\n"; }
$g = gen(); $g->current(); $g->send("aa");
"#,
    );
    assert_eq!(
        out,
        r#""a/b"
array(1) {
  [0]=>
  string(1) "b"
}
1
bb
"#
    );
}

/// Verifies $count replaces a value of any type, in a variable, property, static local or element.
#[test]
fn test_str_replace_count_writes_back_to_any_place() {
    let out = compile_and_run(
        r#"<?php
class Box { public $c; public static function r() { static $s; str_replace("a", "b", "aa", $s); return $s; } }
$n = null; str_replace("a", "b", "aa", $n); var_dump($n);
$b = new Box; str_replace("a", "b", "aaa", $b->c); var_dump($b->c);
var_dump(Box::r());
$arr = []; str_ireplace("A", "b", "aa", $arr["x"]); var_dump($arr);
function q(?int $k = null) { str_replace("a", "b", "a", count: $k); return $k; }
var_dump(q());
"#,
    );
    assert_eq!(
        out,
        r#"int(2)
int(3)
int(2)
array(1) {
  ["x"]=>
  int(2)
}
int(1)
"#
    );
}

/// Verifies run-time spreads, iterable pairs and preg_quote(...) keep array subjects and conversions.
#[test]
fn test_replacement_builtins_through_spread_and_callables() {
    let out = compile_and_run(
        r#"<?php
function fwd(...$a) { return str_replace(...$a); }
var_dump(fwd("a", "b", ["abc"]));
var_dump((fn(...$a) => str_replace(...$a))(["a"], ["b"], ["abc"]));
function arr(array $a) { return str_ireplace(...$a); }
var_dump(arr(["A", "b", "abc"]));
var_dump(strtr(...["string" => "a1", "from" => ["a" => 2]]));
function it(iterable $i) { return strtr("ab", $i); }
var_dump(it(["a" => "b"]));
$f = preg_quote(...); var_dump($f("x.y"));
"#,
    );
    assert_eq!(
        out,
        r#"array(1) {
  [0]=>
  string(3) "bbc"
}
array(1) {
  [0]=>
  string(3) "bbc"
}
string(3) "bbc"
string(2) "21"
string(2) "bb"
string(4) "x\.y"
"#
    );
}

/// Verifies __toString() runs as often and in the order php does, compiled and in eval().
#[test]
fn test_replacement_forms_convert_objects_as_php_does() {
    let out = compile_and_run(
        r#"<?php
class S { public function __construct(private string $s) {} public function __toString(): string { echo "[", $this->s, "]"; return $this->s; } }
class T { public function __toString(): string { throw new Exception("boom"); } }
var_dump(str_replace(["a", "b"], new S("x"), ["ab", "ab"]));
var_dump(strtr("xx-xx", ["xx" => new S("y")]));
var_dump(strtr("ab ab", ["ab" => new S("z"), "q" => "r"]));
var_dump(strtr("x", ["a" => ["n"], "b" => 1]));
try { echo strtr("a", ["a" => new T, "b" => "1"]); } catch (Exception $e) { echo "caught\n"; }
var_dump(str_replace("a", "b", new S("aaa")));
eval('
$s = new S("aaa");
var_dump(str_replace("a", "b", $s));
var_dump(str_replace($s, "b", "aaaa"));
var_dump(str_replace("a", $s, "xa"));
try { str_replace("a", ["b"], "x"); } catch (\Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
var_dump(strtr("ab ab", ["ab" => new S("z"), "q" => "r"]));
var_dump(preg_quote(new S("a.b"), new S("b")));
');
"#,
    );
    assert_eq!(
        out,
        r#"[x]array(2) {
  [0]=>
  string(2) "xx"
  [1]=>
  string(2) "xx"
}
[y]string(3) "y-y"
[z][z]string(3) "z z"
string(1) "x"
caught
[aaa]string(3) "bbb"
[aaa]string(3) "bbb"
[aaa]string(2) "ba"
[aaa]string(4) "xaaa"
TypeError: str_replace(): Argument #2 ($replace) must be of type string when argument #1 ($search) is a string
[z][z]string(3) "z z"
[a.b][b]string(5) "a\.\b"
"#
    );
}

/// Verifies $count reaches static and typed places, and conversions stop with an empty text.
#[test]
fn test_str_replace_count_writes_static_places_and_conversions_stop_early() {
    let out = compile_and_run(
        r#"<?php
class St { public static $n; public int $m = 0; } var_dump(str_replace("a", "b", "aaa", St::$n), St::$n);
$st = new St; str_replace(subject: "aa", search: "a", replace: "b", count: $st->m); var_dump($st->m);
class S { public function __construct(private string $s) {} public function __toString(): string { echo "[", $this->s, "]"; return $this->s; } }
var_dump(str_replace([new S('a'), new S('b')], [new S('x')], '', $n), $n);
var_dump(str_replace(['a', new S('b')], ['', new S('q')], 'aaa'));
var_dump(str_replace([["x"]], "b", ""));
var_dump(strtr(str_repeat("abcdefgh", 3), ["a" => new S('A'), "hab" => "q"]));
eval('
try { str_replace("a","b","c",5); echo "none"; } catch (Error $e) { echo $e->getMessage(), "\n"; }
var_dump(str_replace([new S("a"), new S("b")], [new S("x")], ""));
var_dump(str_replace(["a", "b"], ["b", "c"], ["k" => "ab"], $m), $m);
var_dump(strtr("ab ab", ["ab" => new S("z"), "q" => "r"]));
');
"#,
    );
    assert_eq!(
        out,
        r#"string(3) "bbb"
int(3)
int(2)
string(0) ""
int(0)
string(0) ""
string(0) ""
[A]string(20) "Abcdefgqcdefgqcdefgh"
str_replace(): Argument #4 ($count) could not be passed by reference
string(0) ""
array(1) {
  ["k"]=>
  string(2) "cc"
}
int(3)
[z][z]string(3) "z z"
"#
    );
}

/// Verifies an unpacked `$count` is refused rather than left unwritten.
#[test]
fn test_str_replace_unpacked_count_throws() {
    let out = compile_and_run(
        r#"<?php
function f(array $a) {
    try { str_replace(...$a); echo "ok\n"; } catch (Error $e) { echo $e->getMessage(), "\n"; }
}
f(["a", "b", "aa"]);
f(["a", "b", "aa", 0]);
"#,
    );
    assert_eq!(
        out,
        "ok\nstr_replace(): Argument #4 ($count) cannot be passed through argument unpacking\n"
    );
}

/// `$count` reaches variables that cannot be bound to a `mixed &` parameter (captured by
/// reference, reference-aliased, `global`, `int &`, `static`, undefined) and dynamic properties.
#[test]
fn test_str_replace_count_assigns_shared_typed_and_dynamic_places() {
    let out = compile_and_run(
        r#"<?php
$c = 0; $f = function () use (&$c) { str_replace("a", "b", "a", $c); }; $f(); echo $c;
$x = 0; $y = &$x; str_replace("a", "b", "aa", $y); echo $x, $y;
$g = 0; function g() { global $g; str_ireplace("A", "b", "aaa", $g); } g(); echo $g;
function typed(int &$n) { str_replace("a", "b", "aaaa", $n); } $k = 0; typed($k); echo $k;
function kept() { static $s; str_replace("a", "b", "a", $s); echo $s; str_replace("x", "b", "a", $s); echo $s; } kept(); kept();
$o = new stdClass; $name = "n"; str_replace("a", "b", "aa", $o->$name); echo $o->n;
$s = "aaa"; echo str_replace("a", "b", $s, $s), $s;
for ($i = 0; $i < 3; $i++) { echo str_replace("a", "b", "aa", $n), $n; }
$m = 5; echo implode(",", [str_replace("a", "b", "aa", $m), $m]);
echo str_replace(count: $z, subject: "aa", search: "a", replace: "x"), $z;
"#,
    );
    assert_eq!(out, "1223410102bbb3bb2bb2bb2bb,2xx2");
}

/// `$count` leaves the variable alone when the call throws or never runs, and a variable keeps
/// accepting other types afterwards.
#[test]
fn test_str_replace_count_variable_survives_throws_skips_and_retypes() {
    let out = compile_and_run(
        r#"<?php
function load(string $f): string { if ($f === "") { throw new RuntimeException("empty"); } return $f; }
function thrown(string $f) { $status = "kept"; try { str_replace("a", "b", load($f), $status); } catch (RuntimeException $e) {} return $status; }
function none(array $a) { foreach ($a as $s) { str_replace("a", "b", $s, $n); } return $n ?? "none"; }
echo thrown(""), none([]), none(["aa"]), "|";
str_replace("a", "b", "aa", $count); $count = "total: " . $count; echo $count;
$total = ""; str_replace("a", "b", "a", $total); $total = "Replaced $total"; echo "|", $total;
$x = "aaa"; $x = str_replace("a", "b", $x, $x); echo "|", $x;
"#,
    );
    assert_eq!(out, "keptnone2|total: 2|Replaced 1|bbb");
}

/// `strtr()` operands that run `__toString()` keep their `catch` blocks and global writes.
#[test]
fn test_strtr_gradual_operands_keep_their_effects() {
    let out = compile_and_run(
        r#"<?php
class Boom { function __toString(): string { throw new Exception("boom"); } }
class Bump { function __toString(): string { global $g; $g++; return "g"; } }
function m(mixed $x): mixed { return $x; }
function to(mixed $s) { try { strtr("abc", "a", $s); return "no"; } catch (Exception $e) { return "caught"; } }
function subject(mixed $s) { try { $r = strtr($s, "a", "b"); return $r; } catch (Exception $e) { return "caught"; } }
function global_write(mixed $s) { global $g; $g = 1; strtr("abc", "a", $s); if ($g === 1) { return "stale"; } return $g; }
echo to(m(new Boom)), "|", subject(m(new Boom)), "|", global_write(m(new Bump));
"#,
    );
    assert_eq!(out, "caught|caught|2");
}

/// A dynamic property `$count` widens untyped declared slots like `$o->$name = $n`, and the
/// object is the one in place once the other arguments have run.
#[test]
fn test_str_replace_count_dynamic_property_on_declared_slots() {
    let out = compile_and_run(
        r#"<?php
class T { public $q; public $u = "x"; public $s = "aaa"; function set(string $k) { str_replace("a", "b", "aa", $this->$k); } }
$t = new T; str_replace("a", "b", "aaa", $t->{"q"}); echo $t->q;
$n = "u"; str_replace("a", "b", "a", $t->$n); echo $t->u;
$t->set("q"); echo $t->q, "|";
$k = "q"; str_replace("a", "b", ($z = new T)->s, $z->$k); echo $z->q, "|";
class Swap { function __toString(): string { global $o, $other; $o = $other; return "a"; } }
$o = new stdClass; $other = new stdClass; $first = $o; $n = "c";
str_replace(new Swap, "b", "aaa", $o->$n); echo json_encode($first), json_encode($other);
$o = $first; str_replace(new Swap, "b", ($m = "aa"), $o->$n); echo json_encode($first);
$k = "a"; $p = new stdClass; str_replace(count: $p->$k, search: "a", replace: $k = "b", subject: "aaa"); echo json_encode($p);
class Gone { function __destruct() { echo "gone "; } }
function run() { $g = new Gone; $k = "c"; str_replace("a", "b", "aa", $g->$k); $g = null; echo "after"; }
run();
$p = new stdClass; $k = "c"; $a = ["a", "b", "aaa"];
echo "|", str_replace(...$a, count: $p->$k), $p->c;
echo str_replace(...["a", "b", "aa"], count: $p->$k), $p->c;
echo str_replace("a", ...["b", "a"], count: $p->$k), $p->c;
$b = [["a", "b"], "B", ["aab"]]; echo json_encode(str_ireplace(...$b, count: $n)), $n;
"#,
    );
    assert_eq!(out, r#"312|3|{"c":3}{}{"c":2}{"a":3}gone after|bbb3bb2b1["BBB"]5"#);
}
