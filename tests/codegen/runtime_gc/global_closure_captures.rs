//! Purpose:
//! Regressions for by-value closure captures of program globals.
//!
//! Called from:
//! - The runtime GC codegen integration suite.
//!
//! Key details:
//! - A program global is a top-level variable that some function declares `global`; it lives in
//!   a boxed symbol, so a capture borrows the box the next store replaces.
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
