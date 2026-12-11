//! Purpose:
//! Regression tests for releasing and collecting deeply nested values. Dropping the last owner
//! of a 20k-level array, hash, or object chain used to overflow the native stack in the deep-free
//! helpers, and building a 100k-node list overflowed it in the cycle collector's marking pass.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every fixture nests far beyond the old limits (about 15k levels for a release, about 60k
//!   nodes for a collection on an 8 MiB stack), so a regression is a crash, not a wrong value.
//! - Expected stdout is real `php` 8.5 output for the same fixtures at a depth php itself can
//!   release (php overflows its own stack near 87k levels, php-src GH-15869).
//! - Destructor order is asserted, not just completion: a chain released from its head must
//!   still run its destructors head to tail, as php does.
//! - The heap-debug fixture proves a parked container gets its refcount field back and is freed
//!   exactly once.

use crate::support::{
    compile_and_run_capture_with_heap_size, compile_and_run_with_heap_debug, ProgramOutput,
};

/// Heap large enough to hold a few hundred thousand nested containers at once.
const DEEP_HEAP_BYTES: usize = 512 * 1024 * 1024;

/// Compiles and runs `source` with the deep-structure heap and returns its stdout,
/// failing with the program's stderr and exit status when it did not succeed.
fn run_deep(source: &str) -> String {
    let out = compile_and_run_capture_with_heap_size(source, DEEP_HEAP_BYTES);
    assert!(out.success, "status: {:?}\nstderr: {}", out.status, out.stderr);
    out.stdout
}

/// Asserts the program printed `expected` and left a clean heap under heap debug.
fn assert_clean(out: ProgramOutput, expected: &str) {
    assert_eq!(out.stdout, expected, "stderr: {}", out.stderr);
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected clean heap, got: {}",
        out.stderr
    );
}

/// Verifies that dropping a 200k-level indexed array and a 200k-level hash returns
/// instead of overflowing the native stack.
#[test]
fn test_deeply_nested_arrays_and_hashes_are_released() {
    let out = run_deep(
        r#"<?php
$depth = $argc > 5 ? 1 : 200000;
$a = [];
for ($i = 0; $i < $depth; $i++) { $a = [$a]; }
$a = null;
echo "arrays freed\n";
$h = [];
for ($i = 0; $i < $depth; $i++) { $h = ['k' => $h]; }
$h = null;
echo "hashes freed\n";
"#,
    );
    assert_eq!(out, "arrays freed\nhashes freed\n");
}

/// Verifies that a 200k-node linked list released from its head runs every destructor,
/// in php's head-to-tail order.
#[test]
fn test_long_object_chain_runs_destructors_in_order() {
    let out = run_deep(
        r#"<?php
class Node
{
    public static int $destroyed = 0;
    public static int $last = PHP_INT_MAX;
    public static bool $ordered = true;
    public $next = null;
    public function __construct(public int $id) {}
    public function __destruct()
    {
        self::$destroyed++;
        if ($this->id >= self::$last) {
            self::$ordered = false;
        }
        self::$last = $this->id;
    }
}
$depth = $argc > 5 ? 1 : 200000;
$head = null;
for ($i = 0; $i < $depth; $i++) { $n = new Node($i); $n->next = $head; $head = $n; }
unset($n);
$head = null;
echo "destroyed=", Node::$destroyed === $depth ? "all" : Node::$destroyed;
echo " ordered=", Node::$ordered ? "yes" : "no", "\n";
"#,
    );
    assert_eq!(out, "destroyed=all ordered=yes\n");
}

/// Verifies mixed nesting (object, array, object, ...) and two independent deep branches
/// under one parent, the shapes a tail-only fix would still overflow on.
#[test]
fn test_mixed_nesting_and_sibling_branches_are_released() {
    let out = run_deep(
        r#"<?php
class Ring { public $next = null; }
$depth = $argc > 5 ? 1 : 150000;
$m = null;
for ($i = 0; $i < $depth; $i++) { $o = new Ring(); $o->next = [$m]; $m = $o; }
unset($o);
$m = null;
echo "mixed freed\n";
$x = []; $y = [];
for ($i = 0; $i < $depth; $i++) { $x = [$x]; $y = [$y, $i]; }
$z = [$x, $y];
unset($x, $y);
$z = null;
echo "branches freed\n";
"#,
    );
    assert_eq!(out, "mixed freed\nbranches freed\n");
}

