//! Purpose:
//! Integration tests for the record the checker keeps for a `callable` parameter. The record was
//! last-writer-wins per (function, parameter), so `$f()` inside a function was typed by the LAST
//! closure any caller passed and every other caller's result was coerced to that type: a
//! `string|false` closure printed `true` after a `bool` one was bound to the same helper.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Expected values are real `php` 8.5 output for the same fixtures.
//! - Runtime values come from `$argc`, so constant folding cannot hollow a probe.
//! - The last two tests pin the other direction: callers that agree keep the typed path, and
//!   the invocation of a callback that every caller types identically stays unboxed in EIR.

use crate::support::*;

/// The reported shape: four helpers fed closures of different result types.
#[test]
fn test_callable_parameter_result_follows_each_callers_closure() {
    let out = compile_and_run(
        r#"<?php
function sf(int $n): string|false { return $n > 100 ? false : "TEXT"; }
function isf(int $n): int|false { return $n > 100 ? false : 42; }
function b(int $n): bool { return $n > 100; }
function show(string $label, callable $f): void { $r = $f(); echo $label, ": ", var_export($r, true), "\n"; }
function show2(string $label, callable $f): void { $r = $f(); echo $label, ": ", var_export($r, true), "\n"; }
function show3(string $label, callable $f): void { $r = $f(); echo $label, ": ", var_export($r, true), "\n"; }
function show4(string $label, callable $f): void { $r = $f(); echo $label, ": ", var_export($r, true), "\n"; }
show("string|false", fn() => sf($argc));
show("bool", fn() => b($argc));
show2("int|false", fn() => isf($argc));
show2("bool", fn() => b($argc));
show3("string", fn() => "plain");
show3("bool", fn() => b($argc));
show4("string|false first", fn() => sf($argc));
show4("string", fn() => "plain");
show4("int", fn() => 7);
"#,
    );
    assert_eq!(
        out,
        "string|false: 'TEXT'\nbool: false\nint|false: 42\nbool: false\nstring: 'plain'\nbool: false\nstring|false first: 'TEXT'\nstring: 'plain'\nint: 7\n"
    );
}

/// Callbacks that take a different number of parameters share one invocation site.
#[test]
fn test_callable_parameter_callbacks_with_different_arity() {
    let out = compile_and_run(
        r#"<?php
function run(callable $f): void { echo $f(1), "|", $f(2), "\n"; }
run(fn($a) => $a + $argc);
run(fn($a, $b = 10) => $a * $b + $argc);
run(fn(...$xs) => count($xs) + $argc);
"#,
    );
    assert_eq!(out, "2|3\n11|21\n2|2\n");
}

/// A by-reference callback and a by-value one reach the same parameter.
#[test]
fn test_callable_parameter_callbacks_disagreeing_on_by_reference() {
    let out = compile_and_run(
        r#"<?php
function twice(callable $f, int $seed): int { $v = $seed; $f($v); $f($v); return $v; }
echo twice(function (&$n) { $n += 10; }, $argc), "\n";
echo twice(function ($n) { $n += 10; return $n; }, $argc), "\n";
"#,
    );
    assert_eq!(out, "21\n1\n");
}

/// A method's callable parameter receives closures of different result types.
#[test]
fn test_method_callable_parameter_with_disagreeing_callbacks() {
    let out = compile_and_run(
        r#"<?php
class Box {
    public function apply(callable $f): void { $r = $f(); echo var_export($r, true), "\n"; }
}
function sf(int $n): string|false { return $n > 100 ? false : "TEXT"; }
function b(int $n): bool { return $n > 100; }
$o = new Box();
$o->apply(fn() => sf($argc));
$o->apply(fn() => b($argc));
$o->apply(fn() => 3.5);
"#,
    );
    assert_eq!(out, "'TEXT'\nfalse\n3.5\n");
}

/// Closures stored in variables first, then passed: the variable's own record must not leak.
#[test]
fn test_closures_stored_in_variables_then_passed_to_one_helper() {
    let out = compile_and_run(
        r#"<?php
function sf(int $n): string|false { return $n > 100 ? false : "TEXT"; }
function b(int $n): bool { return $n > 100; }
function show(callable $f): void { $r = $f(); echo var_export($r, true), "\n"; }
$s = fn() => sf($argc);
$t = fn() => b($argc);
show($s);
show($t);
show($s);
"#,
    );
    assert_eq!(out, "'TEXT'\nfalse\n'TEXT'\n");
}

