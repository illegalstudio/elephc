//! Purpose:
//! Regression coverage for static codegen throwables raised through the shared
//! `__rt_throw_static` routine instead of an inline report, allocation and throw.
//!
//! Called from:
//! - `cargo test --test codegen_tests_core optimizer::static_throw_sharing`.
//!
//! Key details:
//! - Runtime inputs (`$argc`) keep the failing operations out of AST folding.
//! - Caught outputs match a real PHP run. Uncaught outputs pin elephc's exact report, which is
//!   shorter than php's in a module with no `throw`: they were captured before the sharing.
//! - Assembly assertions emit all three architectures/ABIs and are host independent.

use super::*;

/// One function whose throwing constructs all raise static codegen errors.
const SITES: &str = r#"<?php
function guarded(int $d, int $n): int { return intdiv(100, $d) + 100 % $d + strlen(str_repeat("x", $n)) + (1 << $n); }
echo guarded($argc + 1, $argc), "\n";
"#;

/// Arithmetic-only throwing constructs: nothing in this function allocates outside a throw.
const ARITHMETIC_SITES: &str = r#"<?php
function guarded(int $d, int $n): int { return (100 % $d) | (1 << $n) | (1 >> $n); }
echo guarded($argc + 1, $argc), "\n";
"#;

/// Emits `guarded`'s assembly for a target, between its stable `@fn` markers.
fn guarded_assembly(source: &str, target: &str) -> String {
    let dir = make_cli_test_dir("elephc_static_throw_sharing");
    let php_path = dir.join("main.php");
    fs::write(&php_path, source).expect("write PHP fixture");
    let output = elephc_cli_command(&dir)
        .args(["--emit-asm", "--target", target])
        .arg(&php_path)
        .output()
        .expect("emit target assembly");
    assert!(output.status.success(), "{target}: {}", String::from_utf8_lossy(&output.stderr));
    let assembly = fs::read_to_string(php_path.with_extension("s")).expect("read target assembly");
    let start = assembly.find("@fn name=guarded ").expect("function start marker");
    let end = start + assembly[start..].find("@endfn name=guarded").expect("function end marker");
    assembly[start..end].to_string()
}

/// The instruction lines of a function's assembly, without their comments.
fn instructions(assembly: &str) -> Vec<&str> {
    assembly
        .lines()
        .filter(|line| line.starts_with("    ") && line[4..].starts_with(|c: char| c.is_ascii_lowercase()))
        .map(|line| line.split([';', '#']).next().unwrap_or(line).split("//").next().unwrap().trim())
        .collect()
}

/// Every static throw site is a descriptor address and one call: no inline allocation,
/// uncaught report or direct entry into the unwinder, on every architecture.
#[test]
fn test_static_throw_sites_load_a_descriptor_and_call_the_shared_routine() {
    for target in ["macos-aarch64", "linux-aarch64", "linux-x86_64"] {
        let assembly = guarded_assembly(ARITHMETIC_SITES, target);
        let lines = instructions(&assembly);
        let (call, address) = if target == "linux-x86_64" {
            ("call __rt_throw_static", "lea rdi, [rip + _data_")
        } else {
            ("bl __rt_throw_static", "x0, _data_")
        };
        let sites: Vec<usize> = (0..lines.len()).filter(|&i| lines[i].starts_with(call)).collect();
        assert!(sites.len() >= 3, "{target}: expected one call per throwing construct:\n{assembly}");
        for site in sites {
            assert!(
                lines[site - 1].contains("_data_") && lines[..site].iter().rev().take(2).any(|l| l.contains(address)),
                "{target}: the call must follow its descriptor address:\n{}",
                lines[site.saturating_sub(3)..=site].join("\n")
            );
        }
        for inline in ["__rt_heap_alloc", "__rt_throw_current", "__rt_fatal_raw_write", "__rt_object_handle_acquire"] {
            assert!(!assembly.contains(inline), "{target}: {inline} is still inline:\n{assembly}");
        }
    }
}

/// The function's instruction count stays far below the inline form, which needed 609
/// instructions on AArch64 and 563 on x86_64 for this source.
#[test]
fn test_static_throw_sites_keep_the_function_small() {
    for (target, bound) in [("macos-aarch64", 520), ("linux-aarch64", 520), ("linux-x86_64", 490)] {
        let assembly = guarded_assembly(SITES, target);
        let count = instructions(&assembly).len();
        assert!(count < bound, "{target}: {count} instructions, bound {bound}:\n{assembly}");
    }
}

/// Compiles `source` with extra flags and runs it, returning stdout, stderr, status and the
/// canonical script path that uncaught reports name.
fn run(source: &str, flags: &[&str]) -> (String, String, Option<i32>, String) {
    let dir = make_cli_test_dir("elephc_static_throw_behaviour");
    let php_path = dir.join("main.php");
    fs::write(&php_path, source).expect("write PHP fixture");
    let compiled = elephc_cli_command(&dir).args(flags).arg(&php_path).output().expect("compile");
    assert!(compiled.status.success(), "{}", String::from_utf8_lossy(&compiled.stderr));
    let output = run_binary(&php_path.with_extension(""), &dir);
    let path = fs::canonicalize(&php_path).expect("canonical script path");
    (
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
        output.status.code(),
        path.display().to_string(),
    )
}

/// A source whose uncaught modulo error escapes two nested output buffers.
const UNCAUGHT_BUFFERED: &str = r#"<?php
function f(int $x): int { return 10 % $x; }
ob_start();
echo "outer buffered\n";
ob_start();
echo "inner buffered\n";
echo f($argc - 1), "\n";
echo "after\n";
"#;

