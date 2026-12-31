//! Purpose:
//! Heap-debug coverage for the write-back a by-reference variadic callee performs through the
//! caller's reference cell. `$items[n] = <value>` on a `&...$items` parameter does not go
//! through `__rt_array_set_mixed`: the element is an invoker ref-cell marker, so the array
//! setter detects the marker tag and transfers the fresh boxed Mixed handle straight into the
//! caller's cell. That hand-written transfer has to keep the same ownership discipline as the
//! runtime setter it bypasses.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - The cell is the caller variable's storage and OWNS the box it holds, so a write-back
//!   replaces a live value and must release it. Before issue #1062 was fixed the transfer was
//!   a bare store, orphaning the previous box and the payload it pinned on every call.
//! - Each fixture asserts a clean heap after the caller's local leaves scope. In particular,
//!   repeated write-backs must release every replaced box and its payload rather than leaking
//!   storage in proportion to the number of calls.
//! - The fixtures use a first-class callable rather than a direct call, and no loop. A direct
//!   call trips a pre-existing over-release of the invoker argument array under `--heap-debug`,
//!   and a by-reference variadic driven from a loop segfaults on `main` as well; both are
//!   separate defects, and asserting around them here would test them instead of this one.
//! - Every fixture assigns a CONCRETE-typed value, which is what reaches this write-back at
//!   all: a `Mixed` or union-typed right-hand side skips the marker path and calls
//!   `__rt_array_set_mixed`, which has no marker check and severs the alias outright. That is
//!   a separate, pre-existing defect, so covering it here would assert it rather than this.
//! - Expected stdout is real `LC_ALL=C php` 8.5 output for the same fixtures.

use crate::support::compile_and_run_with_heap_debug;

/// Asserts the program printed `expected` and left no heap allocations behind.
fn assert_heap_clean(out: crate::support::ProgramOutput, expected: &str) {
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, expected, "stderr: {}", out.stderr);
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// Four write-backs, each replacing a heap string, release both the old box and its payload.
#[test]
fn test_by_ref_variadic_writeback_releases_the_replaced_box() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function replace(&...$items): void { $items[0] = $items[0] . "x"; }
$c = replace(...);
$p = "a";
$c($p);
$c($p);
$c($p);
$c($p);
echo $p, "\n";
"#,
    );
    assert_heap_clean(out, "axxxx\n");
}

/// Three times as many writes also leave a clean heap, pinning repeated replacement rather
/// than only the first write.
#[test]
fn test_by_ref_variadic_writeback_does_not_grow_with_the_call_count() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function replace(&...$items): void { $items[0] = $items[0] . "x"; }
$c = replace(...);
$p = "a";
$c($p);
$c($p);
$c($p);
$c($p);
$c($p);
$c($p);
$c($p);
$c($p);
$c($p);
$c($p);
$c($p);
$c($p);
echo $p, "\n";
"#,
    );
    assert_heap_clean(out, "axxxxxxxxxxxx\n");
}

/// A write-back that RETYPES the caller's local -- the issue #1062 miscompile -- is still
/// balanced: the `int` the local held is not refcounted, so the cell's first occupant needs no
/// release, and the string that replaces it is released by the following write-back.
#[test]
fn test_by_ref_variadic_retyping_writeback_leaves_a_clean_heap() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function replace(&...$items): void { $items[0] = "position"; }
$c = replace(...);
$p = 1;
$c($p);
echo $p, "\n";
"#,
    );
    let out_stderr = out.stderr.clone();
    assert!(out.success, "program failed: {}", out_stderr);
    assert_eq!(out.stdout, "position\n", "stderr: {}", out_stderr);
    assert!(
        out_stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out_stderr
    );
}

/// A closure capturing a by-reference variadic BY REFERENCE sees the argument array and writes
/// through it, whether it runs inside the callee or is returned and run later (the shape of
/// `mysqli_stmt::bind_result()`), and when only one branch captures it. The variadic's raw
/// slot used to be widened in place as if it held a reference cell, so the closure read null.
/// Expected output is php 8.5's.
#[test]
fn test_by_ref_variadic_captured_by_reference_in_a_closure() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function bind(mixed &...$vars): Closure {
    return function (array $row) use (&$vars): void {
        $_n = count($vars);
        for ($_i = 0; $_i < $_n; $_i++) { $vars[$_i] = $row[$_i]; }
    };
}
function direct(mixed &...$vars): void {
    $c = function () use (&$vars): void { echo count($vars), ":"; $vars[0] = "w"; };
    $c();
}
function branch(bool $f, mixed &...$vars): void {
    if ($f) { $c = function () use (&$vars): void { $vars[0] = "b"; }; $c(); }
    echo count($vars), ":";
    $vars[1] = "z";
}
$x = 1; $y = 2;
direct($x, $y);
echo $x, "|";
$w = bind($x, $y);
$w([10, 20]);
echo $x, ",", $y, "|";
branch(true, $x, $y); echo $x, $y, "|";
branch(false, $x, $y); echo $x, $y, "\n";
"#,
    );
    assert_heap_clean(out, "2:w|10,20|2:bz|2:bz\n");
}

/// `foreach ($xs as &$x)` over a by-reference variadic binds `$x` to each caller's variable, as
/// a direct element write does, for functions and methods, keyed loops and retyping writes, and
/// the elements stay bound after the loop (issue #2511). The loop variable used to alias a
/// private copy of the marker, so the callers kept their old values. Expected output is php
/// 8.5's.
#[test]
fn test_by_ref_variadic_foreach_by_reference_writes_back() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function f(int &...$xs): void { foreach ($xs as &$x) { $x = 2; } }
$a = 5; $b = 6; f($a, $b); echo $a, " ", $b, "|";
class K { function foo(int|string &...$xs): void { foreach ($xs as &$x) { $x = 9; } } }
$d = 1; (new K)->foo($d); echo $d, "|";
function g(&...$xs): void {
    foreach ($xs as $k => &$x) { $x = "k$k"; }
    unset($x);
    $xs[1] = $xs[1] . "!";
    $y = &$xs[0];
    $y = $y . "?";
}
$p = 1; $q = "z"; g($p, $q); echo $p, " ", $q, "|";
for ($i = 0; $i < 3; $i++) { $m = $i; f($m); echo $m; }
echo "\n";
"#,
    );
    assert_heap_clean(out, "2 2|9|k0? k1!|222\n");
}