/// A callable parameter forwarded to a second function inherits every caller of the first.
#[test]
fn test_callable_parameter_forwarded_to_a_second_function() {
    let out = compile_and_run(
        r#"<?php
function sf(int $n): string|false { return $n > 100 ? false : "TEXT"; }
function b(int $n): bool { return $n > 100; }
function inner(callable $f): void { $r = $f(); echo var_export($r, true), "\n"; }
function outer(callable $f): void { inner($f); }
outer(fn() => sf($argc));
outer(fn() => b($argc));
inner(fn() => 12);
"#,
    );
    assert_eq!(out, "'TEXT'\nfalse\n12\n");
}

/// A function also reached through `call_user_func` and a first-class callable has callers
/// the checker cannot enumerate, so one visible call site proves nothing.
#[test]
fn test_function_also_called_through_call_user_func_and_first_class_callable() {
    let out = compile_and_run(
        r#"<?php
function sf(int $n): string|false { return $n > 100 ? false : "TEXT"; }
function b(int $n): bool { return $n > 100; }
function show(callable $f): void { $r = $f(); echo var_export($r, true), "\n"; }
show(fn() => sf($argc));
call_user_func('show', fn() => b($argc));
$g = show(...);
$g(fn() => 2.5);
"#,
    );
    assert_eq!(out, "'TEXT'\nfalse\n2.5\n");
}

/// Callers that agree on the contract keep the typed path and still answer correctly.
#[test]
fn test_callable_parameter_callbacks_that_agree_stay_correct() {
    let out = compile_and_run(
        r#"<?php
function sf(int $n): string|false { return $n > 100 ? false : "TEXT"; }
function show(callable $f): void { $r = $f(); echo var_export($r, true), "\n"; }
function show2(callable $f): void { $r = $f(); echo var_export($r, true), "\n"; }
show(fn() => sf($argc));
show(fn() => sf($argc + 1));
show2(fn() => sf($argc));
show2(fn() => sf($argc));
"#,
    );
    assert_eq!(out, "'TEXT'\n'TEXT'\n'TEXT'\n'TEXT'\n");
}

/// A function returning `$f($s)` is retyped when a later caller binds a different callback by name.
#[test]
fn test_returned_callable_result_follows_the_callback_bound_by_name() {
    let out = compile_and_run(
        r#"<?php
function e2(callable $f, string $s) { return $f($s); }
var_dump(e2('strlen', "abc"));
var_dump(e2('strtoupper', "abc"));
function u2(callable $f, $s) { return $f($s); }
var_dump(u2('strlen', "abc"));
var_dump(u2('strtoupper', "abc"));
var_dump(u2(fn($x) => $x . "!", "abc"));
"#,
    );
    assert_eq!(out, "int(3)\nstring(3) \"ABC\"\nint(3)\nstring(3) \"ABC\"\nstring(4) \"abc!\"\n");
}

/// The callable result stored in a local, an array, or a returned closure is mixed too.
#[test]
fn test_stored_then_returned_callable_result_follows_each_callback() {
    let out = compile_and_run(
        r#"<?php
function viaLocal(callable $f, $s) { $r = $f($s); return $r; }
function viaArray(callable $f, $s) { $a = [$f($s)]; return $a[0]; }
var_dump(viaLocal('strlen', "abc"));
var_dump(viaLocal('strtoupper', "abc"));
var_dump(viaArray('strlen', "abc"));
var_dump(viaArray('strtoupper', "abc"));
$c = function (callable $f, $s) { return $f($s); };
var_dump($c('strlen', "abc"));
var_dump($c('strtoupper', "abc"));
$d = fn(callable $f, $s) => $f($s);
var_dump($d('strlen', "abc"));
var_dump($d('strtoupper', "abc"));
"#,
    );
    assert_eq!(
        out,
        "int(3)\nstring(3) \"ABC\"\nint(3)\nstring(3) \"ABC\"\nint(3)\nstring(3) \"ABC\"\nint(3)\nstring(3) \"ABC\"\n"
    );
}

/// A function called from a literal `eval` fragment receives a callback nothing else sees.
#[test]
fn test_function_called_from_a_literal_eval_fragment() {
    let out = compile_and_run(
        r#"<?php
function ev(callable $f): void { $r = $f(); echo var_export($r, true), "\n"; }
ev(fn() => 7);
eval('ev("pi");');
"#,
    );
    assert_eq!(out, "7\n3.141592653589793\n");
}

