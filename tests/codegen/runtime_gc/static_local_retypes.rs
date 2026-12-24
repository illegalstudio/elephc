//! Purpose:
//! Heap-debug regressions for function statics whose value changes type between calls.
//!
//! Called from:
//! - `tests/codegen/runtime_gc.rs` in the codegen integration test suite.
//!
//! Key details:
//! - A call enters with whatever the previous one stored, so the initializer's type describes
//!   the static only until the first store of another type. Reads used to keep that type:
//!   floats were truncated, an overflowed counter wrapped and a `null` did not compile.
//! - The checker and EIR lowering each decide this, so fixtures read the static both before
//!   the store (the checker's return type) and after it (the storage).
//! - Expected output was cross-checked against PHP 8.3.

use crate::support::{compile_and_run_with_heap_debug, compile_cli_file_with_flags_expect_failure};

/// Runs one fixture and asserts its stdout, a clean exit and a clean heap summary.
fn assert_static_output(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, expected, "stderr: {}", out.stderr);
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "a retyped static leaked: {}",
        out.stderr
    );
}

/// An `int` static that receives a float keeps its fraction, with and without a closure call
/// that uses the static, in functions, methods, closures and generators.
#[test]
fn test_static_int_keeps_a_stored_float() {
    assert_static_output(
        r#"<?php
function opaque() { static $x = 0; $x += 1.5; $h = [function ($q) { return $q; }]; $h[0]($x); return $x; }
function plain() { static $x = 0; $x += 1.5; return $x; }
function before() { static $x = 0; $r = $x; $x = 1.5; return $r; }
function looped() { static $x = 0; for ($i = 0; $i < 3; $i++) { $x += 0.5; } return $x; }
function promoted(int $k) {
    static $t = 0;
    $sum = 0;
    for ($i = 0; $i < $k; $i++) { $sum += PHP_INT_MAX; }
    $r = $t;
    $t = $sum;
    return $r;
}
class K { public function half() { static $x = 1; $r = $x; $x /= 2; return $r; } }
function gen() { static $x = 0; yield $x; $x += 1.5; yield $x; }
echo opaque(), ",", opaque(), "|", plain(), ",", plain(), ",", plain(), "\n";
var_dump(before(), before(), looped(), looped());
var_dump(promoted(3), promoted(1), promoted(0));
$k = new K();
var_dump($k->half(), $k->half(), $k->half());
$f = function () { static $x = 0; $r = $x; $x += 0.25; return $r; };
var_dump($f(), $f());
foreach (gen() as $v) { echo $v, ";"; }
foreach (gen() as $v) { echo $v, ";"; }
"#,
        "1.5,3|1.5,3,4.5\n\
         int(0)\nfloat(1.5)\nfloat(1.5)\nfloat(3)\n\
         int(0)\nfloat(2.7670116110564327E+19)\nint(9223372036854775807)\n\
         int(1)\nfloat(0.5)\nfloat(0.25)\n\
         int(0)\nfloat(0.25)\n\
         0;1.5;1.5;3;",
    );
}

/// An integer counter that overflows stays a float on the next call instead of wrapping.
#[test]
fn test_static_counter_overflow_stays_float() {
    assert_static_output(
        r#"<?php
function up() { static $x = PHP_INT_MAX; $x++; return $x; }
function up_opaque() { static $x = PHP_INT_MAX; $x++; $h = [function ($q) { return $q; }]; $h[0]($x); return $x; }
function down() { static $x = PHP_INT_MIN; $x--; return $x; }
function post() { static $x = PHP_INT_MAX; $r = $x++; return $r; }
function id(): int { static $n = 0; return ++$n; }
var_dump(up(), up(), up_opaque(), up_opaque(), down(), down(), post(), post(), id(), id());
"#,
        "float(9.223372036854776E+18)\nfloat(9.223372036854776E+18)\n\
         float(9.223372036854776E+18)\nfloat(9.223372036854776E+18)\n\
         float(-9.223372036854776E+18)\nfloat(-9.223372036854776E+18)\n\
         int(9223372036854775807)\nfloat(9.223372036854776E+18)\nint(1)\nint(2)\n",
    );
}

