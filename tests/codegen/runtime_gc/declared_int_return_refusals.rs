//! Purpose:
//! Heap-debug coverage for the value a refused declared `int` return releases, and for the
//! eval class-name copy every refused scalar return names an eval-declared object with.
//!
//! Called from:
//! - The runtime GC codegen integration suite.
//!
//! Key details:
//! - Every expected value is verbatim `php` 8.5 stdout. A refusal raises the `TypeError`
//!   first; the unwinder then releases the returned temporary before the `catch` runs.

use crate::support::*;

/// A refused declared `int` return releases the owned temporary being returned
/// (`return mk();`) while its `TypeError` unwinds, so the value's destructor runs before the
/// `catch` and the TypeError names an object by its class, as in PHP. Functions, methods,
/// static methods, closures and arrow functions share the boundary; it used to leak every
/// refused array, object, string and closure.
#[test]
fn test_refused_int_return_releases_the_returned_temporary() {
    let output = compile_and_run_with_heap_debug(
        r#"<?php
class D { public function __construct(public string $n) {} public function __destruct() { echo "dtor ", $this->n, "\n"; } }
function mk(int $i): mixed {
    return match ($i % 4) { 0 => [str_repeat("x", 100), new D("a$i")], 1 => new D("o$i"), 2 => str_repeat("s", 40 + $i), default => function () use ($i) { return new D("c$i"); } };
}
function gi(int $i): int { return mk($i); }
class C {
    public function m(int $i): int { return mk($i); }
    public static function sm(int $i): int { return mk($i); }
}
$c = function (int $i): int { return mk($i); };
$a = fn (int $i): int => mk($i);
for ($i = 0; $i < 4; $i++) {
    try { gi($i); } catch (TypeError $e) { echo "caught ", $e->getMessage(), "\n"; }
    try { (new C())->m($i); } catch (TypeError $e) { echo "caught ", $e->getMessage(), "\n"; }
    try { C::sm($i); } catch (TypeError $e) { echo "caught ", $e->getMessage(), "\n"; }
    try { $c($i); } catch (TypeError $e) { echo "caught ", str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
    try { $a($i); } catch (TypeError $e) { echo "caught ", str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
}
function num(int $i): mixed { return str_repeat("4", $i) . "2"; }
function gok(int $i): int { return num($i); }
var_dump(gok(1), gok(2));
"#,
    );
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, "dtor a0\ncaught gi(): Return value must be of type int, array returned\ndtor a0\ncaught C::m(): Return value must be of type int, array returned\ndtor a0\ncaught C::sm(): Return value must be of type int, array returned\ndtor a0\ncaught {closure:F:11}(): Return value must be of type int, array returned\ndtor a0\ncaught {closure:F:12}(): Return value must be of type int, array returned\ndtor o1\ncaught gi(): Return value must be of type int, D returned\ndtor o1\ncaught C::m(): Return value must be of type int, D returned\ndtor o1\ncaught C::sm(): Return value must be of type int, D returned\ndtor o1\ncaught {closure:F:11}(): Return value must be of type int, D returned\ndtor o1\ncaught {closure:F:12}(): Return value must be of type int, D returned\ncaught gi(): Return value must be of type int, string returned\ncaught C::m(): Return value must be of type int, string returned\ncaught C::sm(): Return value must be of type int, string returned\ncaught {closure:F:11}(): Return value must be of type int, string returned\ncaught {closure:F:12}(): Return value must be of type int, string returned\ncaught gi(): Return value must be of type int, Closure returned\ncaught C::m(): Return value must be of type int, Closure returned\ncaught C::sm(): Return value must be of type int, Closure returned\ncaught {closure:F:11}(): Return value must be of type int, Closure returned\ncaught {closure:F:12}(): Return value must be of type int, Closure returned\nint(42)\nint(442)\n");
    assert!(output.stderr.contains("leak summary: clean"), "{}", output.stderr);
}

/// A refused declared `int` return whose value's destructor throws: the `TypeError` is thrown
/// first and the value released while it unwinds, so the destructor's exception carries the
/// `TypeError` as its previous one, and reaches the returning function's own `catch`.
#[test]
fn test_refused_int_return_with_throwing_destructor_chains_the_type_error() {
    let output = compile_and_run_with_heap_debug(
        r#"<?php
class D { public function __destruct() { throw new LogicException("d"); } }
function mk(): mixed { return new D(); }
function gi(): int { return mk(); }
try { gi(); echo "no throw\n"; } catch (LogicException $e) {
    $p = $e->getPrevious();
    echo get_class($e), ":", $e->getMessage(), " previous ", get_class($p), ": ", $p->getMessage(), "\n";
}
try { gi(); echo "no throw\n"; } catch (LogicException $e) { echo "logic ", $e->getMessage(), "\n"; }
function gl(): int {
    $w = null;
    try { return mk(); } catch (LogicException $e) { $w = "caught " . $e->getMessage(); }
    echo strlen($w), " ", $w, "\n";
    return 7;
}
var_dump(gl());
function gt(): int {
    try { return mk(); } catch (TypeError $e) { echo "TypeError ", get_class($e->getPrevious() ?? $e), "\n"; }
    return 2;
}
try { var_dump(gt()); } catch (LogicException $e) { echo "outer ", $e->getMessage(), " prev=", get_class($e->getPrevious()), "\n"; }
echo "end\n";
"#,
    );
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, "LogicException:d previous TypeError: gi(): Return value must be of type int, D returned\nlogic d\n8 caught d\nint(7)\nouter d prev=TypeError\nend\n");
    assert!(output.stderr.contains("leak summary: clean"), "{}", output.stderr);
}

