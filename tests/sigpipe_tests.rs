//! Purpose:
//! End-to-end tests for broken-pipe behavior: compiled executables ignore `SIGPIPE` like
//! the PHP CLI, so a write to a closed pipe reports `EPIPE` instead of killing the program.
//!
//! Called from:
//! - `cargo test --test integration sigpipe_tests::` through Rust's test harness.
//!
//! Key details:
//! - Tests invoke the elephc CLI (`CARGO_BIN_EXE_elephc`) in an isolated temp dir and run
//!   the executable with its stdout connected to a pipe the test closes. Rust's `Command`
//!   resets `SIGPIPE` to `SIG_DFL` in the child, so the program starts with the default
//!   disposition a shell gives it, and only its own entry code can ignore the signal.
//! - Expected output comes from PHP 8.5 (`php -d display_errors=stderr -d log_errors=0`).
//!   elephc writes every diagnostic to stderr with the leading newline PHP's display path
//!   prints, so each notice line here starts with `\n`.
//! - Unix-only: the scenarios use pipes, `sh`, `yes`, and `head`.

use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

static TEST_ID: AtomicUsize = AtomicUsize::new(0);

/// Creates an isolated temp dir unique across parallel test threads/processes.
fn make_test_dir(prefix: &str) -> PathBuf {
    let id = TEST_ID.fetch_add(1, Ordering::SeqCst);
    let tid = std::thread::current().id();
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("{}_{}_{:?}_{}", prefix, pid, tid, id));
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// Resolves the elephc CLI binary path (cargo env var, fallback next to the test binary).
fn elephc_bin() -> String {
    std::env::var("CARGO_BIN_EXE_elephc").unwrap_or_else(|_| {
        let mut path = std::env::current_exe().expect("failed to resolve current test binary");
        path.pop();
        if path.ends_with("deps") {
            path.pop();
        }
        path.join("elephc").to_string_lossy().into_owned()
    })
}

