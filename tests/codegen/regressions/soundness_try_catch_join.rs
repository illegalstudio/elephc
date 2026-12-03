//! Purpose:
//! Integration tests for a local assigned in a `try` body and again in a `catch`. The join after
//! the statement kept the facts of the last path lowered (the catch), so a union-typed result
//! assigned in the body and `null` in the handler read back as `null` whichever path ran
//! (`$v ?? 'dflt'` printed `dflt`), and a handler that assigned another type to the slot the body
//! stored was never compared with it.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Expected values are real `php` 8.5 output for the same fixtures.
//! - Runtime values come from `$argc`, so constant folding cannot hollow a probe.
//! - The last tests pin the refusal that matches an `if`'s (`cannot reassign`) and the typed case
//!   that stays unboxed.

use crate::support::*;

/// Emits the optimized EIR module text of `source`.
fn emitted_ir(source: &str) -> String {
    let dir = make_cli_test_dir("elephc_soundness_try_catch_join_ir");
    let path = dir.join("main.php");
    std::fs::write(&path, source).unwrap();
    let output = elephc_cli_command(&dir).arg("--emit-ir").arg(&path).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    std::fs::remove_dir_all(dir).unwrap();
    String::from_utf8(output.stdout).unwrap()
}

/// A union result assigned in the body and `null` in the handler keeps the body's value.
#[test]
fn test_union_assigned_in_try_and_null_in_catch_keeps_the_value() {
    let out = compile_and_run(
        r#"<?php
function u(int $x): int|bool|float { if ($x > 4) { return $x * 2; } if ($x > 2) { return $x > 1; } return $x * 1.5; }
function g(int $n) { try { $v0 = u($n + 2); } catch (Throwable $e) { $v0 = null; } var_dump($v0 ?? 'dflt'); }
g($argc);
g($argc + 5);
"#,
    );
    assert_eq!(out, "bool(true)\nint(16)\n");
}

/// The value is used without `??`, with `finally`, with several handlers and in a loop.
#[test]
fn test_union_assigned_in_try_across_handler_shapes() {
    let out = compile_and_run(
        r#"<?php
function u(int $x): int|bool|float { if ($x > 4) { return $x * 2; } if ($x > 2) { return $x > 1; } return $x * 1.5; }
function arr(int $x): array|int|float { return $x > 5 ? [$x] : ($x > 2 ? 3 : 1.5); }
function b(int $n) { try { $v = u($n + 2); } catch (Throwable $e) { $v = null; } var_dump($v === null, is_bool($v), is_float($v), is_int($v)); }
function c(int $n) { try { $v = arr($n + 2); } catch (Throwable $e) { $v = null; } var_dump($v ?? 'dflt'); }
function d(int $n) { try { $v = arr($n + 5); } catch (Throwable $e) { $v = null; } var_dump($v ?? 'dflt'); }
function e(int $n) { try { $v = u($n + 2); } catch (Throwable $e) { $v = null; } finally { echo "f\n"; } var_dump($v ?? 'dflt'); }
function f(int $n) { try { $v = u($n + 2); } catch (TypeError $e) { $v = null; } catch (Throwable $e) { $v = null; } var_dump($v ?? 'dflt'); }
function g(int $n) { try { $v = u($n + 2); if ($n > 100) { throw new Exception("x"); } } catch (Exception $e) { $v = null; } var_dump($v ?? 'dflt'); }
function h(int $n) { $out = []; foreach ([$n, $n + 3] as $k) { try { $v = u($k); } catch (Exception $e) { $v = null; } $out[] = $v ?? 'dflt'; } var_dump($out); }
b($argc); c($argc); d($argc); e($argc); f($argc); g($argc); h($argc);
"#,
    );
    assert_eq!(
        out,
        "bool(false)\nbool(true)\nbool(false)\nbool(false)\nint(3)\narray(1) {\n  [0]=>\n  int(6)\n}\n\
         f\nbool(true)\nbool(true)\nbool(true)\narray(2) {\n  [0]=>\n  float(1.5)\n  [1]=>\n  bool(true)\n}\n"
    );
}