/// A static assigned `null` compiles whatever its initializer, and the next call reads `null`.
#[test]
fn test_static_reads_a_stored_null() {
    assert_static_output(
        r#"<?php
class Node { public string $n = "node"; public function __destruct() { echo "gone\n"; } }
function plain() { static $x = 0; $r = $x; $x = null; return $r; }
function opaque() { static $x = 0; var_dump($x); $x = null; $h = [function ($q) { return $q; }]; var_dump($h[0]($x)); }
function compared() { static $x = 5; if ($x === null) { return "null"; } $x = null; return "set"; }
function counted(int $m) { static $x = 0; $x++; if ($m > 1) { $x = null; } return $x; }
function text() { static $x = "a"; $r = $x . "b"; $x = null; return $r; }
function items() { static $x = [1, 2]; $r = $x; $x = null; return $r; }
function object() { static $x = new Node(); if ($x === null) { return "none"; } $r = $x->n; $x = null; return $r; }
var_dump(plain(), plain());
opaque();
opaque();
var_dump(compared(), compared(), counted(1), counted(2), counted(1), text(), text());
echo json_encode([items(), items()]), "\n";
var_dump(object(), object());
"#,
        "int(0)\nNULL\nint(0)\nNULL\nNULL\nNULL\n\
         string(3) \"set\"\nstring(4) \"null\"\nint(1)\nNULL\nint(1)\n\
         string(2) \"ab\"\nstring(1) \"b\"\n[[1,2],null]\ngone\n\
         string(4) \"node\"\nstring(4) \"none\"\n",
    );
}

/// A `null` static accepts strings and other later values, and a string static that was reset
/// to `null` releases each string it replaces.
#[test]
fn test_null_static_holds_strings_and_other_values() {
    assert_static_output(
        r#"<?php
function cached(string $s) { static $x = null; if ($x === null) { $x = $s . "!"; } return $x; }
function swap($v) { static $x = null; $r = $x; $x = $v; return $r; }
function first() { static $x = null; $r = $x; $x = 5; return $r; }
function grow(string $s) { static $x = "a"; $x .= $s; if (strlen($x) > 4) { $x = null; } return $x; }
var_dump(cached("q"), cached("r"), first(), first());
foreach ([1, "two", 3.5, [1, 2], null, true] as $v) { echo json_encode(swap($v)), ";"; }
echo json_encode(swap(0)), "\n";
for ($i = 0; $i < 6; $i++) { echo json_encode(grow("q" . $i)), ";"; }
"#,
        "string(2) \"q!\"\nstring(2) \"q!\"\nNULL\nint(5)\n\
         null;1;\"two\";3.5;[1,2];null;true\n\
         \"aq0\";null;\"q2\";\"q2q3\";null;\"q5\";",
    );
}

/// Bool, float and array statics are read back with the type a later store gave them.
#[test]
fn test_static_bool_float_and_array_change_type() {
    assert_static_output(
        r#"<?php
function flag() { static $x = true; $r = $x; $x = 3; return $r; }
function real() { static $x = 1.5; $r = $x; $x = 3; return $r; }
function cell() { static $x = [1, 2]; $r = $x[0]; $x[0] = "s"; return $r; }
function pushed() { static $x = [1]; $x[] = "s"; return json_encode($x); }
function keyed() { static $x = [1]; $r = json_encode($x); $x["k"] = 2.5; return $r; }
function cleared() { static $x = [1, 2]; $r = count($x); $x = []; return $r; }
var_dump(flag(), flag(), real(), real(), cell(), cell());
echo pushed(), pushed(), keyed(), keyed(), cleared(), cleared(), "\n";
"#,
        "bool(true)\nint(3)\nfloat(1.5)\nint(3)\nint(1)\nstring(1) \"s\"\n\
         [1,\"s\"][1,\"s\",\"s\"][1]{\"0\":1,\"k\":2.5}20\n",
    );
}

/// A static addressed by a typed by-reference parameter keeps that type, and what a name holds
/// after `unset` or `=&` detached it does not retype the static it named before.
#[test]
fn test_static_bound_by_reference_keeps_its_type() {
    assert_static_output(
        r#"<?php
function inc(int &$a): void { $a += 2; }
function after() { static $n = 0; inc($n); $n = $n + 1; return $n; }
function detached() { static $x = 0; inc($x); $r = $x; unset($x); return $r . (isset($x) ? "y" : "n"); }
function rebound(): int { static $x = 0; $y = 7; inc($x); $x = &$y; $x++; return $y; }
var_dump(after(), after(), detached(), detached(), rebound(), rebound());
"#,
        "int(3)\nint(6)\nstring(2) \"2n\"\nstring(2) \"4n\"\nint(8)\nint(8)\n",
    );
}

