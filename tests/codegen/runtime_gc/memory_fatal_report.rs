//! Purpose:
//! End-to-end coverage for the report written when a compiled program exhausts `memory_limit`:
//! php's `Allowed memory size ... exhausted` fatal on stdout with a leading blank line, the
//! source location, a `Stack trace:` block and exit status 255.
//!
//! Called from:
//! - `tests/codegen/runtime_gc.rs` in the codegen integration test suite.
//!
//! Key details:
//! - The fixtures assert the RAW stdout, because the report is php's display copy: the harness
//!   split would hide the blank line, the stream and the output order.
//! - Reference: `php -n -d memory_limit=2M file.php` on php 8.5. php also prints the builtin frame
//!   (`#0 file(3): str_repeat('x', 3145728)`); elephc has no frame for a runtime call, so its
//!   trace holds the user frames only, and only in a module that can throw (see below). The tried size is target dependent, so it is not pinned.
//! - Frame readers exist only in modules that can throw (`module_uses_backtrace`), so the trace
//!   fixtures contain a `throw` to keep the readers live, exactly like an uncaught exception's trace.

use crate::support::*;

/// Compiles `source` with a 2 MiB `memory_limit`, runs it, and returns the raw process output.
fn run_exhausting(prefix: &str, source: &str) -> (std::process::Output, std::path::PathBuf) {
    let dir = make_cli_test_dir(prefix);
    let php_path = dir.join("main.php");
    fs::write(&php_path, source).unwrap();
    let compile = elephc_cli_command(&dir)
        .args(["--ini", "memory_limit=2M"])
        .arg(&php_path)
        .output()
        .unwrap();
    assert!(compile.status.success(), "{}", String::from_utf8_lossy(&compile.stderr));
    let run = run_binary(&dir.join("main"), &dir);
    fs::remove_dir_all(&dir).unwrap();
    (run, php_path)
}

/// The report begins with php's blank line, names the limit and the tried size, locates the
/// failing statement in the script, closes the trace with `{main}`, and exits 255 on stdout.
#[test]
fn test_memory_exhausted_fatal_reports_location_and_trace_on_stdout() {
    let (run, _) = run_exhausting(
        "elephc_memfatal_top",
        "<?php\necho \"before\\n\";\n$s = str_repeat(\"x\", 3 * 1024 * 1024);\necho \"after\\n\";\n",
    );
    let stdout = String::from_utf8_lossy(&run.stdout);
    assert_eq!(run.status.code(), Some(255), "{stdout}");
    assert!(run.stderr.is_empty(), "stderr: {}", String::from_utf8_lossy(&run.stderr));
    assert!(
        stdout.starts_with(
            "before\n\nFatal error: Allowed memory size of 2097152 bytes exhausted (tried to allocate "
        ),
        "{stdout}"
    );
    assert!(
        stdout.ends_with("/main.php on line 3\nStack trace:\n#0 {main}\n"),
        "{stdout}"
    );
    assert!(!stdout.contains("after"), "{stdout}");
}

/// Two calls deep and inside a method: every live PHP frame appears, innermost first, with the
/// line it was called from, as in php's trace.
#[test]
fn test_memory_exhausted_fatal_trace_lists_nested_frames() {
    let source = r#"<?php
class M {
    function run($n) {
        return str_repeat("x", $n);
    }
}
function f2($n) { return (new M)->run($n); }
function f1($n) { return f2($n); }
function keep_readers() { throw new Exception("x"); }
try { if ($argc > 5) { keep_readers(); } } catch (Exception $e) {}
f1(3 * 1024 * 1024);
echo "not reached\n";
"#;
    let (run, _) = run_exhausting("elephc_memfatal_frames", source);
    let stdout = String::from_utf8_lossy(&run.stdout);
    assert_eq!(run.status.code(), Some(255), "{stdout}");
    assert!(
        stdout.contains(" bytes) in ") && stdout.contains("/main.php on line 4\nStack trace:\n"),
        "{stdout}"
    );
    let frames: Vec<&str> = stdout
        .lines()
        .skip_while(|line| *line != "Stack trace:")
        .skip(1)
        .collect();
    assert_eq!(frames.len(), 4, "{stdout}");
    assert!(frames[0].starts_with("#0 ") && frames[0].contains("main.php(7): M->run("), "{stdout}");
    assert!(frames[1].starts_with("#1 ") && frames[1].contains("main.php(8): f2("), "{stdout}");
    assert!(frames[2].starts_with("#2 ") && frames[2].contains("main.php(11): f1("), "{stdout}");
    assert_eq!(frames[3], "#3 {main}", "{stdout}");
}

