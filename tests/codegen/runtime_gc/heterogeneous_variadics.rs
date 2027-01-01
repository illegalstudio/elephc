//! Purpose:
//! Verifies that an untyped variadic keeps the type and ownership of every collected argument
//! when the arguments, or the call sites, disagree.
//!
//! Called from:
//! - The runtime GC codegen integration suite.
//!
//! Key details:
//! - The body used to be compiled for the first argument's type alone: `many("two", 1.5)` read
//!   the float as a string pair and aborted. Every fixture therefore prints each value's type.
//! - Fixtures run under heap debug, because a boxed collector owns a cell per element.
//! - Every expected output was produced by the PHP interpreter.

use crate::support::*;

/// Defines the `show` helper every fixture prints one value and its PHP type with.
const SHOW: &str = r#"<?php
function show($v) { return gettype($v) . ':' . json_encode($v); }
"#;

/// Compiles `body` after the `show` helper and asserts its stdout and a leak-free heap.
fn assert_variadic_output(body: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(&format!("{SHOW}{body}"));
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected, "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A string and a float collected by one call keep their own types in `foreach`.
#[test]
fn test_heterogeneous_variadic_function_foreach() {
    let out = compile_and_run_with_heap_debug(
        "<?php function many(...$r) { foreach ($r as $v) { var_dump($v); } } many('two', 1.5);",
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "string(3) \"two\"\nfloat(1.5)\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `count`, constant indexing and writes work after a regular parameter, for every value kind.
#[test]
fn test_heterogeneous_variadic_function_index_count_and_write() {
    assert_variadic_output(
        r#"
function pick($head, ...$r) {
    echo $head, count($r), '|', show($r[0]), '|', show($r[1]), '|', show($r[2]), '|', show($r[3]), "\n";
    $kept = $r;
    $r[1] = 'new';
    $r[] = 9;
    echo json_encode($r), json_encode($kept), "\n";
}
pick('a', 'two', 1.5, null, [1, 'k' => 'v']);
pick('b', true, 7, false, [str_repeat('x', 2)]);
"#,
        "a4|string:\"two\"|double:1.5|NULL:null|array:{\"0\":1,\"k\":\"v\"}\n\
         [\"two\",\"new\",null,{\"0\":1,\"k\":\"v\"},9][\"two\",1.5,null,{\"0\":1,\"k\":\"v\"}]\n\
         b4|boolean:true|integer:7|boolean:false|array:[\"xx\"]\n\
         [true,\"new\",false,[\"xx\"],9][true,7,false,[\"xx\"]]\n",
    );
}

/// Calls that are homogeneous on their own but disagree with each other share one boxed body.
#[test]
fn test_heterogeneous_variadic_across_call_sites() {
    assert_variadic_output(
        r#"
function each(...$r) { echo count($r); foreach ($r as $v) { echo ' ', show($v); } echo "\n"; }
function lateEmpty(...$r) { foreach ($r as $v) { echo show($v), "\n"; } }
function fromBody() { each(false); }
each(); each(1, 2); each('a', 'b'); each(2.5); each(null); fromBody();
lateEmpty(); lateEmpty('only', 'strings');
"#,
        "0\n2 integer:1 integer:2\n2 string:\"a\" string:\"b\"\n1 double:2.5\n1 NULL:null\n\
         1 boolean:false\nstring:\"only\"\nstring:\"strings\"\n",
    );
}

/// Objects of two classes are dispatched and read through their own layouts.
#[test]
fn test_heterogeneous_variadic_objects() {
    assert_variadic_output(
        r#"
class First { public $n = 1; function name() { return 'first'; } }
class Second { public $pad = 'pad'; public $n = 2; function name() { return 'second'; } }
function names(...$r) { foreach ($r as $o) { echo get_class($o), $o->name(), $o->n, "\n"; } }
names(new First, new Second);
names(new Second);
"#,
        "Firstfirst1\nSecondsecond2\nSecondsecond2\n",
    );
}

/// Spreads of arrays with different element types fill the regular parameter first and the
/// collector with the rest, alone, beside other arguments, and forwarded from a collector.
#[test]
fn test_heterogeneous_variadic_spreads() {
    assert_variadic_output(
        r#"
function tail($head, ...$r) { echo show($head), '|', count($r); foreach ($r as $v) { echo ' ', show($v); } echo "\n"; }
function all(...$r) { foreach ($r as $v) { echo show($v), ' '; } echo "\n"; }
function forward(...$r) { all(...$r); all('first', ...$r); }
$strings = ['x', 'y']; $floats = [1.5, 2.5]; $mixed = [1, 'z', null];
tail(...$strings); tail(1, ...$strings); tail(...$mixed);
all(...$strings, ...$floats); all('s', ...$floats); all(1, ...['q', 2.5]);
forward('two', 1.5, 3);
"#,
        "string:\"x\"|1 string:\"y\"\n\
         integer:1|2 string:\"x\" string:\"y\"\n\
         integer:1|2 string:\"z\" NULL:null\n\
         string:\"x\" string:\"y\" double:1.5 double:2.5 \n\
         string:\"s\" double:1.5 double:2.5 \n\
         integer:1 string:\"q\" double:2.5 \n\
         string:\"two\" double:1.5 integer:3 \n\
         string:\"first\" string:\"two\" double:1.5 integer:3 \n",
    );
}

/// A tail only a recursive or mutually recursive call collects still widens the body, although
/// that body is being checked when the call is found.
#[test]
fn test_heterogeneous_variadic_recursive_calls() {
    assert_variadic_output(
        r#"
function direct($n, ...$r) {
    foreach ($r as $v) { echo show($v), ' '; }
    echo "\n";
    if ($n > 0) { direct($n - 1, [1], 's', ...$r); }
}
function ping(...$r) { if (count($r) < 3) { pong('s', ...$r); } echo json_encode($r), "\n"; }
function pong(...$r) { if (count($r) < 3) { ping(1.5, ...$r); } echo json_encode($r), "\n"; }
direct(1, 2);
ping(1);
"#,
        "integer:2 \narray:[1] string:\"s\" integer:2 \n\
         [1.5,\"s\",1]\n[\"s\",1]\n[1]\n",
    );
}

/// Methods, static methods, constructors and overrides reached through a parent type or `self::`
/// collect disagreeing arguments.
#[test]
fn test_heterogeneous_variadic_methods() {
    assert_variadic_output(
        r#"
class Base {
    public $kept;
    function __construct(...$r) { $this->kept = $r; }
    function inst(...$r) { echo 'base', count($r), json_encode($r), show($r[0]), "\n"; }
    static function stat($head, ...$r) { foreach ($r as $v) { echo show($v), ' '; } echo "\n"; }
    function forward(...$r) { $this->inst(...$r); self::stat('h', ...$r); }
}
class Child extends Base {
    function inst(...$r) { echo 'child '; foreach ($r as $v) { echo show($v), ' '; } parent::inst(...$r); }
}
function viaParent(Base $b) { $b->inst('two', 1.5); }
$b = new Base('two', 1.5, null);
echo json_encode($b->kept), "\n";
$b->inst(1); viaParent($b); viaParent(new Child); $b->forward('f', 2, 2.5);
Base::stat(0, true, 'x');
"#,
        "[\"two\",1.5,null]\n\
         base1[1]integer:1\n\
         base2[\"two\",1.5]string:\"two\"\n\
         child string:\"two\" double:1.5 base2[\"two\",1.5]string:\"two\"\n\
         base3[\"f\",2,2.5]string:\"f\"\n\
         string:\"f\" integer:2 double:2.5 \n\
         boolean:true string:\"x\" \n",
    );
}

/// Closures, arrow functions, first-class callables and `call_user_func*` collect them too.
#[test]
fn test_heterogeneous_variadic_closures_and_callables() {
    assert_variadic_output(
        r#"
function named(...$r) { foreach ($r as $v) { echo show($v), ' '; } echo count($r), "\n"; }
$closure = function (...$r) { foreach ($r as $v) { echo show($v), ' '; } echo count($r), show($r[0]), "\n"; };
$arrow = fn(...$r) => $r;
$list = [1, 'b'];
$closure('two', 1.5); $closure(3); $closure(...$list);
echo json_encode($arrow('a', 1.5)), "\n";
$callable = named(...);
$callable('two', 1.5); call_user_func('named', 1, 'z'); call_user_func_array('named', ['a', 1.25]);
"#,
        "string:\"two\" double:1.5 2string:\"two\"\n\
         integer:3 1integer:3\n\
         integer:1 string:\"b\" 2integer:1\n\
         [\"a\",1.5]\n\
         string:\"two\" double:1.5 2\n\
         integer:1 string:\"z\" 2\n\
         string:\"a\" double:1.25 2\n",
    );
}

/// `debug_backtrace()` reads the collector of a function, a method, a static method and a closure.
#[test]
fn test_heterogeneous_variadic_debug_backtrace_arguments() {
    assert_variadic_output(
        r#"
function traced(...$r) { return json_encode(debug_backtrace()[0]['args']); }
class Traced {
    function inst($head, ...$r) { return json_encode(debug_backtrace()[0]['args']); }
    static function stat(...$r) { return json_encode(debug_backtrace()[0]['args']); }
}
$closure = function (...$r) { return json_encode(debug_backtrace()[0]['args']); };
echo traced('two', 1.5, null), traced(1), traced(), "\n";
echo (new Traced)->inst('h', 1, 2.5), Traced::stat(1, 'z'), $closure('a', 1.5, 2), "\n";
"#,
        "[\"two\",1.5,null][1][]\n[\"h\",1,2.5][1,\"z\"][\"a\",1.5,2]\n",
    );
}

/// The report of an uncaught exception renders the collected arguments of every live frame.
#[test]
fn test_heterogeneous_variadic_uncaught_exception_trace() {
    let out = compile_and_run_capture_raw(
        r#"<?php
class Thrower { function raise(...$r) { throw new Exception('boom'); } }
function outer($head, ...$r) { $f = function (...$c) { (new Thrower)->raise(...$c); }; $f(...$r); }
outer('head', 'two', 1.5, null, 3, [1]);
"#,
    );
    assert!(!out.success, "the exception must terminate the program: {}", out.stdout);
    for frame in [
        "Thrower->raise('two', 1.5, NULL, 3, Array)",
        "{closure:outer():3}('two', 1.5, NULL, 3, Array)",
        "outer('head', 'two', 1.5, NULL, 3, Array)",
    ] {
        assert!(out.stdout.contains(frame), "missing {frame} in:\n{}", out.stdout);
    }
}

/// A recursive call inside one include variant widens the collector of the whole group.
#[test]
fn test_heterogeneous_variadic_include_variants() {
    let out = compile_and_run_files(
        &[
            ("main.php", "<?php if ($argc > 0) { require 'a.php'; } else { require 'b.php'; } v(1); v('two', null);"),
            ("a.php", "<?php function v(...$r) { foreach ($r as $x) { var_dump($x); } if (count($r) < 2) { v('s', 1.5, ...$r); } }"),
            ("b.php", "<?php function v(...$r) { echo count($r); }"),
        ],
        "main.php",
    );
    assert_eq!(out, "int(1)\nstring(1) \"s\"\nfloat(1.5)\nint(1)\nstring(3) \"two\"\nNULL\n");
}

/// A function checked before a later call widened the collector still returns the boxed array its
/// callee builds, through a chain of callers and inside a body that is still being checked.
#[test]
fn test_heterogeneous_variadic_forwarded_through_earlier_callers() {
    assert_variadic_output(
        r#"
function pack_all(...$r) { return $r; }
function one() { return pack_all(1); }
function two() { return one(); }
function readTwo() { $x = two(); return $x[0]; }
function widenInside() { $a = pack_all(4); pack_all('t'); return $a; }
function readInside() { $b = widenInside(); return $b[0]; }
echo show(readTwo()), ' ', show(readInside()), "\n";
pack_all('s', 2.5);
$z = two();
echo show($z), ' ', show($z[0]), "\n";
"#,
        "integer:1 integer:4\narray:[1] integer:1\n",
    );
}

/// The same chain through an ordinary untyped parameter, whose later call changes the return too.
#[test]
fn test_respecialized_parameter_refreshes_forwarding_callers() {
    assert_variadic_output(
        r#"
function wrap($x) { return [$x]; }
function one() { return wrap(1); }
function two() { return one(); }
function readTwo() { $x = two(); return $x[0]; }
echo show(readTwo()), "\n";
wrap('s');
$z = two();
echo show($z), "\n";
"#,
        "integer:1\narray:[1]\n",
    );
}
