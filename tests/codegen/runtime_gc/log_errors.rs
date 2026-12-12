//! Purpose:
//! End-to-end coverage for the `log_errors` and `error_log` ini settings: php's log line
//! (`PHP Fatal error:  ...`) goes to stderr independently of `display_errors`, or to the file
//! `error_log` names with php's timestamp, for fatals, warnings, notices and deprecations, set
//! at compile time (`--ini`) or at run time (`ini_set` / `ini_restore`).
//!
//! Called from:
//! - `tests/codegen/runtime_gc.rs` in the codegen integration test suite.
//!
//! Key details:
//! - The fixtures read the RAW stdout and stderr separately. References were measured with
//!   `php -n -d display_errors=<0|1|stderr> -d log_errors=<0|1> file.php` on php 8.5: the log line
//!   has the `PHP ` prefix, two spaces after the colon and no leading blank line; with
//!   `display_errors=stderr` the log copy precedes the display copy; `error_log=<path>` appends
//!   `[12-Dec-2026 13:12:39 UTC] ` in front of every message.
//! - The `{DIR}` placeholder in a source or an ini value is replaced by the fixture directory.

use crate::support::*;

/// What one compiled-and-run fixture produced.
struct Run {
    /// Raw standard output.
    stdout: String,
    /// Raw standard error.
    stderr: String,
    /// Exit status.
    code: Option<i32>,
    /// The fixture directory (removed after the run, kept for message assertions).
    dir: std::path::PathBuf,
}

/// Compiles `source` with the given `--ini` options (after `{DIR}` substitution), runs it, and
/// returns its raw streams plus the content of `log_file` (relative to the directory) when given.
fn run(prefix: &str, source: &str, ini: &[&str], log_file: Option<&str>) -> (Run, Option<String>) {
    // The compiler reports canonical paths (macOS temp dirs sit behind the /var symlink).
    let dir = make_cli_test_dir(prefix).canonicalize().unwrap();
    let php_path = dir.join("main.php");
    let dir_text = dir.to_string_lossy().into_owned();
    fs::write(&php_path, source.replace("{DIR}", &dir_text)).unwrap();
    let mut command = elephc_cli_command(&dir);
    for option in ini {
        command.args(["--ini", &option.replace("{DIR}", &dir_text)]);
    }
    let compile = command.arg(&php_path).output().unwrap();
    assert!(compile.status.success(), "{}", String::from_utf8_lossy(&compile.stderr));
    let run = run_binary(&dir.join("main"), &dir);
    let logged = log_file.and_then(|name| fs::read_to_string(dir.join(name)).ok());
    fs::remove_dir_all(&dir).unwrap();
    let result = Run {
        stdout: String::from_utf8_lossy(&run.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&run.stderr).into_owned(),
        code: run.status.code(),
        dir,
    };
    (result, logged)
}

/// An uncaught exception thrown at a known line, after one ordinary line of output.
const UNCAUGHT: &str = "<?php\necho \"before\\n\";\nthrow new RuntimeException(\"boom\");\n";

/// The log line php writes for [`UNCAUGHT`], with the fixture directory substituted.
fn uncaught_log_line(dir: &std::path::Path) -> String {
    let file = dir.join("main.php").to_string_lossy().into_owned();
    format!(
        "PHP Fatal error:  Uncaught RuntimeException: boom in {file}:3\nStack trace:\n#0 {{main}}\n  thrown in {file} on line 3\n"
    )
}

/// Returns whether `text` begins with php's `[d-M-Y H:i:s UTC] ` timestamp.
fn has_timestamp_prefix(text: &str) -> bool {
    // `#` is a digit, `A` an uppercase letter, `a` a lowercase letter; anything else is literal.
    let shape = b"[##-Aaa-#### ##:##:## UTC] ";
    let bytes = text.as_bytes();
    bytes.len() > shape.len()
        && shape.iter().enumerate().all(|(index, pattern)| match pattern {
            b'#' => bytes[index].is_ascii_digit(),
            b'A' => bytes[index].is_ascii_uppercase(),
            b'a' => bytes[index].is_ascii_lowercase(),
            other => bytes[index] == *other,
        })
}