/// A handler that throws away the exception after reading the body's local, and a `null` into a
/// plain `?int`, keep their values.
#[test]
fn test_nullable_and_rethrowing_handlers_keep_the_body_value() {
    let out = compile_and_run(
        r#"<?php
function w(int $n): ?int { return $n > 5 ? null : $n; }
function s(int $x): int { return $x * 2; }
function i(int $n) { try { $v = w($n); } catch (Throwable $e) { $v = null; } var_dump($v ?? 'dflt'); }
function k(int $n) { try { $v = s($n + 2); } catch (Throwable $e) { $v = null; } var_dump($v ?? 'dflt'); }
function m(int $n) { try { $v = s($n); } catch (Throwable $e) { throw $e; } var_dump($v ?? 'dflt'); }
function n(int $n) { try { $v = s($n); } catch (Throwable $e) { return; } var_dump($v ?? 'dflt'); }
i($argc); i($argc + 9); k($argc); m($argc); n($argc);
"#,
    );
    assert_eq!(out, "int(1)\nstring(4) \"dflt\"\nint(6)\nint(2)\nint(2)\n");
}

/// A handler assigning another type than the body stored is refused like the arms of an `if`.
#[test]
fn test_handler_assigning_another_type_is_refused_like_an_if() {
    let source = r#"<?php
function s(int $x): int { return $x * 2; }
function a(int $n) { try { $v = s($n + 2); } catch (Throwable $e) { $v = 'x'; } var_dump($v); }
a($argc);
"#;
    let dir = make_cli_test_dir("elephc_soundness_try_catch_join_refusal");
    let path = dir.join("main.php");
    std::fs::write(&path, source).unwrap();
    let output = elephc_cli_command(&dir).arg("build").arg(&path).output().unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    std::fs::remove_dir_all(dir).unwrap();
    assert!(!output.status.success(), "{text}");
    assert!(text.contains("cannot reassign $v from int to string"), "{text}");
}

/// A local both bodies leave with the same type keeps its typed storage.
#[test]
fn test_try_catch_with_agreeing_types_stays_typed() {
    let source = r#"<?php
function s(int $x): int { return $x * 2; }
function a(int $n): int { try { $v = s($n + 2); } catch (Throwable $e) { $v = 0; } return $v + 1; }
echo a($argc), "\n";
"#;
    assert_eq!(compile_and_run(source), "7\n");
    let ir = emitted_ir(source);
    let body: Vec<&str> = ir
        .lines()
        .skip_while(|line| !line.contains("function a("))
        .take_while(|line| !line.starts_with("  }"))
        .collect();
    assert!(!body.iter().any(|line| line.contains("mixed_box")), "{}", body.join("\n"));
}

