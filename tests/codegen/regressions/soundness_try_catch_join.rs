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