/// A declared `int` return refuses checked arithmetic that overflowed past the int range: the
/// refusal releases the float's heap box (it has no destructor), while a frame-local numeric
/// cell and the checked-int sink keep their allocation-free accepting path.
#[test]
fn test_refused_int_return_of_overflowed_arithmetic_releases_its_box() {
    let output = compile_and_run_with_heap_debug(
        r#"<?php
function mk(int $i): mixed { return $i; }
function a(int $i): int { return mk($i) * 4; }
function b(int $i, mixed $m): int { $x = $m + 1; return $x * 3; }
function c(int $i): int { return $i * 2 + 1; }
$fs = ['a', 'c'];
for ($r = 0; $r < 3; $r++) {
    foreach ($fs as $f) { try { var_dump($f(PHP_INT_MAX)); } catch (TypeError $e) { echo $e->getMessage(), "\n"; } }
    try { var_dump(b(1, PHP_INT_MAX)); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { var_dump(a(3), c(4), b(1, 2)); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
"#,
    );
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, "a(): Return value must be of type int, float returned\nc(): Return value must be of type int, float returned\nb(): Return value must be of type int, float returned\nint(12)\nint(9)\nint(9)\na(): Return value must be of type int, float returned\nc(): Return value must be of type int, float returned\nb(): Return value must be of type int, float returned\nint(12)\nint(9)\nint(9)\na(): Return value must be of type int, float returned\nc(): Return value must be of type int, float returned\nb(): Return value must be of type int, float returned\nint(12)\nint(9)\nint(9)\n");
    assert!(output.stderr.contains("leak summary: clean"), "{}", output.stderr);
}

/// A refused scalar return names an eval-declared object by a class-name copy the eval bridge
/// makes; the refusal frees that copy once the message is built, for `int` and for the shared
/// `string`/`float` guard alike.
#[test]
fn test_refused_scalar_return_of_an_eval_class_object_frees_its_class_name() {
    let output = compile_and_run_with_heap_debug(
        r#"<?php
eval('class EvalBox { public function __destruct() { echo "dtor\n"; } }');
function gi(): int { return eval("return new EvalBox();"); }
function gs(): string { return eval("return new EvalBox();"); }
function gf(): float { return eval("return new EvalBox();"); }
for ($i = 0; $i < 3; $i++) {
    try { gi(); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { gs(); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { gf(); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
echo "end\n";
"#,
    );
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, "dtor\ngi(): Return value must be of type int, EvalBox returned\ndtor\ngs(): Return value must be of type string, EvalBox returned\ndtor\ngf(): Return value must be of type float, EvalBox returned\ndtor\ngi(): Return value must be of type int, EvalBox returned\ndtor\ngs(): Return value must be of type string, EvalBox returned\ndtor\ngf(): Return value must be of type float, EvalBox returned\ndtor\ngi(): Return value must be of type int, EvalBox returned\ndtor\ngs(): Return value must be of type string, EvalBox returned\ndtor\ngf(): Return value must be of type float, EvalBox returned\nend\n");
    assert!(output.stderr.contains("leak summary: clean"), "{}", output.stderr);
}

/// A mixed numeric string returned through a declared `int` is refused when it is outside the
/// int range, like PHP's weak return coercion, while an in-range one still binds.
#[test]
fn test_declared_int_return_refuses_out_of_range_numeric_string() {
    let output = compile_and_run_with_heap_debug(
        r#"<?php
function pass(mixed $v): int { return $v; }
foreach (["1e999", "9223372036854775808", "9223372036854775807", " 7 "] as $s) {
    try { var_dump(pass(str_repeat($s, 1))); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
"#,
    );
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, "pass(): Return value must be of type int, string returned\npass(): Return value must be of type int, string returned\nint(9223372036854775807)\nint(7)\n");
    assert!(output.stderr.contains("leak summary: clean"), "{}", output.stderr);
}

/// A throwing handler for the float-string precision deprecation of a declared `int` return
/// still releases the returned temporary, and it sees the `return` statement's line.
#[test]
fn test_declared_int_return_precision_handler_throw_releases_temporary() {
    let output = compile_and_run_with_heap_debug(
        r#"<?php
set_error_handler(function (int $no, string $msg, string $file, int $line): bool {
    throw new Exception("$line: $msg");
});
function mk(): mixed { return str_repeat('1.5', 1); }
function f(): int {
    return mk();
}
try { var_dump(f()); } catch (Exception $e) { echo $e->getMessage(), "\n"; }
restore_error_handler();
"#,
    );
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, "7: Implicit conversion from float-string \"1.5\" to int loses precision\n");
    assert!(output.stderr.contains("leak summary: clean"), "{}", output.stderr);
}