/// The lazily initialized static keeps its object type under a declared return type, however the
/// missing instance is tested, and the instance survives between calls.
#[test]
fn test_static_lazy_object_under_declared_return_type() {
    assert_static_output(
        r#"<?php
class A { public int $n = 0; }
class B extends A { public int $m = 9; }
function falsy(): A { static $o = null; if (!$o) { $o = new A(); } $o->n += 1; return $o; }
function null_check(): A { static $o = null; if ($o === null) { $o = new A(); } $o->n += 1; return $o; }
function truthy(): A { static $o; if ($o) { return $o; } $o = new A(); $o->n = 5; return $o; }
function either(bool $s): A { static $o = null; if (!$o) { if ($s) { $o = new B(); } else { $o = new A(); } } $o->n += 1; return $o; }
function param(?A $o): A { if (!$o) { $o = new A(); } return $o; }
echo falsy()->n, falsy()->n, null_check()->n, null_check()->n, truthy()->n, truthy()->n, either(true)->n, either(false)->n, param(null)->n;
"#,
        "121255120",
    );
}

/// A value stored through another name for the static, an `=&` alias, a by-reference capture or
/// an array element, retypes it like a store through its own name.
#[test]
fn test_static_retyped_through_a_reference() {
    assert_static_output(
        r#"<?php
function inc(int &$a): void { $a += 2; }
function stored() { static $x = 0; $a = &$x; $a = 1.5; echo $x, ","; }
function before() { static $x = 0; $r = $x; $a = &$x; $a += 1.5; return $r; }
function chained() { static $x = 0; $a = &$x; $b = &$a; $b += 2.5; return $x; }
function overflowed() { static $x = PHP_INT_MAX; $a = &$x; $a++; return $x; }
function reset_null() { static $x = 0; $r = $x; $a = &$x; $a = null; return $r; }
function chosen(bool $c) { static $x = 0; static $y = 0; if ($c) { $a = &$x; } else { $a = &$y; } $a += 0.5; return $x . "/" . $y; }
function captured() { static $x = 0; $g = function () use (&$x) { $x += 1.5; }; $g(); return $x; }
function element() { static $x = 0; $o = [&$x]; $o[0] = 1.5; return $x; }
function pushed() { static $x = [1]; $a = &$x; $a[] = "s"; return json_encode($x); }
function typed() { static $x = 0; $a = &$x; inc($a); $x++; return $x; }
function released() { static $x = 0; $a = &$x; $a++; unset($a); $a = 0.5; return $x + $a; }
stored(); stored(); echo "\n";
var_dump(before(), before(), chained(), chained(), overflowed(), overflowed());
var_dump(reset_null(), reset_null(), chosen(true), chosen(false), chosen(true));
var_dump(captured(), captured(), element(), element());
echo pushed(), pushed(), typed(), typed(), "|", released(), ",", released(), "\n";
"#,
        "1.5,1.5,\n\
         int(0)\nfloat(1.5)\nfloat(2.5)\nfloat(5)\n\
         float(9.223372036854776E+18)\nfloat(9.223372036854776E+18)\n\
         int(0)\nNULL\nstring(5) \"0.5/0\"\nstring(7) \"0.5/0.5\"\nstring(5) \"1/0.5\"\n\
         float(1.5)\nfloat(3)\nfloat(1.5)\nfloat(1.5)\n\
         [1,\"s\"][1,\"s\",\"s\"]36|1.5,2.5\n",
    );
}

/// `=&` that points a retyped static's name at an ordinary local boxes that local too, on
/// every path. The local's raw payload used to be read as a box, which crashed.
#[test]
fn test_retyped_static_rebound_to_a_local() {
    assert_static_output(
        r#"<?php
function always() { static $x = 0; $y = 100; $x = &$y; $x += 0.5; return "$x/$y"; }
function added($c) { static $x = 0; $y = 100; if ($c) { $x = &$y; } $x += 1; return "$x/$y"; }
function fraction($c) { static $x = 0; $y = 100; if ($c) { $x = &$y; } $x += 0.5; return "$x/$y"; }
function text($c) { static $x = 0; $y = "s"; if ($c) { $x = &$y; } return $x; }
function param($c, int $y) { static $x = 0; $x += 0.5; if ($c) { $x = &$y; } return "$x/$y"; }
function other($c) { static $x = 0; static $y = 10; $x += 0.5; if ($c) { $x = &$y; } return "$x/$y"; }
echo always(), " ", always(), "\n";
echo added(0), " ", added(1), " ", added(0), " ", added(1), "\n";
echo fraction(0), " ", fraction(1), " ", fraction(0), " ", fraction(1), "\n";
echo text(0), text(1), text(0), " ", param(0, 7), " ", param(1, 8), " ", param(0, 9), "\n";
echo other(0), " ", other(1), " ", other(0), "\n";
"#,
        "100.5/100.5 100.5/100.5\n\
         1/100 101/101 2/100 101/101\n\
         0.5/100 100.5/100.5 1/100 100.5/100.5\n\
         0s0 0.5/7 8/8 1.5/9\n\
         0.5/10 10/10 1.5/10\n",
    );
}

