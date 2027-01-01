//! Purpose:
//! End-to-end tests for PHP `__destruct`: the compiler invokes a class's
//! destructor when an object's refcount reaches zero, before its storage is
//! released, across scope exit, overwrite, `unset`, program end, inheritance,
//! container release, and the self-reference re-entrancy guard.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Destructors run inside the object-free path, so these fixtures assert the
//!   exact interleaving of destructor output with surrounding `echo`s. Ordering
//!   among siblings released together reflects the codegen cleanup order and is
//!   asserted as produced.

use crate::support::*;

/// Objects that only a reference cycle keeps alive are destructed at program end, after
/// the acyclic ones, as PHP's shutdown destructs every object still alive.
#[test]
fn test_destruct_cycle_at_program_end() {
    let out = compile_and_run(
        r#"<?php
final class Node {
    public ?Node $next = null;
    public function __construct(private string $name) {}
    public function __destruct() { echo "destruct ", $this->name, "\n"; }
}
$a = new Node('a');
$b = new Node('b');
$a->next = $b;
$b->next = $a;
$c = new Node('c');
echo "end of script\n";
"#,
    );
    assert_eq!(out, "end of script\ndestruct c\ndestruct a\ndestruct b\n");
}

/// A destructor fires at function scope exit, before control returns to the
/// caller's following statement.
#[test]
fn test_destruct_on_scope_exit() {
    let out = compile_and_run(
        r#"<?php
class Logger {
    public function __destruct() {
        echo "destroyed\n";
    }
}
function run() {
    $x = new Logger();
    echo "inside\n";
}
run();
echo "after\n";
"#,
    );
    assert_eq!(out, "inside\ndestroyed\nafter\n");
}

/// A top-level object's destructor runs at program end, after main's body.
#[test]
fn test_destruct_at_program_end() {
    let out = compile_and_run(
        r#"<?php
class Logger {
    public function __destruct() { echo "bye\n"; }
}
$x = new Logger();
echo "main\n";
"#,
    );
    assert_eq!(out, "main\nbye\n");
}

/// `exit()` unwinds active function and main owners before terminating the process.
#[test]
fn test_exit_unwinds_all_active_destructor_owners() {
    let out = compile_and_run(
        r#"<?php
final class Marker {
    public function __construct(private string $name) {}
    public function __destruct() { echo $this->name, "|"; }
}
$main = new Marker("main");
function stop_now(): void {
    $local = new Marker("local");
    exit(0);
}
stop_now();
"#,
    );
    assert_eq!(out, "local|main|");
}

/// Static aggregate retirement pins the old graph while a destructor reads and replaces its root.
#[test]
fn test_static_array_destructor_replaces_same_root_at_shutdown() {
    let out = compile_and_run(
        r#"<?php
final class StaticArrayOwner {
    public static array $items = [];
    public function __construct(private string $name) {}
    public function __destruct() {
        echo $this->name, ":", count(self::$items), "|";
        if ($this->name === "first") {
            self::$items = [new self("second")];
        }
    }
}
StaticArrayOwner::$items = [new StaticArrayOwner("first")];
"#,
    );
    assert_eq!(out, "first:1|second:1|");
}

/// Associative static storage exposes the same graph-wide replacement guarantee as packed arrays.
#[test]
fn test_static_hash_destructor_replaces_same_root_at_shutdown() {
    let out = compile_and_run(
        r#"<?php
final class StaticHashOwner {
    public static array $items = [];
    public function __construct(private string $name) {}
    public function __destruct() {
        echo $this->name, ":", count(self::$items), "|";
        if ($this->name === "first") {
            self::$items = ["owner" => new self("second")];
        }
    }
}
StaticHashOwner::$items = ["owner" => new StaticHashOwner("first")];
"#,
    );
    assert_eq!(out, "first:1|second:1|");
}

/// Boxed static retirement keeps nested object callbacks valid across same-root replacement.
#[test]
fn test_static_mixed_destructor_replaces_same_root_at_shutdown() {
    let out = compile_and_run(
        r#"<?php
final class StaticMixedOwner {
    public static mixed $value = null;
    public function __construct(private string $name) {}
    public function __destruct() {
        echo $this->name, ":", self::$value === null ? "null" : "set", "|";
        if ($this->name === "first") {
            self::$value = new self("second");
        }
    }
}
StaticMixedOwner::$value = new StaticMixedOwner("first");
"#,
    );
    assert_eq!(out, "first:set|second:set|");
}