/// Every display_errors x log_errors combination of an uncaught exception matches php's table.
#[test]
fn test_uncaught_fatal_log_errors_table() {
    for display in ["0", "1", "stderr"] {
        for log in ["0", "1"] {
            let (run, _) = run(
                &format!("elephc_log_table_{display}_{log}"),
                UNCAUGHT,
                &[&format!("display_errors={display}"), &format!("log_errors={log}")],
                None,
            );
            let label = format!("display_errors={display} log_errors={log}");
            assert_eq!(run.code, Some(255), "{label}");
            let log_line = uncaught_log_line(&run.dir);
            let display_marker = "Fatal error: Uncaught RuntimeException: boom in ";
            assert_eq!(run.stdout.contains(display_marker), display == "1", "{label}: stdout={:?}", run.stdout);
            assert_eq!(run.stderr.contains(&log_line), log == "1", "{label}: stderr={:?}", run.stderr);
            assert_eq!(run.stderr.contains(display_marker), display == "stderr", "{label}: stderr={:?}", run.stderr);
            if log == "0" && display != "stderr" {
                assert_eq!(run.stderr, "", "{label}");
            }
            if display != "1" {
                assert_eq!(run.stdout, "before\n", "{label}");
            }
            if display == "stderr" && log == "1" {
                // php writes the log copy first, then the display copy.
                assert!(run.stderr.starts_with(&log_line), "{label}: {:?}", run.stderr);
                assert!(run.stderr.ends_with(&format!(
                    "Fatal error: Uncaught RuntimeException: boom in {0}:3\nStack trace:\n#0 {{main}}\n  thrown in {0} on line 3\n",
                    run.dir.join("main.php").display()
                )), "{label}: {:?}", run.stderr);
            }
        }
    }
}

/// `ini_set('log_errors', ...)` at run time switches the fatal's log copy on and off.
#[test]
fn test_uncaught_fatal_log_errors_set_at_run_time() {
    let source = "<?php\nini_set('display_errors', '0');\nini_set('log_errors', '1');\nthrow new RuntimeException(\"boom\");\n";
    let (on, _) = run("elephc_log_rt_on", source, &[], None);
    assert_eq!(on.code, Some(255));
    assert_eq!(on.stdout, "");
    assert!(on.stderr.starts_with("PHP Fatal error:  Uncaught RuntimeException: boom in "), "{:?}", on.stderr);
    let off_source = source.replace("'log_errors', '1'", "'log_errors', 'off'");
    let (off, _) = run("elephc_log_rt_off", &off_source, &[], None);
    assert_eq!((off.stdout.as_str(), off.stderr.as_str()), ("", ""));
}

/// A memory-exhausted fatal and a synthesised error are logged with the `PHP Fatal error:  ` label.
#[test]
fn test_memory_and_synthesised_fatals_are_logged() {
    let memory = "<?php\necho \"before\\n\";\n$s = str_repeat(\"x\", 3 * 1024 * 1024);\n";
    let (run_memory, _) = run(
        "elephc_log_memory",
        memory,
        &["memory_limit=2M", "display_errors=0", "log_errors=1"],
        None,
    );
    assert_eq!(run_memory.code, Some(255));
    assert_eq!(run_memory.stdout, "before\n");
    assert!(
        run_memory.stderr.starts_with("PHP Fatal error:  Allowed memory size of 2097152 bytes exhausted"),
        "{:?}",
        run_memory.stderr
    );
    assert!(run_memory.stderr.contains("\nStack trace:\n#0 "), "{:?}", run_memory.stderr);
    assert!(run_memory.stderr.ends_with("{main}\n"), "{:?}", run_memory.stderr);
    let synthesised = "<?php\necho intdiv($argc, 0);\n";
    let (run_synth, _) = run("elephc_log_synth", synthesised, &["display_errors=0", "log_errors=1"], None);
    assert_eq!(run_synth.code, Some(255));
    assert_eq!(run_synth.stdout, "");
    assert!(
        run_synth.stderr.starts_with("PHP Fatal error:  Uncaught DivisionByZeroError: Division by zero"),
        "{:?}",
        run_synth.stderr
    );
}