/// php discards open output buffers before the report, runs no destructor, and does not call a
/// user error handler for a fatal.
#[test]
fn test_memory_exhausted_fatal_discards_buffers_and_skips_destructors_and_handlers() {
    let source = r#"<?php
class D { function __destruct() { echo "destruct\n"; } }
$d = new D;
set_error_handler(function () { echo "handler called\n"; return true; });
echo "plain\n";
ob_start();
echo "buffered\n";
$s = str_repeat("x", 3 * 1024 * 1024);
"#;
    let (run, _) = run_exhausting("elephc_memfatal_state", source);
    let stdout = String::from_utf8_lossy(&run.stdout);
    assert_eq!(run.status.code(), Some(255), "{stdout}");
    assert!(
        stdout.starts_with("plain\n\nFatal error: Allowed memory size of 2097152 bytes exhausted"),
        "{stdout}"
    );
    for absent in ["buffered", "destruct", "handler called"] {
        assert!(!stdout.contains(absent), "{absent} leaked into: {stdout}");
    }
}

/// Exhaustion while interpreted `eval()` code runs reports through the same path: the stream, the
/// blank line, the limit and exit status match.
#[test]
fn test_memory_exhausted_fatal_inside_eval_reports_the_same_way() {
    let source = r#"<?php
echo "before\n";
$code = $argc > 0 ? '$s = str_repeat("x", 3 * 1024 * 1024); echo "after\n";' : '';
eval($code);
"#;
    let (run, _) = run_exhausting("elephc_memfatal_eval", source);
    let stdout = String::from_utf8_lossy(&run.stdout);
    assert_eq!(run.status.code(), Some(255), "{stdout}");
    assert!(
        stdout.starts_with(
            "before\n\nFatal error: Allowed memory size of 2097152 bytes exhausted (tried to allocate "
        ),
        "{stdout}"
    );
    assert!(stdout.contains("\nStack trace:\n"), "{stdout}");
    assert!(stdout.trim_end().ends_with("{main}"), "{stdout}");
    assert!(!stdout.contains("after"), "{stdout}");
}

/// A concatenation is not a call, yet it exhausts the limit: the report names the line of the
/// concatenating statement, not the line of the earlier `strlen()` call. php 8.5 prints
/// `on line 5` for this program.
#[test]
fn test_memory_exhausted_fatal_locates_a_concatenation_loop() {
    let source = "<?php\necho strlen(\"warm\"), \"\\n\";\n$s = \"x\";\nfor ($i = 0; $i < 40; $i++) {\n    $s = $s . $s;\n}\necho \"not reached\\n\";\n";
    let (run, _) = run_exhausting("elephc_memfatal_concat", source);
    let stdout = String::from_utf8_lossy(&run.stdout);
    assert_eq!(run.status.code(), Some(255), "{stdout}");
    assert!(stdout.starts_with("4\n\nFatal error: Allowed memory size of 2097152 bytes"), "{stdout}");
    assert!(stdout.ends_with("/main.php on line 5\nStack trace:\n#0 {main}\n"), "{stdout}");
}

/// An array append past the limit is located at the appending statement (php: `on line 5`),
/// even though the last call site published before it is the `strlen()` on line 2.
#[test]
fn test_memory_exhausted_fatal_locates_an_array_append_loop() {
    let source = "<?php\necho strlen(\"warm\"), \"\\n\";\n$a = [];\nfor ($i = 0; $i < 100000000; $i++) {\n    $a[] = $i;\n}\necho \"not reached\\n\";\n";
    let (run, _) = run_exhausting("elephc_memfatal_append", source);
    let stdout = String::from_utf8_lossy(&run.stdout);
    assert_eq!(run.status.code(), Some(255), "{stdout}");
    assert!(stdout.ends_with("/main.php on line 5\nStack trace:\n#0 {main}\n"), "{stdout}");
}

/// Inside a function the concatenation line is the failing site and the caller's frame lists the
/// call line, as php prints `#0 file(12): build(40)` then `#1 {main}` for this program.
#[test]
fn test_memory_exhausted_fatal_locates_a_concatenation_inside_a_function() {
    let source = r#"<?php
function build($n) {
    $s = "x";
    for ($i = 0; $i < $n; $i++) {
        $s = $s . $s;
    }
    return $s;
}
function keep_readers() { throw new Exception("x"); }
try { if ($argc > 5) { keep_readers(); } } catch (Exception $e) {}
echo "go\n";
build(40);
"#;
    let (run, _) = run_exhausting("elephc_memfatal_concat_fn", source);
    let stdout = String::from_utf8_lossy(&run.stdout);
    assert_eq!(run.status.code(), Some(255), "{stdout}");
    assert!(stdout.contains("/main.php on line 5\nStack trace:\n#0 "), "{stdout}");
    assert!(stdout.contains("main.php(12): build(40)\n#1 {main}\n"), "{stdout}");
}
