//! Purpose:
//! Regressions for issue #2434: a `mixed` local passed as a call argument keeps the value it
//! had when evaluated, even when a later argument of the same call overwrites that local.
//!
//! Called from:
//! - The codegen types integration tests.
//!
//! Key details:
//! - Covers positional and named arguments, parameters, static locals and string payloads.
//! - Runs with heap debug so the pinned box is neither freed early nor leaked.

use crate::support::{compile_and_run_with_heap_debug, ProgramOutput};

/// Checks execution, complete output and a clean heap.
fn assert_clean(output: ProgramOutput, expected: &str) {
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, expected, "{}", output.stderr);
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// Issue #2434 repro: a `mixed` parameter receives the object the local held, not the freed box.
#[test]
fn test_mixed_local_argument_survives_a_later_argument_overwrite() {
    assert_clean(
        compile_and_run_with_heap_debug(
            r#"<?php
final class Timer { public function __construct(public string $id) {} }
function f(mixed $a, int $n): void { echo $a instanceof Timer ? $a->id : var_export($a, true), "\n"; }
function take(Timer $t, int $n = 0): string { return $t->id; }
function getMixed(mixed $v): mixed { return $v; }
$t = getMixed(new Timer('t'));
echo take(t: $t, n: ($t = 7)), "\n";
$x = getMixed(new Timer('b'));
f($x, ($x = 7));
$y = getMixed(new Timer('c'));
f(a: $y, n: ($y = 7));
$s = getMixed("hello" . mt_rand(1, 1));
f($s, ($s = 7));
function g(mixed $m): void { f($m, ($m = 3)); }
g(new Timer('p'));
function h(): void { static $st = null; $st ??= getMixed(new Timer('s')); f($st, ($st = 5)); }
h();
$k = getMixed(new Timer('k'));
f($k, 1);
f($k, 2);
"#,
        ),
        "t\nb\nc\n'hello1'\np\ns\nk\nk\n",
    );
}

/// Builtin and method calls: a later write still reads the earlier value, and `mixed` locals
/// no later argument writes (the `var_export` helpers' pattern) stay borrowed without leaking.
#[test]
fn test_mixed_local_argument_pins_balance_builtin_and_method_calls() {
    assert_clean(
        compile_and_run_with_heap_debug(
            r#"<?php
final class Foo { public $a = 1; public $arr = [1, 2]; }
final class Sink { public function take(mixed $a, int $n): string { return gettype($a) . $n; } }
function getMixed(mixed $v): mixed { return $v; }
$sink = new Sink();
for ($i = 0; $i < 3; $i++) {
    $x = getMixed([1, [2]]);
    echo json_encode($x, ($x = 0)), "\n";
    $o = getMixed(new Foo());
    echo $sink->take($o, ($o = 7)), "\n";
    $p = getMixed(new Foo());
    echo strlen(var_export($p, true)), " ", $sink->take($p, $i), "\n";
}
"#,
        ),
        &"[1,[2]]\nobject7\n92 object0\n[1,[2]]\nobject7\n92 object1\n[1,[2]]\nobject7\n92 object2\n",
    );
}

/// A static spread is flattened into separate arguments, so its elements need the same pin.
#[test]
fn test_mixed_local_argument_pins_cover_static_spreads() {
    assert_clean(
        compile_and_run_with_heap_debug(
            r#"<?php
final class Timer { public function __construct(public string $id) {} }
function f(mixed $a, int $n): void { echo $a instanceof Timer ? $a->id : gettype($a), $n, "\n"; }
function run(mixed $x): void { f(...[$x, ($x = 7)]); }
function named(mixed $x): void { f(...['a' => $x, 'n' => ($x = 8)]); }
function mixedForms(mixed $x): void { f($x, ...[($x = 9)]); }
run(new Timer('i'));
named(new Timer('n'));
mixedForms(new Timer('m'));
"#,
        ),
        "i7\nn8\nm9\n",
    );
}

/// Calls through a variable (function name, builtin name, closure, static method, class name)
/// pin the earlier argument exactly like the named call. `LongBox` takes six
/// arguments so that no builtin constructor matches: a shorter `new $class` call that writes
/// `$x` in its arguments still passes the wrong value, which is a separate bug.
#[test]
fn test_mixed_local_argument_pins_cover_callable_variables() {
    assert_clean(
        compile_and_run_with_heap_debug(
            r#"<?php
final class Timer { public function __construct(public string $id) {} }
final class Box {
    public static function show(mixed $a, int $n): void { echo $a->id, $n, "\n"; }
}
final class LongBox {
    public string $id;
    public function __construct(mixed $a, int $n, int $c, int $d, int $e, int $f) { $this->id = $a->id . $n; }
}
function f(mixed $a, int $n): void { echo $a instanceof Timer ? $a->id : gettype($a), $n, "\n"; }
function named(mixed $x): void { $cb = 'f'; $cb($x, ($x = 1)); }
function spread(mixed $x): void { $cb = 'f'; $cb(...[$x, ($x = 2)]); }
function closure(mixed $x): void { $cb = function (mixed $a, int $n): void { echo $a->id, $n, "\n"; }; $cb($x, ($x = 3)); }
function method(mixed $x): void { $cb = 'Box::show'; $cb($x, ($x = 4)); }
function builtin(mixed $x): void { $cb = 'json_encode'; echo $cb($x, ($x = 0)), "\n"; }
function construct(string $class, mixed $x): void { echo (new $class($x, ($x = 5), 1, 2, 3, 4))->id, "\n"; }
named(new Timer('f'));
spread(new Timer('s'));
closure(new Timer('c'));
method(new Timer('m'));
builtin([1, [2]]);
construct('LongBox', new Timer('n'));
"#,
        ),
        "f1\ns2\nc3\nm4\n[1,[2]]\nn5\n",
    );
}