/// Compiles `source` to a plain executable named `stem` and returns its path.
fn compile(dir: &Path, source: &str, stem: &str) -> PathBuf {
    let php = dir.join(format!("{}.php", stem));
    fs::write(&php, source).unwrap();
    let output = Command::new(elephc_bin())
        .arg("build")
        .arg(&php)
        .env("XDG_CACHE_HOME", dir.join("cache-root"))
        .env("ELEPHC_RUNTIME_CACHE_DIR", crate::shared_runtime_cache_dir())
        .current_dir(dir)
        .output()
        .expect("failed to spawn elephc");
    assert!(
        output.status.success(),
        "elephc compile failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    dir.join(stem)
}

/// Describes an exit status as `code=N` or `signal=N` so a SIGPIPE death is visible.
fn describe(status: std::process::ExitStatus) -> String {
    match (status.code(), status.signal()) {
        (Some(code), _) => format!("code={code}"),
        (None, Some(signal)) => format!("signal={signal}"),
        _ => "unknown".to_string(),
    }
}

/// `echo` into a pipe whose reader has gone away aborts the script with status 255, like
/// php-cli's aborted connection, instead of dying from SIGPIPE (signal 13 / status 141).
#[test]
fn echo_to_closed_pipe_exits_255() {
    let dir = make_test_dir("elephc_sigpipe_echo");
    let bin = compile(
        &dir,
        r#"<?php
$i = 0;
while (true) {
    echo "x\n";
    if (++$i > 2000000) { fwrite(STDERR, "loop-ended\n"); break; }
}
"#,
        "echo_epipe",
    );
    let mut child = Command::new(&bin)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("failed to run compiled binary");
    let mut first = String::new();
    {
        let mut reader = BufReader::new(child.stdout.take().unwrap());
        reader.read_line(&mut first).unwrap();
    }
    let mut stderr = String::new();
    child.stderr.take().unwrap().read_to_string(&mut stderr).unwrap();
    let status = child.wait().unwrap();
    assert_eq!(first, "x\n");
    assert_eq!(describe(status), "code=255", "stderr: {stderr}");
    assert_eq!(stderr, "", "the loop must not survive the failed echo");
    let _ = fs::remove_dir_all(&dir);
}

/// fwrite()/fprintf()/vfprintf() to a closed STDOUT pipe keep the script alive: fwrite()
/// returns false and the printf family returns the formatted length, each after PHP's
/// "Write of N bytes failed with errno=32 Broken pipe" notice; the program exits 0.
#[test]
fn stream_writes_to_closed_pipe_report_epipe() {
    let dir = make_test_dir("elephc_sigpipe_fwrite");
    let bin = compile(
        &dir,
        r#"<?php
usleep(300000);
fwrite(STDERR, var_export(fwrite(STDOUT, str_repeat("y", 200000)), true) . "\n");
fwrite(STDERR, var_export(fwrite(STDOUT, "ab"), true) . "\n");
fwrite(STDERR, var_export(@fwrite(STDOUT, "ab"), true) . "\n");
fwrite(STDERR, var_export(fprintf(STDOUT, "%s", str_repeat("z", 1000)), true) . "\n");
fwrite(STDERR, var_export(vfprintf(STDOUT, "%s-%d", ["z", 7]), true) . "\n");
fwrite(STDERR, "end\n");
"#,
        "fwrite_epipe",
    );
    let mut child = Command::new(&bin)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("failed to run compiled binary");
    drop(child.stdout.take());
    let mut stderr = String::new();
    child.stderr.take().unwrap().read_to_string(&mut stderr).unwrap();
    let status = child.wait().unwrap();
    assert_eq!(describe(status), "code=0", "stderr: {stderr}");
    // Diagnostics name the canonical source path (macOS temp dirs live under /private).
    let script = fs::canonicalize(dir.join("fwrite_epipe.php")).unwrap().display().to_string();
    assert_eq!(
        stderr.replace(&script, "%s"),
        concat!(
            "\nNotice: fwrite(): Write of 200000 bytes failed with errno=32 Broken pipe in %s on line 3\n",
            "false\n",
            "\nNotice: fwrite(): Write of 2 bytes failed with errno=32 Broken pipe in %s on line 4\n",
            "false\n",
            "false\n",
            "\nNotice: fprintf(): Write of 1000 bytes failed with errno=32 Broken pipe in %s on line 6\n",
            "1000\n",
            "\nNotice: vfprintf(): Write of 3 bytes failed with errno=32 Broken pipe in %s on line 7\n",
            "3\n",
            "end\n",
        )
    );
    let _ = fs::remove_dir_all(&dir);
}

/// A write into a popen() pipe whose command already exited returns false and the program
/// keeps running, and a child spawned through popen() inherits the ignored SIGPIPE, so
/// `yes` feeding a finished `head` exits 1 on EPIPE instead of dying from the signal (141).
#[test]
fn popen_pipes_report_epipe_and_children_inherit_ignored_sigpipe() {
    let dir = make_test_dir("elephc_sigpipe_popen");
    let bin = compile(
        &dir,
        r#"<?php
$h = popen("true", "w");
usleep(300000);
var_dump(@fwrite($h, str_repeat("x", 100000)));
echo "alive\n";
pclose($h);
$r = popen("sh -c 'yes 2>/dev/null; echo yes-exit=$? >&2' | head -c 4 >/dev/null", "r");
var_dump(stream_get_contents($r));
var_dump(pclose($r));
"#,
        "popen_epipe",
    );
    let output = Command::new(&bin).output().expect("failed to run compiled binary");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(describe(output.status), "code=0", "stderr: {stderr}");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "bool(false)\nalive\nstring(0) \"\"\nint(0)\n"
    );
    assert_eq!(stderr, "yes-exit=1\n");
    let _ = fs::remove_dir_all(&dir);
}
