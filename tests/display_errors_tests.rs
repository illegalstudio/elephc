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
    let compile = Command::new(elephc_bin())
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