/// Emits the optimized EIR module text of `source`.
fn emitted_ir(source: &str) -> String {
    let dir = make_cli_test_dir("elephc_callable_param_merge_ir");
    let path = dir.join("main.php");
    std::fs::write(&path, source).unwrap();
    let output = elephc_cli_command(&dir).arg("--emit-ir").arg(&path).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    std::fs::remove_dir_all(dir).unwrap();
    String::from_utf8(output.stdout).unwrap()
}

/// Returns the printed EIR line of the first descriptor invocation inside `function show`.
fn show_invoke_line(ir: &str) -> String {
    ir.split("function show(")
        .nth(1)
        .unwrap_or_else(|| panic!("missing function show in:\n{ir}"))
        .split("\n  function ")
        .next()
        .unwrap()
        .lines()
        .find(|line| line.contains("= callable_descriptor_invoke "))
        .unwrap_or_else(|| panic!("no descriptor invocation in show:\n{ir}"))
        .trim()
        .to_string()
}

/// Callers that agree keep the typed invocation: the result is an unboxed int.
#[test]
fn test_agreeing_callbacks_keep_the_typed_invocation_result() {
    let ir = emitted_ir(
        r#"<?php
function show(callable $f): void { $r = $f(); echo $r + 1, "\n"; }
show(fn() => 7);
show(fn() => 9);
"#,
    );
    let line = show_invoke_line(&ir);
    assert!(line.contains(": I64 php=int = callable_descriptor_invoke "), "{line}");
}

/// Callbacks that differ only in parameter name and default expression keep the typed path.
#[test]
fn test_callbacks_differing_only_in_parameter_names_keep_the_typed_invocation() {
    let ir = emitted_ir(
        r#"<?php
function show(callable $f): void { $r = $f(3); echo $r + 1, "\n"; }
show(fn(int $x, int $z = 1): int => $x + $z);
show(fn(int $y, int $w = 5): int => $y + 2 + $w);
"#,
    );
    let line = show_invoke_line(&ir);
    assert!(line.contains(": I64 php=int = callable_descriptor_invoke "), "{line}");
}

/// Reflection that only inspects does not turn the typed path off for the whole program.
#[test]
fn test_reflection_inspection_keeps_the_typed_invocation() {
    let ir = emitted_ir(
        r#"<?php
function show(callable $f): void { $r = $f(); echo $r + 1, "\n"; }
show(fn() => 7);
$rf = new ReflectionFunction('strlen');
echo $rf->getNumberOfParameters(), "\n";
"#,
    );
    let line = show_invoke_line(&ir);
    assert!(line.contains(": I64 php=int = callable_descriptor_invoke "), "{line}");
}

/// A function reflected by name and invoked has an unseen caller (ReflectionFunction takes a
/// literal name only, so the name is what exposes it).
#[test]
fn test_reflection_invocation_makes_callbacks_opaque() {
    let ir = emitted_ir(
        r#"<?php
function show(callable $f): void { $r = $f(); echo $r + 1, "\n"; }
show(fn() => 7);
$rf = new ReflectionFunction('show');
$rf->invoke(fn() => 2.5);
"#,
    );
    let line = show_invoke_line(&ir);
    assert!(line.contains(": Heap(Mixed) php=mixed own=owned = callable_descriptor_invoke "), "{line}");
}

/// Disagreeing callers degrade the invocation to the boxed dynamic result.
#[test]
fn test_disagreeing_callbacks_take_the_dynamic_invocation_result() {
    let ir = emitted_ir(
        r#"<?php
function show(callable $f): void { $r = $f(); echo $r + 1, "\n"; }
show(fn() => 7);
show(fn() => 9.5);
"#,
    );
    let line = show_invoke_line(&ir);
    assert!(line.contains(": Heap(Mixed) php=mixed own=owned = callable_descriptor_invoke "), "{line}");
}

/// A function named by a string literal can be reached by a caller the call scan cannot see,
/// so even a single visible callback does not type its invocation.
#[test]
fn test_function_reachable_by_name_does_not_trust_its_one_visible_caller() {
    let ir = emitted_ir(
        r#"<?php
function show(callable $f): void { $r = $f(); echo $r + 1, "\n"; }
show(fn() => 7);
call_user_func('show', fn() => 9.5);
"#,
    );
    let line = show_invoke_line(&ir);
    assert!(line.contains(": Heap(Mixed) php=mixed own=owned = callable_descriptor_invoke "), "{line}");
}
