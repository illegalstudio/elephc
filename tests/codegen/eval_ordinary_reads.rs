//! Purpose:
//! End-to-end tests for the warnings of interpreted reads that find nothing.
//!
//! Called from:
//! - `cargo test --test codegen_tests_eval` through Rust's test harness.
//!
//! Key details:
//! - Every fragment depends on `$argc`, so the interpreter runs it instead of the compiler.
//! - Cases follow php-src: `offset_string`, `str_offset_003`, `bug31098`, `bug35017`, `undef_index_to_exception`.

use super::eval_fragment_programs::*;

/// Missing keys, offsets and properties warn once and answer `null` or `""`; probes stay silent.
#[test]
fn test_eval_reads_warn_about_what_is_missing() {
    let out = evaluated(r##"function caught(callable $call): void {
    try {
        var_dump($call());
    } catch (Throwable $e) {
        echo get_class($e), ": ", $e->getMessage(), "\n";
    }
}
$list = [1];
echo $list[5];
echo $list["key"];
echo isset($list[9]) ? "set" : "unset", empty($list["b"]) ? "empty" : "full", "\n";
$none = null;
echo $none["a"], $none["a"]["b"] ?? "quiet", "\n";
$number = 5;
var_dump($number[0]);
$object = new stdClass;
echo $object->missing;
echo $object->missing ?? "quiet", "\n";
echo $none->missing;
echo $none?->missing;
$text = "Sitting on a corner";
var_dump($text[1], $text[0.0836], $text[null], $text["13"], $text["15 and then some"], $text[true]);
var_dump($text[-1], $text[99], $text[-99], $text[2][-1]);
caught(function () use ($text) { return $text["run away"]; });
caught(function () use ($text) { return $text["14.5"]; });
caught(function () use ($text) { return $text[[1]]; });
caught(function () use ($text) { return $text[new stdClass]; });
var_dump(isset($text["b"]), isset($text[0]), isset($text["0"]), isset($text[-20]), isset($text["0.5"]));
foreach ([1, 2] as $turn) {
    echo $list[$turn];
}
"##);
    assert_eq!(out, r##"Undefined array key 5 @ MAIN(44) : eval()'d code:9
Undefined array key "key" @ MAIN(44) : eval()'d code:10
unsetempty
Trying to access array offset on null @ MAIN(44) : eval()'d code:13
quiet
Trying to access array offset on int @ MAIN(44) : eval()'d code:15
NULL
Undefined property: stdClass::$missing @ MAIN(44) : eval()'d code:17
quiet
Attempt to read property "missing" on null @ MAIN(44) : eval()'d code:19
String offset cast occurred @ MAIN(44) : eval()'d code:22
String offset cast occurred @ MAIN(44) : eval()'d code:22
Illegal string offset "15 and then some" @ MAIN(44) : eval()'d code:22
String offset cast occurred @ MAIN(44) : eval()'d code:22
string(1) "i"
string(1) "S"
string(1) "S"
string(1) "c"
string(1) "r"
string(1) "i"
Uninitialized string offset 99 @ MAIN(44) : eval()'d code:23
Uninitialized string offset -99 @ MAIN(44) : eval()'d code:23
string(1) "r"
string(0) ""
string(0) ""
string(1) "t"
TypeError: Cannot access offset of type string on string
TypeError: Cannot access offset of type string on string
TypeError: Cannot access offset of type array on string
TypeError: Cannot access offset of type stdClass on string
bool(false)
bool(true)
bool(true)
bool(false)
bool(false)
Undefined array key 1 @ MAIN(44) : eval()'d code:30
Undefined array key 2 @ MAIN(44) : eval()'d code:30
"##);
}

/// An exception thrown by the error handler replaces the value and is caught in the fragment.
#[test]
fn test_eval_error_handlers_may_throw_from_a_read() {
    let out = evaluated(r##"set_error_handler(function ($level, $message, $file, $line) {
    throw new ErrorException($message, 0, $level, $file, $line);
});
$test = [];
foreach ([
    function () use ($test) { return $test[0]; },
    function () use ($test) { return $test["key"]; },
    function () { return $undefined; },
    function () { return strlen(null); },
    function () { return "abc"[10]; },
    function () { return (new stdClass)->gone; },
] as $read) {
    try {
        var_dump($read());
    } catch (ErrorException $e) {
        echo $e->getMessage(), ":", $e->getLine(), "\n";
    }
}
try {
    if ($a) { echo "1\n"; } else { echo "0\n"; }
    echo "?\n";
} catch (Exception $e) {
    echo "This Exception should be caught\n";
}
"##);
    assert_eq!(out, r##"Undefined array key 0:6
Undefined array key "key":7
Undefined variable $undefined:8
strlen(): Passing null to parameter #1 ($string) of type string is deprecated:9
Uninitialized string offset 10:10
Undefined property: stdClass::$gone:11
This Exception should be caught
"##);
}

/// A short-circuited `?->` chain skips its remaining links and their warnings; a real `null`
/// further down the chain still warns.
#[test]
fn test_eval_short_circuited_chains_stay_silent() {
    let out = evaluated(r##"$none = null;
$some = new stdClass;
$some->child = null;
var_dump($none?->child->name, $none?->child["key"], $none?->child->run(), $none?->{"child"}->name);
var_dump($none?->list[$some->absent]);
echo $some?->child->name;
"##);
    assert_eq!(out, r##"NULL
NULL
NULL
NULL
NULL
Attempt to read property "name" on null @ MAIN(19) : eval()'d code:6
"##);
}

/// An intermediate property of a probe reaches `__get()` without an `__isset()`, only the
/// property `isset()` asks about needs one, and a get hook on the way runs once.
#[test]
fn test_eval_probes_read_intermediate_magic_properties() {
    let out = evaluated(r##"class Leaf { public $name = "x"; }
class Getter {
    public function __get($name) { echo "get $name;"; return new Leaf; }
}
class Refusing {
    public function __isset($name) { echo "isset $name;"; return false; }
    public function __get($name) { echo "get $name;"; return new Leaf; }
}
class Hooked {
    public Leaf $child { get { echo "hook;"; return new Leaf; } }
}
$getter = new Getter;
var_dump(isset($getter->child->name), empty($getter->child->name), $getter->child->name ?? "d");
var_dump(isset($getter->child), $getter->child->absent ?? "d");
$refusing = new Refusing;
var_dump(isset($refusing->child->name), $refusing->child->name ?? "d");
$hooked = new Hooked;
var_dump($hooked->child->name ?? "d");
"##);
    assert_eq!(out, r##"get child;get child;get child;bool(true)
bool(false)
string(1) "x"
get child;bool(false)
string(1) "d"
isset child;isset child;bool(false)
string(1) "d"
hook;string(1) "x"
"##);
}

/// A short-circuited chain computes no later name or offset, inside a probe either.
#[test]
fn test_eval_short_circuited_probes_compute_nothing() {
    let out = evaluated(r##"function noisy() { echo "[noisy]"; return "p"; }
$n = null;
echo $n?->child->{noisy()} ?? "1";
echo $n?->child->deep->{noisy()} ?? "2";
echo isset($n?->child->{noisy()}) ? "y" : "3";
echo empty($n?->child->{noisy()}) ? "4" : "n";
echo $n?->child[noisy()] ?? "5";
echo isset($n?->child[noisy()]) ? "y" : "6";
echo empty($n?->child[noisy()]) ? "7" : "n";
"##);
    assert_eq!(out, "1234567");
}
