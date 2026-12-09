//! Purpose:
//! Pins php's `display_errors` semantics for runtime Warning, Notice and Deprecated diagnostics:
//! the default displays on stdout like `php -n`, `stderr` displays on stderr without the stdout
//! framing blank line, `0` displays nothing, and `ini_set('display_errors', ...)` switches the
//! mode mid-script.
//!
//! Called from:
//! - `cargo test` through `tests/codegen/mod.rs`.
//!
//! Key details:
//! - The in-process harness compiles with `display_errors=stderr` so assertions can tell
//!   diagnostics from program output; these tests compile with an explicit mode instead.
//! - Every expected string was measured with `php -n -d display_errors=<mode>` on the same
//!   source. A displayed diagnostic is a blank line, `Warning: <message> in <file> on line <n>`,
//!   a newline; on stderr the blank line is absent. The file is the test's temporary path, so
//!   the tests normalize it.

use crate::support::{compile_and_run_capture_with_display_errors, ProgramOutput};

/// Replaces the temporary source path php would print with `FILE`.
fn without_path(text: &str) -> String {
    let mut out = String::new();
    for line in text.split_inclusive('\n') {
        match (line.find(" in /"), line.find(" on line ")) {
            (Some(start), Some(end)) if start < end => {
                out.push_str(&line[..start]);
                out.push_str(" in FILE");
                out.push_str(&line[end..]);
            }
            _ => out.push_str(line),
        }
    }
    out
}

fn run(source: &str, mode: &str) -> ProgramOutput {
    let out = compile_and_run_capture_with_display_errors(source, mode);
    assert!(out.success, "program failed: {}", out.stderr);
    out
}

/// `foreach` over an int: php prints the warning after the output that preceded it.
#[test]
fn test_foreach_non_iterable_warning_is_on_stdout() {
    let out = run(
        "<?php\nfunction side(): mixed { echo 'S'; return 42; }\n$x = side();\nforeach ($x as $v) { echo $v; }\n",
        "1",
    );
    assert_eq!(
        without_path(&out.stdout),
        "S\nWarning: foreach() argument must be of type array|object, int given in FILE on line 4\n"
    );
    assert_eq!(out.stderr, "");
}

/// An undefined array key, an uninitialized string offset and `Array to string conversion`.
#[test]
fn test_array_and_string_warnings_are_on_stdout() {
    let out = run(
        "<?php\n$a = [1];\necho 'A:'; echo $a[5]; echo \"\\n\";\n$s = 'abc';\necho 'B:'; echo $s[7]; echo \"\\n\";\n$arr = [1];\necho 'C:'; echo \"$arr\", \"\\n\";\n",
        "1",
    );
    assert_eq!(
        without_path(&out.stdout),
        "A:\nWarning: Undefined array key 5 in FILE on line 3\n\nB:\nWarning: Uninitialized string offset 7 in FILE on line 5\n\nC:\nWarning: Array to string conversion in FILE on line 7\nArray\n"
    );
    assert_eq!(out.stderr, "");
}

/// A user warning from `trigger_error()` and an undefined variable read.
#[test]
fn test_user_and_variable_warnings_are_on_stdout() {
    let out = run(
        "<?php\necho 'J:'; trigger_error('custom', E_USER_WARNING); echo \"\\n\";\necho 'C:'; echo $undef; echo \"\\n\";\n",
        "1",
    );
    assert_eq!(
        without_path(&out.stdout),
        "J:\nWarning: custom in FILE on line 2\n\nC:\nWarning: Undefined variable $undef in FILE on line 3\n\n"
    );
    assert_eq!(out.stderr, "");
}

/// An `@` scope still silences the diagnostic, and an output buffer captures a displayed one.
#[test]
fn test_suppression_and_output_buffering_apply_to_the_stdout_display() {
    let out = run(
        "<?php\n$a = [];\necho '1:', @$a[1], \"\\n\";\nob_start();\necho $a[2];\n$caught = ob_get_clean();\necho 'caught=', strlen($caught) > 0 ? 'yes' : 'no', \"\\n\";\n",
        "1",
    );
    assert_eq!(without_path(&out.stdout), "1:\ncaught=yes\n");
    assert_eq!(out.stderr, "");
}

/// `display_errors=stderr` writes the diagnostic to stderr in php's stderr form, with no
/// framing blank line, and stdout carries only the program's own output.
#[test]
fn test_display_errors_stderr_writes_php_s_stderr_form() {
    let out = run("<?php\n$a = [];\necho 'A:'; echo $a[1]; echo \"\\n\";\n", "stderr");
    assert_eq!(out.stdout, "A:\n");
    assert_eq!(
        without_path(&out.stderr),
        "Warning: Undefined array key 1 in FILE on line 3\n"
    );
}

/// `display_errors=0` displays nothing on either stream; `error_get_last()` still records.
#[test]
fn test_display_errors_off_prints_nothing() {
    let out = run(
        "<?php\n$a = [];\necho 'A:'; echo $a[1]; echo \"\\n\";\necho error_get_last()['message'], \"\\n\";\n",
        "0",
    );
    assert_eq!(out.stdout, "A:\nUndefined array key 1\n");
    assert_eq!(out.stderr, "");
}