/// Warnings, notices and deprecations are logged in order, each with its own label.
#[test]
fn test_warning_notice_deprecated_are_logged() {
    let source = "<?php\necho $u;\ntrigger_error(\"note\", E_USER_NOTICE);\ntrigger_error(\"dep\", E_USER_DEPRECATED);\necho \"done\\n\";\n";
    let (logged, _) = run("elephc_log_levels", source, &["display_errors=0", "log_errors=1"], None);
    assert_eq!(logged.code, Some(0));
    assert_eq!(logged.stdout, "done\n");
    let file = logged.dir.join("main.php").to_string_lossy().into_owned();
    assert_eq!(
        logged.stderr,
        format!(
            "PHP Warning:  Undefined variable $u in {file} on line 2\nPHP Notice:  note in {file} on line 3\nPHP Deprecated:  dep in {file} on line 4\n"
        )
    );
    let (both, _) = run("elephc_log_levels_both", source, &["display_errors=1", "log_errors=1"], None);
    assert!(both.stdout.contains("\nWarning: Undefined variable $u in "), "{:?}", both.stdout);
    assert!(both.stdout.ends_with("done\n"), "{:?}", both.stdout);
    assert!(both.stderr.starts_with("PHP Warning:  Undefined variable $u in "), "{:?}", both.stderr);
    let (to_stderr, _) = run("elephc_log_levels_stderr", source, &["display_errors=stderr", "log_errors=1"], None);
    assert_eq!(to_stderr.stdout, "done\n");
    // php writes each log line before its display copy.
    let file = to_stderr.dir.join("main.php").to_string_lossy().into_owned();
    let expected = format!(
        "PHP Warning:  Undefined variable $u in {file} on line 2\n\nWarning: Undefined variable $u in {file} on line 2\n"
    );
    assert!(to_stderr.stderr.starts_with(&expected), "{:?}", to_stderr.stderr);
    let (silenced, _) = run("elephc_log_levels_off", source, &["display_errors=0", "log_errors=0"], None);
    assert_eq!((silenced.stdout.as_str(), silenced.stderr.as_str()), ("done\n", ""));
}

/// `@` and `error_reporting()` silence the log exactly like the display copy.
#[test]
fn test_suppressed_diagnostics_are_not_logged() {
    let source = "<?php\necho @$a;\nerror_reporting(E_ALL & ~E_WARNING);\necho $b;\necho \"done\\n\";\n";
    let (silenced, _) = run("elephc_log_suppressed", source, &["display_errors=0", "log_errors=1"], None);
    assert_eq!((silenced.stdout.as_str(), silenced.stderr.as_str()), ("done\n", ""));
}

/// `error_log=<path>` appends php's timestamped lines to the file and keeps stderr clean.
#[test]
fn test_error_log_file_target_has_timestamp_and_appends() {
    let (file_run, logged) = run(
        "elephc_log_file",
        "<?php\necho $u;\necho \"before\\n\";\nthrow new RuntimeException(\"boom\");\n",
        &["display_errors=0", "log_errors=1", "error_log={DIR}/php.log"],
        Some("php.log"),
    );
    assert_eq!(file_run.code, Some(255));
    assert_eq!((file_run.stdout.as_str(), file_run.stderr.as_str()), ("before\n", ""));
    let logged = logged.expect("the log file must exist");
    let lines: Vec<&str> = logged.lines().collect();
    assert!(lines.len() >= 5, "{logged:?}");
    assert!(has_timestamp_prefix(lines[0]), "{logged:?}");
    assert!(lines[0].contains("] PHP Warning:  Undefined variable $u in "), "{logged:?}");
    assert!(has_timestamp_prefix(lines[1]), "{logged:?}");
    assert!(lines[1].contains("] PHP Fatal error:  Uncaught RuntimeException: boom in "), "{logged:?}");
    // Only the first line of a message carries the timestamp.
    assert_eq!(lines[2], "Stack trace:", "{logged:?}");
    assert!(logged.ends_with(&format!("  thrown in {} on line 4\n", file_run.dir.join("main.php").display())), "{logged:?}");
}

/// `ini_set('error_log', path)` and `ini_restore('error_log')` move the destination at run time.
#[test]
fn test_error_log_set_and_restored_at_run_time() {
    let source = "<?php\nvar_dump(ini_get('log_errors'), ini_get('error_log'));\nvar_dump(ini_set('log_errors', 'on'));\nini_set('display_errors', '0');\nvar_dump(ini_set('error_log', '{DIR}/rt.log'));\necho $first;\ntrigger_error(\"dep\", E_USER_DEPRECATED);\nini_restore('error_log');\necho $second;\nini_set('log_errors', '0');\necho $third;\necho \"end\\n\";\n";
    let (run, logged) = run("elephc_log_runtime", source, &[], Some("rt.log"));
    assert_eq!(run.code, Some(0));
    assert_eq!(
        run.stdout,
        "string(1) \"0\"\nstring(0) \"\"\nstring(1) \"0\"\nstring(0) \"\"\nend\n"
    );
    let file = run.dir.join("main.php").to_string_lossy().into_owned();
    // After the restore the destination is stderr again; after log_errors=0 nothing is logged.
    assert_eq!(run.stderr, format!("PHP Warning:  Undefined variable $second in {file} on line 9\n"));
    let logged = logged.expect("the log file must exist");
    let lines: Vec<&str> = logged.lines().collect();
    assert_eq!(lines.len(), 2, "{logged:?}");
    assert!(has_timestamp_prefix(lines[0]) && lines[0].ends_with(&format!("PHP Warning:  Undefined variable $first in {file} on line 6")), "{logged:?}");
    assert!(has_timestamp_prefix(lines[1]) && lines[1].ends_with(&format!("PHP Deprecated:  dep in {file} on line 7")), "{logged:?}");
}