/// Verifies that an exception thrown by a destructor far down a released chain still
/// reaches the caller's `catch`, after the rest of the chain has been released.
#[test]
fn test_destructor_exception_deep_in_a_chain_is_catchable() {
    let out = run_deep(
        r#"<?php
class Thrower
{
    public static int $destroyed = 0;
    public $next = null;
    public function __construct(public int $id, public int $bad) {}
    public function __destruct()
    {
        self::$destroyed++;
        if ($this->id === $this->bad) {
            throw new RuntimeException("boom at " . $this->id);
        }
    }
}
$depth = $argc > 5 ? 1 : 150000;
$t = null;
for ($i = 0; $i < $depth; $i++) { $n = new Thrower($i, 3); $n->next = $t; $t = $n; }
unset($n);
try {
    $t = null;
    echo "no exception\n";
} catch (RuntimeException $e) {
    echo "caught ", $e->getMessage(), "\n";
}
echo "destroyed=", Thrower::$destroyed === $depth ? "all" : Thrower::$destroyed, "\n";
"#,
    );
    assert_eq!(out, "caught boom at 3\ndestroyed=all\n");
}

/// Verifies the cycle collector on long structures: a 150k-node ring is collected and a
/// 150k-node live list is marked reachable and survives, without recursing per node.
///
/// Collection is observed through the ring's destructors, not through the return value of
/// `gc_collect_cycles()`: an automatic collection at the `unset` safe point may reclaim the
/// ring first, and the explicit call then legitimately reports fewer nodes.
#[test]
fn test_cycle_collection_handles_long_rings_and_lists() {
    let out = run_deep(
        r#"<?php
class Ring
{
    public static int $destroyed = 0;
    public $next = null;
    public function __destruct() { self::$destroyed++; }
}
class Link { public $next = null; }
$depth = $argc > 5 ? 1 : 150000;
$first = new Ring(); $cur = $first;
for ($i = 1; $i < $depth; $i++) { $nx = new Ring(); $cur->next = $nx; $cur = $nx; }
$cur->next = $first;
$live = null;
for ($i = 0; $i < $depth; $i++) { $ln = new Link(); $ln->next = $live; $live = $ln; }
unset($first, $cur, $nx, $ln);
gc_collect_cycles();
echo "collected=", Ring::$destroyed === $depth ? "all" : Ring::$destroyed, "\n";
$len = 0;
for ($p = $live; $p !== null; $p = $p->next) { $len++; }
echo "live=", $len === $depth ? "intact" : $len, "\n";
$live = null;
echo "done\n";
"#,
    );
    assert_eq!(out, "collected=all\nlive=intact\ndone\n");
}

/// Verifies the marking worklist is released after a collection and grown again by the next one.
///
/// Each pass over a long rooted list needs the worklist; the collector frees it at the end of
/// the pass (a hosted extension would otherwise leak the block when its state image is
/// discarded), so the second and third passes must allocate it afresh and still mark the whole
/// list.
#[test]
fn test_mark_worklist_is_reallocated_after_each_collection() {
    let out = run_deep(
        r#"<?php
class Link { public $next = null; }
$depth = $argc > 5 ? 1 : 60000;
$live = null;
for ($i = 0; $i < $depth; $i++) { $ln = new Link(); $ln->next = $live; $live = $ln; }
unset($ln);
for ($pass = 1; $pass <= 3; $pass++) {
    gc_collect_cycles();
    $len = 0;
    for ($p = $live; $p !== null; $p = $p->next) { $len++; }
    echo "pass", $pass, "=", $len === $depth ? "intact" : $len, "\n";
}
$live = null;
echo "done\n";
"#,
    );
    assert_eq!(out, "pass1=intact\npass2=intact\npass3=intact\ndone\n");
}

/// Verifies under heap debug that containers which were parked and drained are freed
/// exactly once: no leak, no double free, no stale refcount.
///
/// Heap debug validates the whole heap on every operation, so the fixture cannot nest
/// deep enough to exhaust an OS stack in reasonable time. It releases inside a Fiber
/// instead: on a 256 KiB coroutine stack containers are parked after a few hundred
/// levels, and 1500 levels overflowed that stack before parking existed.
#[test]
fn test_parked_containers_leave_a_clean_heap() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Cell { public $next = null; public array $data = []; }
$fiber = new Fiber(function (): string {
    $depth = 1500;
    $a = [];
    for ($i = 0; $i < $depth; $i++) { $a = [$a, "s" . $i]; }
    $a = null;
    $c = null;
    for ($i = 0; $i < $depth; $i++) { $n = new Cell(); $n->data = ["k" => $i]; $n->next = $c; $c = $n; }
    unset($n);
    $c = null;
    return "ok";
});
$fiber->start();
echo $fiber->getReturn();
"#,
    );
    assert_clean(out, "ok");
}

/// Verifies the same release inside a Fiber, whose 256 KiB stack leaves far less room
/// than the OS thread stack before containers have to be parked.
#[test]
fn test_deep_release_inside_a_fiber() {
    let out = run_deep(
        r#"<?php
$fiber = new Fiber(function (): string {
    $depth = 100000;
    $a = [];
    for ($i = 0; $i < $depth; $i++) { $a = [$a]; }
    $a = null;
    return "fiber freed";
});
$fiber->start();
echo $fiber->getReturn(), "\n";
"#,
    );
    assert_eq!(out, "fiber freed\n");
}