/// Without a `throw` in the module, an uncaught static error drains the buffers, prints the
/// short report on the stream `display_errors` selects, and exits 255.
#[test]
fn test_uncaught_static_error_flushes_buffers_then_reports_and_exits_255() {
    let (stdout, stderr, status, path) = run(UNCAUGHT_BUFFERED, &[]);
    let report = format!("\nFatal error: Uncaught DivisionByZeroError: Modulo by zero in {path}:2\n");
    assert_eq!(stdout, format!("outer buffered\ninner buffered\n{report}"));
    assert_eq!(stderr, "");
    assert_eq!(status, Some(255));

    let (stdout, stderr, status, path) = run(UNCAUGHT_BUFFERED, &["--ini", "display_errors=stderr"]);
    let report = format!("\nFatal error: Uncaught DivisionByZeroError: Modulo by zero in {path}:2\n");
    assert_eq!(stdout, "outer buffered\ninner buffered\n");
    assert_eq!(stderr, report);
    assert_eq!(status, Some(255));
}

/// The uncaught exit still runs the shutdown functions after the report.
#[test]
fn test_uncaught_static_error_runs_shutdown_functions() {
    let (stdout, _, status, path) = run(
        r#"<?php
register_shutdown_function(function () { echo "shutdown\n"; });
echo "buf\n";
echo intdiv(1, $argc - 1);
"#,
        &[],
    );
    assert_eq!(
        stdout,
        format!("buf\n\nFatal error: Uncaught DivisionByZeroError: Division by zero in {path}:4\nshutdown\n")
    );
    assert_eq!(status, Some(255));
}

/// With a `throw` in the module the unwinder prints the full report: same frames, same
/// file and line as a throw raised inline at the site.
#[test]
fn test_uncaught_static_error_reports_the_stack_trace_when_frames_are_kept() {
    let (stdout, stderr, status, path) = run(
        r#"<?php
class K { public function m(int $n): int { return 5 % $n; } }
function a(int $n): int { return (new K())->m($n); }
ob_start();
echo "buffered\n";
if ($argc > 5) { throw new Exception("x"); }
a($argc - 1);
"#,
        &[],
    );
    assert_eq!(
        stdout,
        format!(
            "buffered\n\nFatal error: Uncaught DivisionByZeroError: Modulo by zero in {path}:2\n\
             Stack trace:\n#0 {path}(3): K->m(0)\n#1 {path}(7): a(0)\n#2 {{main}}\n  thrown in {path} on line 2\n"
        )
    );
    assert_eq!(stderr, "");
    assert_eq!(status, Some(255));
}

/// A caught static error is the same object as before: class, message, code, line and a
/// null previous, for every built-in class a static site raises here; repeated throws do
/// not accumulate.
#[test]
fn test_caught_static_errors_keep_their_object_state() {
    let out = compile_and_run(
        r#"<?php
function show(Throwable $e): void {
    echo get_class($e), "|", $e->getMessage(), "|", $e->getCode(), "|", $e->getLine(), "|";
    var_dump($e->getPrevious());
}
$n = $argc - 1;
try { echo intdiv(1, $n); } catch (Throwable $e) { show($e); }
try { echo 1 % $n; } catch (DivisionByZeroError $e) { show($e); }
try { echo 1 / $n; } catch (ArithmeticError $e) { show($e); }
try { echo str_repeat("x", -$argc); } catch (ValueError $e) { show($e); }
try { echo 1 << -$argc; } catch (Error $e) { show($e); }
for ($i = 0; $i < 20000; $i++) { try { intdiv(1, $n); } catch (Error $e) {} }
echo "done ", memory_get_usage() < 10000000 ? "ok" : "big", "\n";
"#,
    );
    assert_eq!(
        out,
        "DivisionByZeroError|Division by zero|0|7|NULL\n\
         DivisionByZeroError|Modulo by zero|0|8|NULL\n\
         DivisionByZeroError|Division by zero|0|9|NULL\n\
         ValueError|str_repeat(): Argument #2 ($times) must be greater than or equal to 0|0|10|NULL\n\
         ArithmeticError|Bit shift by negative number|0|11|NULL\n\
         done ok\n"
    );
}

/// A static throw unwinds through nested frames and `finally` blocks to the right catch.
#[test]
fn test_static_errors_unwind_through_nested_calls_and_finally() {
    let out = compile_and_run(
        r#"<?php
function c(int $n): int { return intdiv(7, $n); }
function b(int $n): int { $s = str_repeat("y", 3); $r = c($n); echo $s; return $r; }
function a(int $n): void {
    try { echo b($n); } catch (DivisionByZeroError $e) { echo "caught ", $e->getMessage(), " line ", $e->getLine(), "\n"; }
    echo "resumed\n";
}
a($argc - 1);
ob_start(); echo "in ob;"; a($argc - 1); echo "tail\n"; ob_end_flush();
function g(int $n): int {
    try { return intdiv(1, $n); } finally { echo "finally g\n"; }
}
function h(int $n): void {
    try {
        try { g($n); } finally { echo "finally h\n"; }
    } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), " @", $e->getLine(), "\n"; }
}
h($argc - 1);
function k(int $n): void { try { echo 1; } finally { echo intdiv(1, $n); } }
try { k($argc - 1); } catch (Error $e) { echo "|", $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(
        out,
        "caught Division by zero line 2\nresumed\nin ob;caught Division by zero line 2\nresumed\ntail\n\
         finally g\nfinally h\nDivisionByZeroError: Division by zero @11\n1|Division by zero\n"
    );
}
