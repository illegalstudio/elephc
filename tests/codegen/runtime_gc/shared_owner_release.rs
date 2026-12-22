//! Purpose:
//! Regression tests for dropping one of several owners of a heap value without the
//! exception-preserving cleanup boundary.
//!
//! Called from:
//! - `cargo test --test codegen_tests_runtime` through the runtime GC module.
//!
//! Key details:
//! - Destructor order and thrown exceptions must match php exactly: only the last owner runs PHP.
//! - `$argc` keeps the loop bounds opaque to the AST folder.
//! - Every fixture runs with the EIR optimizer on and off and must leave a clean heap.

use crate::support::*;

/// Shared-owner, last-owner, throwing and cyclic releases, each in its own function.
const SHARED_OWNERS_SOURCE: &str = r#"<?php
class Loud {
    public function __construct(public string $tag) {}
    public function __destruct() { echo 'd', $this->tag, ';'; }
}
class Plain { public int $n = 1; }
class LoudPlain extends Plain { public function __destruct() { echo 'dsub;'; } }
class Holder { public function __construct(public Loud $inner) {} }
interface Named { public function name(): string; }
class NamedPlain implements Named { public function name(): string { return 'plain'; } }
class NamedLoud implements Named {
    public function name(): string { return 'loud'; }
    public function __destruct() { echo 'dnamed;'; }
}
class Bomb {
    public function __construct(public string $tag) {}
    public function __destruct() { throw new RuntimeException('boom ' . $this->tag); }
}
class Node { public ?Node $next = null; public function __destruct() { echo 'dnode;'; } }

/** Rebinds a local over objects the array still owns, then drops the array's owners. */
function rebindShared(int $n): void {
    $objs = [new Loud('a'), new Loud('b')];
    for ($i = 0; $i < $n * 6; $i++) { $o = $objs[$i % 2]; echo $o->tag; }
    echo '|';
    unset($objs[0]);
    echo '|';
    $o = $objs[1];
    unset($objs);
    echo '|';
}
/** A parent-typed local whose value may be a subclass with a destructor. */
function parentTyped(int $n): void {
    $list = [new Plain(), new LoudPlain()];
    foreach ([0, 1, 0, 1] as $i) { $p = $list[$i]; echo $p->n + $n; }
    echo '|';
    unset($list);
    echo '|';
    $p = null;
    echo '|';
}
/** A destructor reached only through a property of a destructor-free object. */
function propertyClass(int $n): void {
    $holders = [new Holder(new Loud('p' . $n))];
    $h = $holders[0];
    $h = $holders[0];
    unset($holders);
    echo '|';
    $h = null;
    echo '|';
}
/** Interface-typed locals over mixed destructor behaviour. */
function interfaceTyped(int $n): void {
    $all = [new NamedPlain(), new NamedLoud()];
    for ($i = 0; $i < 4 * $n; $i++) { $x = $all[$i % 2]; echo $x->name(), ','; }
    unset($all);
    echo '|';
}
/** Reassigning the only owner runs the destructor at that statement. */
function reassigned(int $n): void {
    for ($i = 0; $i < 3 * $n; $i++) { $o = new Loud((string) $i); echo 'b', $i, ';'; }
    $keep = $o;
    $o = null;
    echo '|';
    $keep = null;
    echo '|';
}
/** A destructor that throws when a last owner is rebound, and not before. */
function throwing(int $n): void {
    $all = [new Bomb('x' . $n)];
    try {
        $b = $all[0];
        $b = $all[0];
        unset($all);
        echo 'alive;';
        $b = null;
        echo 'unreached;';
    } catch (RuntimeException $e) {
        echo $e->getMessage(), ';';
    }
}
/** Holds a shared and a sole owner while another exception unwinds the frame. */
function unwinding(array $shared, int $n): void {
    $s = $shared[0];
    $own = new Bomb('own' . $n);
    throw new LogicException('body');
}
/** Prints one exception chain, newest first. */
function chain(?Throwable $t): void {
    if ($t === null) { return; }
    echo get_class($t), ':', $t->getMessage(), ';';
    chain($t->getPrevious());
}
/** Cycle members survive dropping one owner and are destroyed by the collector. */
function cycles(int $n): void {
    $a = new Node(); $b = new Node();
    $a->next = $b; $b->next = $a;
    for ($i = 0; $i < 2 * $n; $i++) { $c = $a; $c = $b; }
    unset($a, $b, $c);
    gc_collect_cycles();
    echo '|';
}
rebindShared($argc);
echo "\n";
parentTyped($argc);
echo "\n";
propertyClass($argc);
echo "\n";
interfaceTyped($argc);
echo "\n";
reassigned($argc);
echo "\n";
throwing($argc);
echo "\n";
$shared = [new Loud('s')];
try { unwinding($shared, $argc); }
catch (Exception $e) {
    chain($e);
}
echo "\n";
unset($shared, $e);
echo "\n";
cycles($argc);
echo "\n";
"#;