/// The object a narrowed receiver's call returns is destructed like any other: a method the
/// receiver's static interface does not declare dispatches through a boxed `Mixed` result,
/// and that box owns the returned object, whether the result is chained, bound or discarded.
#[test]
fn test_destruct_result_of_narrowed_receiver_call() {
    let out = compile_and_run(
        r#"<?php
interface Response {}
final class Doc implements Response {
    public function __construct(private string $name) {}
    public function __destruct() { echo "destruct ", $this->name, "\n"; }
    public function with(string $step): self { return new self($this->name . '+' . $step); }
    public function name(): string { return $this->name; }
}
function chained(Response $response): string {
    if ($response instanceof Doc) { return $response->with('chained')->name(); }
    return '';
}
function bound(Response $response): string {
    if ($response instanceof Doc) { $next = $response->with('bound'); return $next->name(); }
    return '';
}
function discarded(Response $response): void {
    if ($response instanceof Doc) { $response->with('discarded'); }
    echo "after discard\n";
}
echo chained(new Doc('a')), "\n";
echo bound(new Doc('b')), "\n";
discarded(new Doc('c'));
echo "end\n";
"#,
    );
    // `bound` releases its locals as codegen orders them; PHP destroys `$response` before `$next`.
    assert_eq!(
        out,
        "destruct a+chained\ndestruct a\na+chained\ndestruct b+bound\ndestruct b\nb+bound\n\
         destruct c+discarded\nafter discard\ndestruct c\nend\n"
    );
}

/// `unset($x)` releasing the last reference runs the destructor immediately.
#[test]
fn test_destruct_on_unset() {
    let out = compile_and_run(
        r#"<?php
class Logger {
    public function __destruct() { echo "gone\n"; }
}
$x = new Logger();
echo "a\n";
unset($x);
echo "b\n";
"#,
    );
    assert_eq!(out, "a\ngone\nb\n");
}

/// Overwriting a variable releases the previous object (running its destructor),
/// and the destructor can read `$this`'s properties.
#[test]
fn test_destruct_on_overwrite_reads_this() {
    let out = compile_and_run(
        r#"<?php
class Logger {
    private string $tag;
    public function __construct(string $t) { $this->tag = $t; }
    public function __destruct() { echo "drop:" . $this->tag . "\n"; }
}
$x = new Logger("first");
$x = new Logger("second");
echo "end\n";
"#,
    );
    assert_eq!(out, "drop:first\nend\ndrop:second\n");
}

/// A subclass with no destructor inherits its parent's `__destruct`, dispatched
/// to the implementing ancestor's method.
#[test]
fn test_destruct_inherited_from_parent() {
    let out = compile_and_run(
        r#"<?php
class Base {
    public function __destruct() { echo "base-dtor\n"; }
}
class Derived extends Base {
}
function run() { $d = new Derived(); }
run();
echo "done\n";
"#,
    );
    assert_eq!(out, "base-dtor\ndone\n");
}

/// An overriding subclass destructor runs instead of the parent's.
#[test]
fn test_destruct_override() {
    let out = compile_and_run(
        r#"<?php
class Base {
    public function __destruct() { echo "base\n"; }
}
class Derived extends Base {
    public function __destruct() { echo "derived\n"; }
}
function run() { $d = new Derived(); }
run();
echo "end\n";
"#,
    );
    assert_eq!(out, "derived\nend\n");
}

/// Objects held in an array are destructed when the array is released.
#[test]
fn test_destruct_objects_in_array() {
    let out = compile_and_run(
        r#"<?php
class Item {
    public function __destruct() { echo "free "; }
}
function run() {
    $arr = [new Item(), new Item()];
    echo "built ";
}
run();
echo "done";
"#,
    );
    assert_eq!(out, "built free free done");
}

/// A class without `__destruct` is unaffected (no spurious calls, no crash), even
/// alongside a class that defines one.
#[test]
fn test_no_destruct_is_noop() {
    let out = compile_and_run(
        r#"<?php
class Plain {
    public int $v;
    public function __construct() { $this->v = 7; }
}
class Loud {
    public function __destruct() { echo "loud "; }
}
function run() {
    $p = new Plain();
    $l = new Loud();
    echo $p->v . " ";
}
run();
echo "end";
"#,
    );
    assert_eq!(out, "7 loud end");
}

/// The re-entrancy guard: a destructor that takes a local copy of `$this` (a
/// balanced incref then scope-exit decref) must not re-enter the free path or
/// double-run. The destructor runs exactly once.
#[test]
fn test_destruct_self_reference_guard() {
    let out = compile_and_run(
        r#"<?php
class Tricky {
    public function __destruct() {
        $tmp = $this;
        echo "x";
    }
}
function run() { $t = new Tricky(); }
run();
echo "|ok";
"#,
    );
    assert_eq!(out, "x|ok");
}