/// `log_errors` and `error_log` answer `ini_get()` with their compiled values.
#[test]
fn test_log_errors_ini_get_reports_compiled_values() {
    let source = "<?php\nvar_dump(ini_get('log_errors'), ini_get('error_log'));\n";
    let (run, _) = run(
        "elephc_log_ini_get",
        source,
        &["log_errors=1", "error_log={DIR}/x.log", "display_errors=0"],
        None,
    );
    assert_eq!(
        run.stdout,
        format!("string(1) \"1\"\nstring({}) \"{}/x.log\"\n", run.dir.to_string_lossy().len() + 6, run.dir.to_string_lossy())
    );
}

/// An eval()'d warning is logged through the same sink.
#[test]
fn test_eval_diagnostics_are_logged() {
    let source = "<?php\nini_set('display_errors', '0');\nini_set('log_errors', '1');\neval('echo $inside;');\necho \"done\\n\";\n";
    let (run, _) = run("elephc_log_eval", source, &[], None);
    assert_eq!(run.stdout, "done\n");
    assert!(run.stderr.starts_with("PHP Warning:  Undefined variable $inside in "), "{:?}", run.stderr);
}

/// A newline inside a message (or ending it) does not end the log record early: each of the
/// three records matches php's byte for byte, including the lone-newline message.
#[test]
fn test_log_message_containing_newlines_is_one_record() {
    let source = "<?php\ntrigger_error(\"a\\nb\", E_USER_WARNING);\ntrigger_error(\"c\\n\", E_USER_NOTICE);\ntrigger_error(\"\\n\", E_USER_NOTICE);\necho \"done\\n\";\n";
    let (logged, _) = run("elephc_log_newlines", source, &["display_errors=0", "log_errors=1"], None);
    let file = logged.dir.join("main.php").to_string_lossy().into_owned();
    assert_eq!(logged.stdout, "done\n");
    assert_eq!(
        logged.stderr,
        format!(
            "PHP Warning:  a\nb in {file} on line 2\nPHP Notice:  c\n in {file} on line 3\nPHP Notice:  \n in {file} on line 4\n"
        )
    );
    let (shown, _) = run("elephc_log_newlines_display", source, &["display_errors=1", "log_errors=1"], None);
    let file = shown.dir.join("main.php").to_string_lossy().into_owned();
    assert!(
        shown.stdout.starts_with(&format!("\nWarning: a\nb in {file} on line 2\n\nNotice: c\n in {file} on line 3\n")),
        "{:?}",
        shown.stdout
    );
}

/// Messages past the old 4 KiB (warning) and 64 KiB (fatal) buffers are logged whole, like php.
#[test]
fn test_large_messages_are_logged_without_truncation() {
    let warning = "<?php\ntrigger_error(str_repeat(\"w\", 10000), E_USER_WARNING);\necho \"done\\n\";\n";
    let (run_warning, _) = run("elephc_log_big_warning", warning, &["display_errors=0", "log_errors=1"], None);
    let file = run_warning.dir.join("main.php").to_string_lossy().into_owned();
    assert_eq!(
        run_warning.stderr,
        format!("PHP Warning:  {} in {file} on line 2\n", "w".repeat(10_000))
    );
    let fatal = "<?php\nthrow new Exception(str_repeat(\"f\", 100000));\n";
    let (run_fatal, _) = run("elephc_log_big_fatal", fatal, &["display_errors=0", "log_errors=1"], None);
    let file = run_fatal.dir.join("main.php").to_string_lossy().into_owned();
    assert_eq!(
        run_fatal.stderr,
        format!(
            "PHP Fatal error:  Uncaught Exception: {} in {file}:2\nStack trace:\n#0 {{main}}\n  thrown in {file} on line 2\n",
            "f".repeat(100_000)
        )
    );
}

/// `ini_restore('display_errors')` republishes the compiled display mode like `ini_set` does.
#[test]
fn test_ini_restore_display_errors_republishes_the_runtime_mode() {
    let source = "<?php\nini_set('display_errors', '0');\necho $a;\nini_restore('display_errors');\necho $b;\necho \"end\\n\";\n";
    let (restored, _) = run("elephc_log_restore_display", source, &["display_errors=1"], None);
    let file = restored.dir.join("main.php").to_string_lossy().into_owned();
    assert_eq!(
        restored.stdout,
        format!("\nWarning: Undefined variable $b in {file} on line 5\nend\n")
    );
    assert_eq!(restored.stderr, "");
}
