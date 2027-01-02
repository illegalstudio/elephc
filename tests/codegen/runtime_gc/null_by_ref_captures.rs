//! Purpose:
//! Verifies that a closure sees what the enclosing scope stores into a by-reference capture that
//! held `null`, or another scalar type, when it was captured.
//!
//! Called from:
//! - The runtime GC codegen integration suite.
//!
//! Key details:
//! - Every program asserts a clean heap summary along with PHP's output.
//! - The closures here only read their capture; a closure that writes it was boxed already.

use crate::support::*;

/// Asserts the output of a program and that it releases every heap block.
fn assert_clean(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, expected, "wrong output for: {source}");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "leaked for: {source}\n{}",
        out.stderr
    );
}

/// A null capture reads the float, string or array stored after the closure was created.
#[test]
fn test_null_by_ref_capture_reads_a_later_store() {
    assert_clean(
        r#"<?php
$n = null; $g = function () use (&$n) { return $n; }; $n = 2.5; var_dump($g());
function text(int $c) { $s = null; $g = function () use (&$s) { return $s === null ? "unset" : "v" . $s; }; echo $g(); $s = "abc" . $c; echo $g(), "\n"; }
function rows() { $o = null; $g = function () use (&$o) { return $o; }; $o = [1, 2]; $o[] = 3; var_dump(count($g())); }
function steps() { $n = null; $g = function () use (&$n) { return $n ?? "none"; }; echo $g(); for ($i = 0; $i < 3; $i++) { $n = $i * 1.5; echo " ", $g(); } echo "\n"; }
text($argc); rows(); steps();
"#,
        "float(2.5)\nunsetvabc1\nint(3)\nnone 0 1.5 3\n",
    );
}

/// Nested, typed, callback and method closures share the same cell.
#[test]
fn test_null_by_ref_capture_in_other_closure_shapes() {
    assert_clean(
        r#"<?php
class K { public $cb; function m() { $v = null; $this->cb = function () use (&$v) { return $v; }; $v = 3; return $this->cb; } }
function typed() { $n = null; $g = function () use (&$n): ?float { return $n; }; $n = 2.5; var_dump($g()); }
function nested() { $n = null; $g = function () use (&$n) { return function () use (&$n) { return $n; }; }; $n = 2.5; var_dump($g()()); }
function mapped() { $n = null; $f = function ($x) use (&$n) { return $n; }; $n = 1.5; var_dump(array_map($f, [1])[0]); }
$k = (new K)->m(); var_dump($k()); typed(); nested(); mapped();
"#,
        "int(3)\nfloat(2.5)\nfloat(2.5)\nfloat(1.5)\n",
    );
}

/// A scalar capture takes a later store of another type instead of truncating it.
#[test]
fn test_scalar_by_ref_capture_reads_a_later_store_of_another_type() {
    assert_clean(
        r#"<?php
function widen() { $n = 1; $g = function () use (&$n) { return $n; }; $n = 2.5; var_dump($g(), $n); }
function grow() { $n = 1; $g = function () use (&$n) { return $n; }; $n += 0.5; var_dump($g()); $n++; var_dump($g()); }
function clear() { $s = "a"; $g = function () use (&$s) { return $s; }; $s = null; var_dump($g()); $s = "zz"; var_dump($g()); }
function flag() { $b = false; $g = function () use (&$b) { return $b; }; $b = 7; var_dump($g()); }
function same() { $n = 1; $g = function () use (&$n) { return $n; }; $n = 5; var_dump($g()); }
widen(); grow(); clear(); flag(); same();
"#,
        "float(2.5)\nfloat(2.5)\nfloat(1.5)\nfloat(2.5)\nNULL\nstring(2) \"zz\"\nint(7)\nint(5)\n",
    );
}

/// Closures that write a null capture still hand their array back to the enclosing scope.
#[test]
fn test_written_null_by_ref_capture_is_unchanged() {
    assert_clean(
        r#"<?php
function gather() { $out = null; (function () use (&$out) { $out[] = 1; $out[] = 2; })(); var_dump($out); }
function pair() { $s = null; $get = function () use (&$s) { return $s; }; $set = function ($v) use (&$s) { $s = $v; }; $set(4.5); var_dump($get()); $set(5.5); var_dump($get()); }
gather(); pair();
"#,
        "array(2) {\n  [0]=>\n  int(1)\n  [1]=>\n  int(2)\n}\nfloat(4.5)\nfloat(5.5)\n",
    );
}