/// A destructor that releases a heap-backed property (a string) before the
/// object's own storage is freed runs cleanly.
#[test]
fn test_destruct_with_heap_property() {
    let out = compile_and_run(
        r#"<?php
class Holder {
    private array $items;
    public function __construct() { $this->items = ["a", "b", "c"]; }
    public function __destruct() { echo "count:" . count($this->items); }
}
function run() { $h = new Holder(); }
run();
echo "|fin";
"#,
    );
    assert_eq!(out, "count:3|fin");
}

/// A method only the narrowed class declares (`if ($r instanceof Doc) { $r->take($x) }`)
/// dispatches on the runtime class, as for a `mixed` receiver, and its arguments are released
/// after the call. They were handed over without the caller's release, so an object passed
/// straight in (a `new` expression, a property read) was never destructed: in a `--web`
/// handler a page's blocks and the connection they held outlived every request.
#[test]
fn test_narrowed_receiver_call_releases_its_arguments() {
    let out = compile_and_run(
        r#"<?php
final class Conn { public function __construct(public int $n) {} public function __destruct() { echo "close {$this->n}\n"; } }
interface Response { public function done(): string; }
final class Doc implements Response {
    public function take(Conn $c): self { return new self(); }
    public function done(): string { return "doc"; }
}
final class Handler {
    public function __construct(private Conn $conn) {}
    public function handle(Response $r, int $n): string {
        if ($r instanceof Doc) {
            return $r->take($this->conn)->done() . " " . $r->take(new Conn($n + 10))->done();
        }
        return $r->done();
    }
    public function direct(Response $r, int $n): string {
        if ($r instanceof Doc) {
            return $r->take(new Conn($n + 20))->done();
        }
        return $r->done();
    }
}
function request(int $n): void {
    $h = new Handler(new Conn($n));
    echo $h->handle(new Doc(), $n), "\n";
    echo $h->direct(new Doc(), $n), "\n";
}
request(1);
request(2);
echo "end\n";
"#,
    );
    assert_eq!(
        out,
        "close 11\ndoc doc\nclose 21\ndoc\nclose 1\nclose 12\ndoc doc\nclose 22\ndoc\nclose 2\nend\n"
    );
}

