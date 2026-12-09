//! Purpose:
//! End-to-end tests for php's `display_errors` semantics through the real CLI: the shipped
//! default displays runtime diagnostics on stdout like `php -n`, `--ini display_errors=...`
//! bakes another startup mode, and `ini_set()` / `ini_get()` / `ini_restore()` move and report
//! the same mode at run time.
//!
//! Called from:
//! - `cargo test --test display_errors_tests` through Rust's test harness.
//!
//! Key details:
//! - Every expected string was measured with `php -n -d display_errors=<mode>` on the same
//!   source. On stdout a diagnostic is a blank line, `Warning: <message> in <file> on line
//!   <n>`, a newline; on stderr php prints the same line without the blank line.
//! - Tests invoke the elephc CLI as a subprocess in an isolated temp dir. Host target only.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

static TEST_ID: AtomicUsize = AtomicUsize::new(0);

/// Creates an isolated temp dir unique across parallel test threads/processes.
fn make_test_dir(prefix: &str) -> PathBuf {
    let id = TEST_ID.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "{}_{}_{:?}_{}",
        prefix,
        std::process::id(),
        std::thread::current().id(),
        id
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// Resolves the elephc CLI binary path.
fn elephc_bin() -> String {
    std::env::var("CARGO_BIN_EXE_elephc").unwrap_or_else(|_| {
        let mut exe = std::env::current_exe().expect("failed to resolve current test binary");
        exe.pop();
        if exe.ends_with("deps") {
            exe.pop();
        }
        exe.join("elephc").to_string_lossy().into_owned()
    })
}

/// Compiles `source` with `extra` compiler flags, runs it, and returns `(stdout, stderr)` with
/// the temporary source path replaced by `FILE`.
fn compile_and_run(prefix: &str, source: &str, extra: &[&str]) -> (String, String) {
    let dir = make_test_dir(prefix);
    let php = dir.join("app.php");
    fs::write(&php, source).unwrap();
    let compile = Command::new(elephc_bin()).arg("build")
        .env("XDG_CACHE_HOME", dir.join("cache-root"))
        .current_dir(&dir)
        .args(extra)
        .arg(&php)
        .output()
        .expect("failed to spawn elephc");
    assert!(
        compile.status.success(),
        "elephc compile failed:\n{}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let run = Command::new(Path::new(&dir).join("app")).output().expect("run");
    assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
    let strip = |bytes: &[u8]| without_path(&String::from_utf8_lossy(bytes));
    (strip(&run.stdout), strip(&run.stderr))
}

/// Replaces the source path in php's ` in <file> on line <n>` tail with `FILE`.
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

const SWITCHING: &str = "<?php
$a = [];
echo '1:'; echo $a[1]; echo \"\\n\";
var_dump(ini_set('display_errors', 'stderr'));
echo '2:'; echo $a[2]; echo \"\\n\";
var_dump(ini_set('display_errors', '0'));
echo '3:'; echo $a[3]; echo \"\\n\";
var_dump(ini_set('display_errors', 'on'));
echo '4:'; echo $a[4]; echo \"\\n\";
var_dump(ini_get('display_errors'));
ini_set('display_errors', 'off');
echo '5:'; echo $a[5]; echo \"\\n\";
ini_restore('display_errors');
echo '6:'; echo $a[6]; echo \"\\n\";
";

/// The default is php CLI's `display_errors=1`: diagnostics on stdout, nothing on stderr, and
/// `ini_set()` switches stdout, stderr and off mid-script.
#[test]
fn ini_set_switches_display_errors_mid_script() {
    let (stdout, stderr) = compile_and_run("display_errors_switch", SWITCHING, &[]);
    assert_eq!(
        stdout,
        "1:\nWarning: Undefined array key 1 in FILE on line 3\n\nstring(1) \"1\"\n2:\nstring(6) \"stderr\"\n3:\nstring(1) \"0\"\n4:\nWarning: Undefined array key 4 in FILE on line 9\n\nstring(2) \"on\"\n5:\n6:\nWarning: Undefined array key 6 in FILE on line 14\n\n"
    );
    assert_eq!(stderr, "Warning: Undefined array key 2 in FILE on line 5\n");
}

/// The same program with the startup mode baked as stderr: `ini_restore()` returns to it.
#[test]
fn startup_mode_comes_from_the_ini_flag_and_ini_restore_returns_to_it() {
    let source = "<?php
$a = [];
echo 'A:'; echo $a[1]; echo \"\\n\";
ini_set('display_errors', '1');
echo 'B:'; echo $a[2]; echo \"\\n\";
ini_restore('display_errors');
echo 'C:'; echo $a[3]; echo \"\\n\";
var_dump(ini_get('display_errors'));
";
    let (stdout, stderr) =
        compile_and_run("display_errors_flag", source, &["--ini", "display_errors=stderr"]);
    assert_eq!(
        stdout,
        "A:\nB:\nWarning: Undefined array key 2 in FILE on line 5\n\nC:\nstring(6) \"stderr\"\n"
    );
    assert_eq!(
        stderr,
        "Warning: Undefined array key 1 in FILE on line 3\nWarning: Undefined array key 3 in FILE on line 7\n"
    );
}

/// `--ini display_errors=0` prints nothing at all, and `error_get_last()` still records.
#[test]
fn display_errors_off_from_the_flag_prints_nothing() {
    let source = "<?php
$a = [];
echo 'A:'; echo $a[1]; echo \"\\n\";
echo error_get_last()['message'], \"\\n\";
";
    let (stdout, stderr) =
        compile_and_run("display_errors_off", source, &["--ini", "display_errors=0"]);
    assert_eq!(stdout, "A:\nUndefined array key 1\n");
    assert_eq!(stderr, "");
}

/// php's numeric and textual spellings: any non-zero number other than 2 is stdout, 2 is
/// stderr, and the empty string is off.
#[test]
fn ini_set_display_errors_spellings() {
    let source = "<?php
$a = [];
ini_set('display_errors', '2'); echo $a[1];
ini_set('display_errors', '7'); echo $a[2];
ini_set('display_errors', 'stdout'); echo $a[3];
ini_set('display_errors', ''); echo $a[4];
echo \"end\\n\";
";
    let (stdout, stderr) = compile_and_run("display_errors_spellings", source, &[]);
    assert_eq!(
        stdout,
        "\nWarning: Undefined array key 2 in FILE on line 4\n\nWarning: Undefined array key 3 in FILE on line 5\nend\n"
    );
    assert_eq!(stderr, "Warning: Undefined array key 1 in FILE on line 3\n");
}

/// Setting or restoring an unrelated INI key never touches the display cell: after
/// `display_errors=stderr`, other directives leave diagnostics on stderr.
#[test]
fn ini_set_of_an_unrelated_key_leaves_the_display_mode_alone() {
    let source = "<?php
$a = [];
ini_set('display_errors', 'stderr');
ini_set('default_charset', 'UTF-8');
ini_set('max_input_vars', '2000');
ini_restore('default_charset');
ini_set('display_startup_errors', '1');
echo 'A:'; echo $a[1]; echo \"\\n\";
var_dump(ini_get('display_errors'));
";
    let (stdout, stderr) = compile_and_run("display_errors_unrelated", source, &[]);
    assert_eq!(stdout, "A:\nstring(6) \"stderr\"\n");
    assert_eq!(stderr, "Warning: Undefined array key 1 in FILE on line 8\n");
}

/// Compiles `source` with `extra` flags and runs it, returning `(stdout, stderr, exit code)` with
/// every spelling of the source path replaced by `FILE`. The program is expected to die with a
/// fatal error, so a non-zero exit is not a failure here.
fn compile_and_run_fatal(prefix: &str, source: &str, extra: &[&str]) -> (String, String, i32) {
    let dir = make_test_dir(prefix);
    let php = dir.join("app.php");
    fs::write(&php, source).unwrap();
    let compile = Command::new(elephc_bin()).arg("build")
        .env("XDG_CACHE_HOME", dir.join("cache-root"))
        .current_dir(&dir)
        .args(extra)
        .arg(&php)
        .output()
        .expect("failed to spawn elephc");
    assert!(
        compile.status.success(),
        "elephc compile failed:\n{}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let run = Command::new(Path::new(&dir).join("app")).output().expect("run");
    // The canonical spelling first: it contains the plain one on macOS (`/private/var/...`).
    let spellings = [fs::canonicalize(&php).unwrap().display().to_string(), php.display().to_string()];
    let strip = |bytes: &[u8]| {
        let mut text = String::from_utf8_lossy(bytes).into_owned();
        for spelling in &spellings {
            text = text.replace(spelling.as_str(), "FILE");
        }
        text
    };
    (strip(&run.stdout), strip(&run.stderr), run.status.code().unwrap_or(-1))
}

const UNCAUGHT: &str = "<?php
function f($x) { throw new RuntimeException(\"boom\"); }
echo \"before\\n\";
f(1);
echo \"after\\n\";
";

const UNCAUGHT_REPORT: &str = "Fatal error: Uncaught RuntimeException: boom in FILE:2
Stack trace:
#0 FILE(4): f(1)
#1 {main}
  thrown in FILE on line 2
";

/// An uncaught exception is displayed on stdout by default, behind php's blank line, like
/// `php -n`; the program exits 255.
#[test]
fn uncaught_exception_is_displayed_on_stdout_by_default() {
    let (stdout, stderr, code) = compile_and_run_fatal("display_errors_fatal_stdout", UNCAUGHT, &[]);
    assert_eq!(stdout, format!("before\n\n{UNCAUGHT_REPORT}"));
    assert_eq!(stderr, "");
    assert_eq!(code, 255);
}

/// `display_errors=stderr` sends the same report to stderr without the blank line; stdout keeps
/// only the program's own output.
#[test]
fn uncaught_exception_follows_display_errors_stderr() {
    let (stdout, stderr, code) = compile_and_run_fatal(
        "display_errors_fatal_stderr",
        UNCAUGHT,
        &["--ini", "display_errors=stderr"],
    );
    assert_eq!(stdout, "before\n");
    assert_eq!(stderr, UNCAUGHT_REPORT);
    assert_eq!(code, 255);
}

/// `display_errors=0` displays nothing on either stream (php -n has no `log_errors`), and the
/// exit status is still 255.
#[test]
fn uncaught_exception_follows_display_errors_off() {
    let (stdout, stderr, code) =
        compile_and_run_fatal("display_errors_fatal_off", UNCAUGHT, &["--ini", "display_errors=0"]);
    assert_eq!(stdout, "before\n");
    assert_eq!(stderr, "");
    assert_eq!(code, 255);
}

/// The mode switched at run time with `ini_set()` decides where the fatal goes, and output still
/// sitting in an `ob_start()` buffer precedes the stdout report like in php.
#[test]
fn uncaught_exception_follows_ini_set_and_flushes_output_buffers_first() {
    let source = "<?php
ob_start();
echo \"buffered\\n\";
ini_set('display_errors', 'stderr');
throw new LogicException(\"inner\");
";
    let (stdout, stderr, code) = compile_and_run_fatal("display_errors_fatal_ini_set", source, &[]);
    assert_eq!(stdout, "buffered\n");
    assert_eq!(
        stderr,
        "Fatal error: Uncaught LogicException: inner in FILE:5\nStack trace:\n#0 {main}\n  thrown in FILE on line 5\n"
    );
    assert_eq!(code, 255);
    let source = "<?php
ob_start();
echo \"buffered\\n\";
throw new LogicException(\"inner\");
";
    let (stdout, stderr, code) = compile_and_run_fatal("display_errors_fatal_ob", source, &[]);
    assert_eq!(
        stdout,
        "buffered\n\nFatal error: Uncaught LogicException: inner in FILE:4\nStack trace:\n#0 {main}\n  thrown in FILE on line 4\n"
    );
    assert_eq!(stderr, "");
    assert_eq!(code, 255);
}

/// An error raised by the runtime itself (here `intdiv()`'s `DivisionByZeroError`, which takes
/// the shared static-throw path and not the user `throw` one) follows the same three modes. The
/// trace block is not compared: php lists the internal `intdiv(1, 0)` frame, elephc does not.
#[test]
fn runtime_raised_error_follows_the_three_display_modes() {
    let source = "<?php
echo \"x\\n\";
$d = (int) ($argv[1] ?? 0);
echo intdiv(1, $d);
";
    let head = "Fatal error: Uncaught DivisionByZeroError: Division by zero in FILE:4\nStack trace:\n";
    let (stdout, stderr, code) = compile_and_run_fatal("display_errors_fatal_rt_default", source, &[]);
    assert!(stdout.starts_with(&format!("x\n\n{head}")), "{stdout}");
    assert_eq!((stderr.as_str(), code), ("", 255));
    let (stdout, stderr, code) = compile_and_run_fatal(
        "display_errors_fatal_rt_stderr",
        source,
        &["--ini", "display_errors=stderr"],
    );
    assert_eq!(stdout, "x\n");
    assert!(stderr.starts_with(head), "{stderr}");
    assert_eq!(code, 255);
    let (stdout, stderr, code) =
        compile_and_run_fatal("display_errors_fatal_rt_off", source, &["--ini", "display_errors=0"]);
    assert_eq!((stdout.as_str(), stderr.as_str(), code), ("x\n", "", 255));
}

/// A call to an undefined function is an uncaught `Error` in php; it follows the three display
/// modes like any other fatal.
#[test]
fn undefined_function_call_follows_the_three_display_modes() {
    let source = "<?php
echo \"x\\n\";
$f = $argv[1] ?? 'nope_fn';
$f();
";
    let report = "Fatal error: Uncaught Error: Call to undefined function nope_fn() in FILE:4\nStack trace:\n#0 {main}\n  thrown in FILE on line 4\n";
    let (stdout, stderr, code) = compile_and_run_fatal("display_errors_undef_default", source, &[]);
    assert_eq!(stdout, format!("x\n\n{report}"));
    assert_eq!((stderr.as_str(), code), ("", 255));
    let (stdout, stderr, code) = compile_and_run_fatal(
        "display_errors_undef_stderr",
        source,
        &["--ini", "display_errors=stderr"],
    );
    assert_eq!((stdout.as_str(), stderr.as_str(), code), ("x\n", report, 255));
    let (stdout, stderr, code) =
        compile_and_run_fatal("display_errors_undef_off", source, &["--ini", "display_errors=0"]);
    assert_eq!((stdout.as_str(), stderr.as_str(), code), ("x\n", "", 255));
}

/// The fatals that strike with almost no stack or memory left (call-stack overflow, memory
/// exhaustion) are written straight to the descriptor the display mode names: stdout behind
/// php's blank line by default, stderr without it for `stderr`, nowhere for `0`. The wording
/// is elephc's (php's byte counts differ), so only the routing and the shared prefix are pinned.
#[test]
fn resource_exhaustion_fatals_follow_the_three_display_modes() {
    let cases = [
        (
            "<?php\nfunction f($n) { return f($n + 1) + 1; }\necho \"x\\n\";\necho f(0);\n",
            "Fatal error: Uncaught Error: Maximum call stack size of ",
        ),
        (
            "<?php\necho \"x\\n\";\n$a = array_fill(0, 2147483647, 7);\necho count($a);\n",
            "Fatal error: Allowed memory size of ",
        ),
    ];
    for (index, (source, head)) in cases.iter().enumerate() {
        let (stdout, stderr, code) =
            compile_and_run_fatal(&format!("display_errors_exhaust_default_{index}"), source, &[]);
        assert!(stdout.starts_with(&format!("x\n\n{head}")), "{stdout}");
        assert_eq!((stderr.as_str(), code), ("", 255));
        let (stdout, stderr, code) = compile_and_run_fatal(
            &format!("display_errors_exhaust_stderr_{index}"),
            source,
            &["--ini", "display_errors=stderr"],
        );
        assert_eq!((stdout.as_str(), code), ("x\n", 255));
        assert!(stderr.starts_with(head), "{stderr}");
        let (stdout, stderr, code) = compile_and_run_fatal(
            &format!("display_errors_exhaust_off_{index}"),
            source,
            &["--ini", "display_errors=0"],
        );
        assert_eq!((stdout.as_str(), stderr.as_str(), code), ("x\n", "", 255));
    }
}

/// The whole shape of the two reports against php 8.5's (`php -n`):
///
/// ```text
/// Fatal error: Allowed memory size of 4194304 bytes exhausted (tried to allocate 200000000032 bytes) in FILE on line 3
/// Stack trace:
/// #0 {main}
///
/// Fatal error: Uncaught Error: Maximum call stack size of 8339456 bytes (zend.max_allowed_stack_size - zend.reserved_stack_size) reached. Infinite recursion? in FILE:3
/// Stack trace:
/// #0 {main}
///   thrown in FILE on line 3
/// ```
///
/// The byte counts depend on the limits (heap size, `ulimit -s`) and the trace lists no frames
/// where php lists thousands, so the numbers are parsed and only their form is pinned.
#[test]
fn resource_exhaustion_fatals_carry_php_wording_and_location() {
    let digits = |text: &str| text.chars().take_while(char::is_ascii_digit).count();
    let stack = "<?php\necho \"x\\n\";\nfunction f($n) {\n    return f($n + 1) + 1;\n}\necho f(0);\n";
    let (stdout, _, code) = compile_and_run_fatal("display_errors_stack_shape", stack, &[]);
    assert_eq!(code, 255);
    let rest = stdout
        .strip_prefix("x\n\nFatal error: Uncaught Error: Maximum call stack size of ")
        .unwrap_or_else(|| panic!("{stdout}"));
    let width = digits(rest);
    assert!(width >= 6, "{stdout}");
    assert_eq!(
        &rest[width..],
        " bytes (zend.max_allowed_stack_size - zend.reserved_stack_size) reached. Infinite recursion? in FILE:4\nStack trace:\n#0 {main}\n  thrown in FILE on line 4\n"
    );
    let memory = "<?php\necho \"x\\n\";\n$a = array_fill(0, 2147483647, 7);\n";
    let (stdout, _, code) = compile_and_run_fatal("display_errors_memory_shape", memory, &[]);
    assert_eq!(code, 255);
    let rest = stdout
        .strip_prefix("x\n\nFatal error: Allowed memory size of ")
        .unwrap_or_else(|| panic!("{stdout}"));
    let width = digits(rest);
    assert!(width >= 6, "{stdout}");
    let rest = rest[width..]
        .strip_prefix(" bytes exhausted (tried to allocate ")
        .unwrap_or_else(|| panic!("{stdout}"));
    let width = digits(rest);
    assert!(width >= 1, "{stdout}");
    assert_eq!(&rest[width..], " bytes) in FILE on line 3\nStack trace:\n#0 {main}\n");
}

/// The compiler's internal helper frame never shows in `getTraceAsString()` / `getTrace()`.
#[test]
fn internal_helper_frames_are_hidden_from_exception_traces() {
    let source = "<?php
$f = $argv[1] ?? 'nope_fn';
try { $f(); } catch (Error $e) {
    echo $e->getTraceAsString(), \"\\n\", count($e->getTrace()), \"\\n\";
}
";
    let (stdout, stderr, code) = compile_and_run_fatal("display_errors_hidden_frames", source, &[]);
    assert_eq!((stdout.as_str(), stderr.as_str(), code), ("#0 {main}\n0\n", "", 0));
}

/// The malformed-unserialize warning names its location once, as php prints it: the warning text
/// itself carries no ` in FILE on line N`, warning dispatch appends it from the raise site.
#[test]
fn unserialize_warning_names_its_location_once() {
    let source = "<?php
var_dump(unserialize('a:1:{'));
";
    let (stdout, stderr) = compile_and_run("display_errors_unserialize", source, &[]);
    assert_eq!(
        stdout,
        "\nWarning: unserialize(): Error at offset 5 of 5 bytes in FILE on line 2\nbool(false)\n"
    );
    assert_eq!(stderr, "");
}
