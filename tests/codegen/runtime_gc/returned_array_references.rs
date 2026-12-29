//! Purpose:
//! Verifies packed array locals that take a reference entry (`$l[0] = &$y;`) and then leave
//! their function: the returned array compiles, still aliases its source, and leaks nothing.
//!
//! Called from:
//! - The runtime GC codegen integration suite.
//!
//! Key details:
//! - A reference entry needs hash storage, so lowering promotes the packed local. The inferred
//!   return type has to name the promoted storage, or the backend cannot coerce the result.
//! - Every program runs with heap debugging and must end with a clean leak summary.

use crate::support::*;

/// Asserts the output of a program and that it releases every heap block.
fn assert_clean(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "program failed for: {source}\n{}", out.stderr);
    assert_eq!(out.stdout, expected, "wrong output for: {source}");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "leaked for: {source}\n{}",
        out.stderr
    );
}

/// The reported program: a packed local gains a reference to a string local and is returned.
#[test]
fn test_returned_packed_array_keeps_its_reference_entry() {
    assert_clean(
        r#"<?php
function f($s) { $y = $s; $l = [0]; $l[0] = &$y; $l[0] = "in"; echo $y, "\n"; return $l; }
$k = f("o" . $argc); echo $k[0], "\n";
"#,
        "in\nin\n",
    );
}

/// The first bind may create the array, fill an empty one, or run only on some paths.
#[test]
fn test_reference_entry_promotes_undefined_empty_and_conditional_arrays() {
    assert_clean(
        r#"<?php
function undefined($s) { $y = $s; $l[0] = &$y; $l[1] = 3; $y = "q"; return $l; }
$k = undefined("o" . $argc); echo $k[0], $k[1], "\n";
function emptied($s) { $y = $s; $l = []; $l[0] = &$y; $y = "z"; return $l; }
$k = emptied("o" . $argc); echo $k[0], "\n"; $k[] = "t"; echo implode(",", $k), "\n";
function branch($s, $b) { $y = $s; $l = [0]; if ($b) { $l[0] = &$y; $l[0] = "in"; } echo $y, "\n"; return $l; }
$k = branch("o" . $argc, $argc > 0); echo $k[0], "\n";
$k = branch("o", $argc > 5); echo $k[0], "\n";
"#,
        "q3\nz\nz,t\nin\nin\no\n0\n",
    );
}

/// A bind inside a loop promotes the array for the reads that run on the next iteration.
#[test]
fn test_reference_entries_bound_in_a_loop_are_returned() {
    assert_clean(
        r#"<?php
function f($n) { $l = [0]; for ($i = 0; $i < 3; $i++) { $y = "s" . $i; $l[$i] = &$y; unset($y); } return $l; }
$k = f($argc); echo implode(",", $k), "\n";
"#,
        "s0,s1,s2\n",
    );
}

/// Method, static method and closure results carry the promoted storage and its only owner.
#[test]
fn test_methods_and_closures_return_reference_entries() {
    assert_clean(
        r#"<?php
class A { public $p;
 function f($s) { $y = $s; $l = [0]; $l[0] = &$y; $l[0] = "in"; echo $y, "\n"; return $l; }
 static function s($s) { $y = $s; $l = [0]; $l[0] = &$y; $l[0] = "in"; return $l; } }
$a = new A; $k = $a->f("o" . $argc); echo $k[0], "\n"; $a->p = A::s("q" . $argc); echo $a->p[0], "\n";
$h = function($s) { $y = $s; $l = [0]; $l[0] = &$y; $l[0] = "cl"; return $l; }; echo $h("x" . $argc)[0], "\n";
"#,
        "in\nin\nin\ncl\n",
    );
}

/// The caller's variable and the returned entry stay one reference after the callee returns.
#[test]
fn test_returned_reference_entry_aliases_the_callers_variable() {
    assert_clean(
        r#"<?php
function f(&$y) { $l = [0]; $l[0] = &$y; $l[0] = "in"; return $l; }
$v = "o" . $argc; $k = f($v); echo $v, $k[0], "\n"; $k[0] = "x"; echo $v, "\n"; $v = "y"; echo $k[0], "\n";
"#,
        "inin\nx\ny\n",
    );
}

/// An interior element alias is a source that cannot hand out its own cell.
#[test]
fn test_reference_entry_can_bind_an_element_alias() {
    assert_clean(
        r#"<?php
function f($n) { $a = [$n, 2]; $r = &$a[0]; $l = [7, 8]; $l[1] = &$r; $r = 40; return $l; }
$k = f($argc); echo $k[0], $k[1], "\n";
"#,
        "740\n",
    );
}

/// The returned array owns the referenced object until its entry or the array is dropped.
#[test]
fn test_returned_reference_entry_owns_its_object() {
    assert_clean(
        r#"<?php
class D { function __construct(public $n) {} function __destruct() { echo "d", $this->n, "\n"; } }
function f($n) { $o = new D($n); $l = [0]; $l[0] = &$o; return $l; }
$k = f($argc); echo $k[0]->n, "\n"; $k[0] = null; echo "end\n"; $j = f(2); unset($j); echo "fin\n";
"#,
        "1\nd1\nend\nd2\nfin\n",
    );
}

/// A method result promoted by a string key has the same boxed frame slot, without references.
#[test]
fn test_method_returning_a_string_key_promoted_array_does_not_leak() {
    assert_clean(
        r#"<?php
class A { static function f() { $l = [1]; $l["k"] = "v"; return $l; } }
for ($i = 0; $i < 3; $i++) { $k = A::f(); } echo $k["k"], $k[0], "\n";
"#,
        "v1\n",
    );
}