/// An explicit `__destruct()` call returns the method's result, including a string moved out
/// of a local the destructor's cleanup walker would otherwise free, and the runtime's own
/// destructor call releases that result. Expected output is PHP 8.5's.
#[test]
fn test_explicit_destruct_call_returns_its_result() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class X { function __destruct() { echo "X|"; } }
class I { function __destruct() { echo "I|"; return 42; } }
class F { function __destruct() { return 2.5; } }
class S { function __destruct() { $s = str_repeat("ab", 3); return $s; } }
class A { function __destruct() { $x = new X(); $a = [1, 2]; return $a; } }
class B { function __destruct() { $s = str_repeat("cd", 2); if (count([1]) > 0) { return $s; } return "no"; } }
for ($i = 0; $i < 2; $i++) {
    $i1 = new I(); var_dump($i1->__destruct()); unset($i1);
    $f1 = new F(); var_dump($f1->__destruct()); unset($f1);
    $s1 = new S(); var_dump($s1->__destruct()); unset($s1);
    $a1 = new A(); var_dump($a1->__destruct()); unset($a1);
    $b1 = new B(); var_dump($b1->__destruct()); unset($b1);
}
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    let round = concat!(
        "I|int(42)\nI|float(2.5)\nstring(6) \"ababab\"\n",
        "X|array(2) {\n  [0]=>\n  int(1)\n  [1]=>\n  int(2)\n}\n",
        "X|string(4) \"cdcd\"\n",
    );
    assert_eq!(out.stdout, round.repeat(2), "stderr={}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A destructor returning a closure hands the explicit caller a usable callable, and the
/// runtime's own destructor call releases the callable descriptor.
#[test]
fn test_explicit_destruct_call_returns_a_closure() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class C { public $n = 3; function __destruct() { $x = $this->n; return fn($y) => $x + $y; } }
class D { function __destruct() { $s = str_repeat("z", 2); return function () use ($s) { return $s . "!"; }; } }
for ($i = 0; $i < 2; $i++) {
    $c = new C(); $f = $c->__destruct(); echo $f(4), "\n"; unset($f); unset($c);
    $d = new D(); $g = $d->__destruct(); echo $g(), "\n"; unset($g); unset($d);
    $c2 = new C(); unset($c2);
    $d2 = new D(); unset($d2);
}
echo "end\n";
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "7\nzz!\n7\nzz!\nend\n", "stderr={}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `function &__destruct()` returns float, string, mixed and tagged `int|float` values by
/// reference to an explicit caller, and the runtime's own destructor call releases the
/// returned reference cell. Expected output is PHP 8.5's.
#[test]
fn test_by_ref_destruct_returns_its_result() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class F { function &__destruct() { $f = 2.5; return $f; } }
class S { function &__destruct() { $s = str_repeat("ab", 3); return $s; } }
class M { public $k = 1; function &__destruct() { $m = $this->k > 0 ? "m" . str_repeat("x", 2) : 7; return $m; } }
class N { public $k = 0; function &__destruct() { $m = $this->k > 0 ? "m" : 7; return $m; } }
class T { public $k = 1; function &__destruct() { $t = $this->k > 0 ? 1.5 : 7; return $t; } }
for ($i = 0; $i < 2; $i++) {
    $f = new F(); var_dump($f->__destruct()); unset($f);
    $s = new S(); var_dump($s->__destruct()); unset($s);
    $m = new M(); var_dump($m->__destruct()); unset($m);
    $n = new N(); var_dump($n->__destruct()); unset($n);
    $t = new T(); var_dump($t->__destruct()); unset($t);
    $t2 = new T(); unset($t2);
    $f2 = new F(); $r = &$f2->__destruct(); $r += 1; var_dump($r); unset($r); unset($f2);
}
echo "end\n";
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    let round = "float(2.5)\nstring(6) \"ababab\"\nstring(3) \"mxx\"\nint(7)\nfloat(1.5)\nfloat(3.5)\n";
    assert_eq!(out.stdout, format!("{}end\n", round.repeat(2)), "stderr={}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A local's destructor throwing while `__destruct()` returns discards the saved result
/// instead of leaking it, both for an explicit call and for the runtime's own destructor
/// call. Expected output is PHP 8.5's.
#[test]
fn test_destruct_result_released_when_local_cleanup_throws() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class T { function __destruct() { throw new Exception("t"); } }
class S { function __destruct() { $t = new T(); $s = str_repeat("ab", 3); return $s; } }
class A { function __destruct() { $t = new T(); $a = [str_repeat("c", 2)]; return $a; } }
for ($i = 0; $i < 2; $i++) {
    $s = new S();
    try { var_dump($s->__destruct()); } catch (Exception $e) { echo "explicit:", $e->getMessage(), "\n"; }
    try { unset($s); } catch (Exception $e) { echo "implicit:", $e->getMessage(), "\n"; }
    $a = new A();
    try { var_dump($a->__destruct()); } catch (Exception $e) { echo "explicit:", $e->getMessage(), "\n"; }
    try { unset($a); } catch (Exception $e) { echo "implicit:", $e->getMessage(), "\n"; }
}
echo "end\n";
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    let round = "explicit:t\nimplicit:t\n".repeat(2);
    assert_eq!(out.stdout, format!("{}end\n", round.repeat(2)), "stderr={}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A destructor that reads `func_num_args()` carries a hidden argument collector, yet its
/// owned result is still released when the runtime destroys the object, and an explicit
/// call still returns it. Expected output is PHP 8.5's.
#[test]
fn test_destruct_with_func_args_releases_its_result() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class S { function __destruct() { echo func_num_args(), "|"; $s = str_repeat("ab", 3); return $s; } }
class G { function __destruct() { echo count(func_get_args()), "|"; $a = [str_repeat("c", 2)]; return $a; } }
for ($i = 0; $i < 2; $i++) {
    $s = new S(); var_dump($s->__destruct()); unset($s);
    $g = new G(); var_dump($g->__destruct()); unset($g);
}
echo "\nend\n";
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    let round = "0|string(6) \"ababab\"\n0|0|array(1) {\n  [0]=>\n  string(2) \"cc\"\n}\n0|";
    assert_eq!(out.stdout, format!("{}\nend\n", round.repeat(2)), "stderr={}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Process exit runs callbacks, live owners and cycles inside the active output buffer (#2198).
#[test]
fn test_exit_shutdown_order_and_status() {
    for (exit, status, message) in [("exit", 0, ""), ("exit(3)", 3, ""), ("die('bye')", 0, "bye")] {
        let source = r#"<?php
class Node {
    public $peer;
    public function __construct(private string $name) {}
    public function __destruct() { echo $this->name; }
}
ob_start(fn($s) => strtoupper($s));
register_shutdown_function(function () { echo "callback"; });
$live = new Node("live");
$cycle = new Node("cycle");
$cycle->peer = $cycle;
unset($cycle);
echo "before";
EXIT_HERE;
"#.replace("EXIT_HERE", exit);
        let out = compile_and_run_capture_raw(&source);
        assert_eq!(out.status.code(), Some(status), "{exit}: {}", out.stderr);
        assert_eq!(out.stdout, format!("before{message}callbacklivecycle").to_uppercase(), "{exit}");
    }
}