/// A property or a typed parameter keeps its raw cell. Binding a boxed static's name to it
/// compiles while every later access is on that path, and is refused otherwise.
#[test]
fn test_retyped_static_rebound_to_raw_storage() {
    assert_static_output(
        r#"<?php
class K { public int $p = 1; public mixed $m = 6; public static mixed $s = 7; }
function read(K $o) { static $x = null; $x = &$o->p; return $x; }
function branch(K $o, bool $c) { static $x = null; if ($c) { $x = &$o->p; return $x; } $r = $x; $x = 1.5; return $r; }
function show($v) { echo json_encode($v), " "; }
function change(&$v) { $v = "s"; }
function opaque(K $o, bool $c, callable $g) { static $x = null; if ($c) { $x = &$o->m; } $g($x); }
function boxed(int $c) { static $x = 0; $o = new K; if ($c == 1) { $x = &$o->m; } if ($c == 2) { $x = &K::$s; } $x += 1.5; return "$x/$o->m/" . K::$s; }
$k = new K;
echo read($k), read($k), json_encode([branch($k, true), branch($k, false), branch($k, false), branch($k, true)]), "\n";
echo boxed(0), " ", boxed(1), " ", boxed(2), " ", boxed(0), "\n";
foreach ([$argc > 5 ? "change" : "show", $argc > 5 ? "show" : "change", "show"] as $g) { opaque($k, true, $g); opaque($k, false, $g); }
echo json_encode($k), "\n";
"#,
        "11[1,null,1.5,1]\n1.5/6/7 7.5/7.5/7 8.5/6/8.5 3/6/8.5\n6 null \"s\" \"s\" {\"p\":1,\"m\":\"s\"}\n",
    );
    for source in [
        "class K { public int $p = 5; } function f(K $o, $c) { static $x = 0; if ($c) { $x = &$o->p; } $x += 1.5; return $x; } echo f(new K, 1);",
        "class K { public static int $p = 5; } function f($c) { static $x = 0; $x += 0.5; if ($c) { $x = &K::$p; $x += 1; } return $x; } echo f(1);",
        "function f($c, int &$y) { static $x = 0; if ($c) { $x = &$y; } $x += 0.5; return $x; } $n = 3; echo f(1, $n);",
        "class K { public int $p = 5; } function f(K $o) { static $x = null; try { $x = &$o->p; throw new Exception(); } catch (Exception $e) { return $x; } } echo f(new K);",
        "function g($v) { echo $v; } function h(&$v) { echo $v; } function f($c, int &$y, callable $g) { static $x = null; if ($c) { $x = &$y; } $g($x); } $n = 7; f(1, $n, $argc > 5 ? 'h' : 'g');",
        "class K { public int $p = 5; } function g($v) { echo $v; } function h(&$v) { echo $v; } function f(K $o, $c, callable $g) { static $x = null; if ($c) { $x = &$o->p; } $g($x); } f(new K, 1, $argc > 5 ? 'h' : 'g');",
        "class K { public int $p = 5; } function f(K $o) { static $x = null; $x = &$o->p; $g = function () use (&$x) { return $x; }; return $g(); } echo f(new K);",
    ] {
        let error = compile_cli_file_with_flags_expect_failure(&format!("<?php {source}"), &[]);
        assert!(
            error.contains("Static $x cannot be bound by reference to this storage"),
            "not refused for: {source}\n{error}"
        );
    }
}

/// A nullable integer stored in a plain static is boxed with its own tag.
#[test]
fn test_static_int_receives_a_nullable_int() {
    assert_static_output(
        r#"<?php
function swap(?int $v) { static $x = 0; $r = $x; $x = $v; return $r; }
function toggle() { static $x = 0; $x = $x === null ? 1 : null; return $x; }
function from_null() { static $x = null; $x = $x === null ? 1 : null; return $x; }
echo json_encode([swap(3), swap(null), swap(4), swap(1), toggle(), toggle(), toggle(), from_null(), from_null()]);
"#,
        "[0,3,null,4,null,1,null,1,null]",
    );
}