/// A catch variable bound by two statements to different classes keeps the class of the second
/// binding: the join of the first statement took the body's fact for the not yet bound variable
/// (the boxed union of both classes) and `get_class($e)` of the second read back an empty string.
#[test]
fn test_catch_variable_rebound_to_another_class_after_a_join() {
    let out = compile_and_run(
        r#"<?php
$f = new SplFixedArray(3);
foreach (["x", null] as $k) {
    try { $v = $f[$k]; echo "read\n"; }
    catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
try { $f["-1"] = 0; } catch (OutOfBoundsException $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(
        out,
        concat!(
            "Cannot access offset of type string on SplFixedArray\n",
            "Cannot access offset of type null on SplFixedArray\n",
            "OutOfBoundsException: Index invalid or out of range\n",
        )
    );
}

/// The same rebinding after a `try`/`catch`/`finally` statement: the finalizer copies must not
/// leave the boxed union of the function's catch classes as the variable's fact.
#[test]
fn test_catch_variable_rebound_after_a_statement_with_finally() {
    let out = compile_and_run(
        r#"<?php
$f = new SplFixedArray(3);
foreach (["x", null] as $k) {
    try { $v = $f[$k]; echo "read\n"; }
    catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    finally { echo "f\n"; }
}
try { $f["-1"] = 0; } catch (OutOfBoundsException $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; } finally { echo "g\n"; }
echo get_class($e), "\n";
"#,
    );
    assert_eq!(
        out,
        concat!(
            "Cannot access offset of type string on SplFixedArray\n",
            "f\n",
            "Cannot access offset of type null on SplFixedArray\n",
            "f\n",
            "OutOfBoundsException: Index invalid or out of range\n",
            "g\n",
            "OutOfBoundsException\n",
        )
    );
}

const TWO_CLASSES: &str = r#"<?php
class A extends Exception { public $x = "ax"; function who() { return "A"; } }
class B extends Exception { public $y = "by"; public $x = "bx"; function who() { return "B"; } }
"#;

const MC1_BODY: &str = r#"
function t(int $k): void {
    try { if ($k === 1) { throw new A("ma"); } if ($k === 2) { throw new B("mb"); } echo "none\n"; return; }
    catch (A $e) { echo "caught A\n"; }
    catch (B $e) { echo "caught B\n"; }
    echo get_class($e), " ", $e->who(), " ", $e->x, " ", $e->getMessage(), "\n";
}
t(1); t(2); t(0);
"#;

const MC1_OUT: &str = "caught A\nA A ax ma\ncaught B\nB B bx mb\nnone\n";

/// After two catches bound to classes with different layouts, a read dispatches on the class
/// that ran (the last catch's layout was used for both, printing `A A ` and crashing).
#[test]
fn test_catch_variable_read_after_catches_of_two_layouts() {
    let out = compile_and_run(&format!("{TWO_CLASSES}{MC1_BODY}"));
    assert_eq!(out, MC1_OUT);
}

/// The same program under heap debug releases every exception it binds.
#[test]
fn test_catch_variable_read_after_catches_has_a_clean_heap() {
    let output = compile_and_run_with_heap_debug(&format!("{TWO_CLASSES}{MC1_BODY}"));
    assert_eq!(output.stdout, MC1_OUT);
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// The rebinding of the CI program with plain throws: two statements bind `$e` to two classes
/// under heap debug and nothing leaks. (The SplFixedArray form of the program fails heap debug on
/// a refcount of the intrinsic arguments that f63e60e6c9 fixes, with or without this join.)
#[test]
fn test_catch_variable_rebound_to_another_class_has_a_clean_heap() {
    let output = compile_and_run_with_heap_debug(
        r#"<?php
foreach (["x", null] as $k) {
    try { throw new TypeError("t" . ($k ?? "null")); }
    catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
try { throw new OutOfBoundsException("o"); } catch (OutOfBoundsException $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
echo get_class($e), "\n";
"#,
    );
    assert_eq!(output.stdout, "tx\ntnull\nOutOfBoundsException: o\nOutOfBoundsException\n");
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// A variable holding a string before the statement keeps it when no handler runs.
#[test]
fn test_catch_variable_keeps_its_previous_value_when_nothing_is_thrown() {
    let out = compile_and_run(
        r#"<?php
function t(int $k): void {
    $e = "before";
    try { if ($k === 1) { throw new RuntimeException("re"); } echo "none\n"; }
    catch (RuntimeException $e) { echo "caught\n"; }
    echo is_string($e) ? $e : get_class($e), "\n";
}
t(1); t(0);
"#,
    );
    assert_eq!(out, "caught\nRuntimeException\nnone\nbefore\n");
}

/// An array assigned in the body survives a body that does not throw.
#[test]
fn test_catch_variable_assigned_an_array_in_the_body() {
    let out = compile_and_run(
        r#"<?php
function t(int $k): void {
    try { $e = [1, 2]; if ($k === 1) { throw new RuntimeException("re"); } echo "none\n"; }
    catch (RuntimeException $e) { echo "caught\n"; }
    echo is_array($e) ? count($e) : get_class($e), "\n";
}
t(1); t(0);
"#,
    );
    assert_eq!(out, "caught\nRuntimeException\nnone\n2\n");
}

/// An object assigned in the body is the fact when the handler does not run.
#[test]
fn test_catch_variable_assigned_an_object_in_the_body() {
    let out = compile_and_run(
        r#"<?php
function t(int $k): void {
    try { $e = new LogicException("body"); if ($k === 1) { throw new RuntimeException("re"); } echo "none\n"; }
    catch (RuntimeException $e) { echo "caught\n"; }
    echo get_class($e), " ", $e->getMessage(), "\n";
}
t(1); t(0);
"#,
    );
    assert_eq!(out, "caught\nRuntimeException re\nnone\nLogicException body\n");
}

/// Guards: classes with one method each, and a `finally`, were already right.
#[test]
fn test_catch_variable_guards_with_distinct_methods_and_finally() {
    let out = compile_and_run(
        r#"<?php
class A extends Exception { function only_a() { return "only_a"; } }
class B extends Exception { function only_b() { return "only_b"; } }
function t(int $k): void {
    try { if ($k === 1) { throw new A("ma"); } throw new B("mb"); }
    catch (A $e) { echo "caught A\n"; }
    catch (B $e) { echo "caught B\n"; }
    echo get_class($e), " ", ($e instanceof A ? $e->only_a() : $e->only_b()), "\n";
}
t(1); t(2);
function s(int $k): void {
    try { if ($k === 1) { throw new TypeError("te"); } throw new LogicException("le"); }
    catch (TypeError $e) { echo "caught T\n"; }
    catch (LogicException $e) { echo "caught L\n"; }
    finally { echo "fin\n"; }
    echo get_class($e), " ", $e->getMessage(), "\n";
}
s(1); s(2);
"#,
    );
    assert_eq!(
        out,
        "caught A\nA only_a\ncaught B\nB only_b\ncaught T\nfin\nTypeError te\ncaught L\nfin\nLogicException le\n"
    );
}

/// A nested statement binding the same name: the outer catch's class wins after both.
#[test]
fn test_nested_try_binding_the_same_catch_variable() {
    let out = compile_and_run(&format!(
        "{TWO_CLASSES}{}",
        r#"
function t(int $k): void {
    try {
        try { if ($k === 1) { throw new A("ma"); } throw new B("mb"); }
        catch (A $e) { echo "inner A\n"; throw new B("from A"); }
    } catch (B $e) { echo "outer B ", $e->x, " ", $e->getMessage(), "\n"; }
    echo get_class($e), " ", $e->x, "\n";
}
t(1); t(2);
"#
    ));
    assert_eq!(out, "inner A\nouter B bx from A\nB bx\nouter B bx mb\nB bx\n");
}

/// The statement in a loop, the variable read after the loop.
#[test]
fn test_catch_variable_read_after_a_loop_of_statements() {
    let out = compile_and_run(&format!(
        "{TWO_CLASSES}{}",
        r#"
function t(): void {
    foreach ([1, 2, 1] as $k) {
        try { if ($k === 1) { throw new A("ma"); } throw new B("mb"); }
        catch (A $e) { echo "A\n"; }
        catch (B $e) { echo "B\n"; }
    }
    echo get_class($e), " ", $e->x, " ", $e->getMessage(), "\n";
}
t();
"#
    ));
    assert_eq!(out, "A\nB\nA\nA ax ma\n");
}

/// A multi-type catch, and a method that exists only on the class of its own arm.
#[test]
fn test_multi_type_catch_and_a_method_of_one_class() {
    let out = compile_and_run(
        r#"<?php
class A extends Exception { public $x = "ax"; function onlyA() { return "onlyA"; } }
class B extends Exception { public $y = "by"; public $x = "bx"; function onlyB() { return "onlyB"; } }
function t(int $k): void {
    try { if ($k === 1) { throw new A("ma"); } throw new B("mb"); }
    catch (A | B $e) { echo "multi ", get_class($e), " ", $e->getMessage(), "\n"; }
    echo get_class($e), " ", $e->getMessage(), " ", $e instanceof A ? $e->x : "notA", "\n";
}
t(1); t(2);
function u(int $k): void {
    try { if ($k === 1) { throw new A("ma"); } throw new B("mb"); }
    catch (A $e) { echo $e->onlyA(), "\n"; }
    catch (B $e) { echo $e->onlyB(), "\n"; }
}
u(1); u(2);
"#,
    );
    assert_eq!(out, "multi A ma\nA ma ax\nmulti B mb\nB mb notA\nonlyA\nonlyB\n");
}
