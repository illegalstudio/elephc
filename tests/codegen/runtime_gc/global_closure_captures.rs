//! Purpose:
//! Regressions for by-value closure captures of program globals and of plain string locals.
//!
//! Called from:
//! - The runtime GC codegen integration suite.
//!
//! Key details:
//! - A program global is a top-level variable that some function declares `global`; it lives in
//!   a boxed symbol, so a capture borrows the box the next store replaces.
//! - A plain string local is copied into the closure, so direct calls must read that copy.
//! - Destructor order and heap diagnostics distinguish a retained capture from both a dangling
//!   box and a leaked one. Expected output was checked against `php`.

use crate::support::*;

/// Runs one fixture under heap diagnostics and requires its output and a clean leak summary.
fn assert_clean_output(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected, "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// An arrow function keeps the integer it captured after the global is stored again.
#[test]
fn test_closure_global_int_capture_survives_reassignment() {
    assert_clean_output(
        r#"<?php
function h() { global $k; echo json_encode($k), "|"; }
$k = 0; $g = fn() => $k; $k = 4;
echo $g(); h();
"#,
        "04|",
    );
}

/// A `use` clause keeps strings and arrays across top-level and in-function writes, on direct
/// calls and on calls through the descriptor.
#[test]
fn test_closure_global_heap_captures_survive_reassignment() {
    assert_clean_output(
        r#"<?php
function touch_globals() { global $s, $a; $s .= "+"; $a[] = 9; }
$s = "old" . $argc; $a = [$argc, 2];
$g = function ($x) use ($s, $a) { return $s . $x . json_encode($a); };
$s = "new" . $argc; $a[] = 3;
echo $g("-"), "|";
touch_globals();
echo $g("="), "|", call_user_func($g, "~"), "|", $s, json_encode($a);
"#,
        "old1-[1,2]|old1=[1,2]|old1~[1,2]|new1+[1,2,3,9]",
    );
}

/// The captured object dies with the closure, not with the global that lent it.
#[test]
fn test_closure_global_object_capture_keeps_destructor_timing() {
    assert_clean_output(
        r#"<?php
class Tracked {
    public $tag;
    public function __construct($tag) { $this->tag = $tag; }
    public function __destruct() { echo "~", $this->tag, " "; }
}
function h() { global $k; echo $k->tag, "|"; }
$k = new Tracked("a"); $g = fn() => $k->tag; $k = new Tracked("b");
echo $g(), " "; h();
unset($g); echo "after "; $k = null; echo "end";
"#,
        "a b|~a after ~b end",
    );
}

/// A closure stays alive through its own call when an argument drops the last other reference,
/// for a global closure, a local closure, and a call that throws.
#[test]
fn test_closure_call_keeps_captures_when_an_argument_drops_the_closure() {
    assert_clean_output(
        r#"<?php
class Tracked {
    public $tag;
    public function __construct($tag) { $this->tag = $tag; }
    public function __destruct() { echo "~", $this->tag, " "; }
}
function drop() { global $k, $g; $g = null; $k = null; return 1; }
function boom() { global $k, $g; $g = null; $k = null; throw new Exception("x"); }
function local_closure() {
    $o = new Tracked("local"); $f = function ($x) use ($o) { return $o->tag; }; $o = null;
    $r = $f($f = null); echo $r, "|";
}
$k = new Tracked("a"); $g = function ($x) use ($k) { return $k; };
$r = $g(drop()); echo "got ", $r->tag, " "; $r = null; echo "|";
$k = new Tracked("b"); $g = function ($x) use ($k) { return $k; };
try { $g(boom()); } catch (Exception $e) { echo "caught|"; }
local_closure();
"#,
        "got a ~a |~b caught|~local local|",
    );
}

/// The descriptor path pins its closure too: clearing the captured global can run a destructor,
/// which makes the later call go through the descriptor instead of the direct target.
#[test]
fn test_descriptor_call_keeps_captures_when_an_argument_drops_the_closure() {
    assert_clean_output(
        r#"<?php
class Tracked {
    public $tag;
    public function __construct($tag) { $this->tag = $tag; }
    public function __destruct() { echo "~", $this->tag, " "; }
}
function drop() { global $k, $g; $g = null; return "h"; }
$k = new Tracked("a"); $g = function ($x) use ($k) { return $k->tag . $x; }; $k = null;
echo $g(drop()), " end";
"#,
        "~a ah end",
    );
}

/// A direct call reads the string the closure copied, not the local's replaced bytes: inside a
/// function, for a top-level local, and for an immediately called closure.
#[test]
fn test_closure_local_string_capture_survives_reassignment() {
    assert_clean_output(
        r#"<?php
function m($a) {
    $k = "old" . $a; $g = function () use ($k) { return $k; }; $k = "new" . $a;
    echo $g(), $k, "|";
    unset($k); echo $g(), call_user_func($g), "|";
    for ($i = 0; $i < 3; $i++) { $s = "i" . $i; $f = fn($x) => $s . $x; $s = "j" . $i; echo $f("-"), $s, " "; }
    $e = ""; $h = fn() => "[" . $e . "]"; $e = "full" . $a; echo $h(), "|";
    $p = "in" . $a; echo (function ($x) use ($p) { return $p . $x; })($p = "out" . $a), "|";
}
m($argc);
$t = "top" . $argc; $g = fn() => $t; $t = "later" . $argc; echo $g(), $t;
"#,
        "old1new1|old1old1|i0-j0 i1-j1 i2-j2 []|in1out1|top1later1",
    );
}

/// The closure's string copy has one owner across nesting, aliases, by-reference siblings, a
/// throwing body, a generator, and an argument that drops the closure.
#[test]
fn test_closure_local_string_capture_has_one_owner() {
    assert_clean_output(
        r#"<?php
function m($a) {
    $k = "old" . $a; $n = 0;
    $g = function () use ($k, &$n) { $n++; return $k . $n; }; $k = "new" . $a;
    echo $g(), $g(), "|";
    $s = "deep" . $a; $z = fn() => fn() => $s; $s = "x" . $a; $y = $z(); $z = null; echo $y(), "|";
    $s = "one" . $a; $f = fn() => $s; $w = $f; $f = null; $s = "two" . $a; echo $w(), "|";
    $s = "err" . $a; $t = function () use ($s) { throw new Exception($s); }; $s = "no" . $a;
    try { $t(); } catch (Exception $e) { echo $e->getMessage(), "|"; }
    $s = "gen" . $a; $q = function () use ($s) { yield $s; yield $s . "b"; }; $s = "no" . $a;
    foreach ($q() as $v) { echo $v, ","; }
    $s = "kept" . $a; $d = function ($x) use ($s) { return $s; }; $s = "no" . $a;
    echo $d($d = null), "|";
}
m($argc);
"#,
        "old11old12|deep1|one1|err1|gen1,gen1b,kept1|",
    );
}

/// Returning the captured string hands the caller its own copy, so the closure can be called
/// again and the result outlives it, whether or not the body rewrote its local first.
#[test]
fn test_closure_returning_captured_string_keeps_its_capture() {
    assert_clean_output(
        r#"<?php
function m($a) {
    $k = "old" . $a; $plain = fn() => $k; $typed = fn(): string => $k;
    $edit = function () use ($k) { $k .= "+"; return $k; };
    $branch = function (int $x) use ($k): string { if ($x > 1) { return $k; } return "no" . $x; };
    $k = "new" . $a;
    echo $plain(), $plain(), $plain(), "|", $typed(), $typed(), "|", $edit(), $edit(), "|";
    echo $branch(2), $branch(1), $branch(3), "|";
    $r = $plain(); $plain = null; $fill = str_repeat("z", 4); echo $r, $fill, "|";
    echo implode(",", array_map($branch, [1, 2, 2])), "|", call_user_func($typed), $typed();
}
m($argc);
"#,
        "old1old1old1|old1old1|old1+old1+|old1no1old1|old1zzzz|no1,old1,old1|old1old1",
    );
}