/// The exact output of `php` 8.5 for [`SHARED_OWNERS_SOURCE`] run without arguments.
const SHARED_OWNERS_OUTPUT: &str = concat!(
    "ababab|da;||db;\n",
    "2222||dsub;|\n",
    "|dp1;|\n",
    "plain,loud,plain,loud,|dnamed;\n",
    "b0;d0;b1;d1;b2;|d2;|\n",
    "alive;boom x1;\n",
    "RuntimeException:boom own1;LogicException:body;\n",
    "ds;\n",
    "dnode;dnode;|\n",
);

/// Checks destructor timing, destructor throws and leak freedom for one optimizer setting.
fn assert_shared_owner_behaviour() {
    let out = compile_and_run_with_heap_debug(SHARED_OWNERS_SOURCE);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, SHARED_OWNERS_OUTPUT, "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Shared and last owners keep php's destructor order with the EIR optimizer enabled.
#[test]
fn test_shared_owner_release_keeps_destructor_order() {
    assert_shared_owner_behaviour();
}

/// The same behaviour holds when the EIR optimizer is disabled.
#[test]
fn test_shared_owner_release_keeps_destructor_order_without_ir_opt() {
    without_ir_opt(assert_shared_owner_behaviour);
}

/// A rebound loop variable is the receiver while the method drops the only other reference.
const LOOP_RECEIVER_SOURCE: &str = r#"<?php
class Registry { public static ?Worker $keep = null; }
class Worker {
    public function __construct(public string $tag) {}
    public function leave(): string { Registry::$keep = null; echo 'left;'; return $this->tag; }
    public function boom(): void { throw new RuntimeException('boom ' . $this->tag); }
    public function __destruct() { echo 'd', $this->tag, ';'; }
}
/** The loop variable is the last owner once the method has dropped the registry reference. */
function drain(int $n): void {
    for ($i = 0; $i < 3 * $n; $i++) {
        $w = new Worker('w' . $i);
        Registry::$keep = $w;
        echo $w->leave(), ';';
    }
    echo '|';
}
/** A throw out of the method releases the receiver with the rest of the frame. */
function fail(int $n): void {
    for ($i = 0; $i < 2 * $n; $i++) {
        $w = new Worker('t' . $i);
        if ($i === 1) { $w->boom(); }
    }
}
drain($argc);
echo "\n";
try { fail($argc); } catch (RuntimeException $e) { echo $e->getMessage(), ';'; }
echo "\n";
"#;

/// A loop-variable receiver stays alive for its own call and dies at the next rebinding, as in php.
#[test]
fn test_loop_receiver_without_lease_keeps_destructor_order() {
    let check = || {
        let out = compile_and_run_with_heap_debug(LOOP_RECEIVER_SOURCE);
        assert!(out.success, "stdout={:?}
stderr={}", out.stdout, out.stderr);
        let expected = "left;w0;dw0;left;w1;dw1;left;w2;|dw2;
dt0;dt1;boom t1;
";
        assert_eq!(out.stdout, expected, "{}", out.stderr);
        assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    };
    check();
    without_ir_opt(check);
}
