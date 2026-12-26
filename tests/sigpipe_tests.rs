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

/// A failed `echo` still runs the `register_shutdown_function()` callbacks before exiting 255,
/// as php-cli's aborted connection does: output is disabled from then on, so the callbacks'
/// own `echo` and buffered output are dropped instead of failing again, and every queued
/// callback still runs. Expected stderr and status come from PHP 8.6.
#[test]
fn echo_to_closed_pipe_runs_shutdown_functions() {
    let dir = make_test_dir("elephc_sigpipe_shutdown");
    let bin = compile(
        &dir,
        r#"<?php
register_shutdown_function(function () {
    echo "late\n";
    ob_start();
    echo "buffered\n";
    fwrite(STDERR, "first\n");
});
register_shutdown_function(function () { fwrite(STDERR, "second\n"); });
$i = 0;
while (true) {
    echo "x\n";
    if (++$i > 2000000) { fwrite(STDERR, "loop-ended\n"); break; }
}
"#,
        "echo_shutdown",
    );
    let (status, stderr) = run_with_closed_stdout(&dir, &bin, "echo_shutdown");
    assert_eq!(status, "code=255", "stderr: {stderr}");
    assert_eq!(stderr, "first\nsecond\n");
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
        r#"<?php ini_set("display_errors", "stderr");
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
            "Notice: fwrite(): Write of 200000 bytes failed with errno=32 Broken pipe in %s on line 3\n",
            "false\n",
            "Notice: fwrite(): Write of 2 bytes failed with errno=32 Broken pipe in %s on line 4\n",
            "false\n",
            "false\n",
            "Notice: fprintf(): Write of 1000 bytes failed with errno=32 Broken pipe in %s on line 6\n",
            "1000\n",
            "Notice: vfprintf(): Write of 3 bytes failed with errno=32 Broken pipe in %s on line 7\n",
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
        r#"<?php ini_set("display_errors", "stderr");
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

/// Runs a compiled program with its stdout closed before it writes and returns
/// `(exit description, stderr with the canonical script path replaced by %s)`.
fn run_with_closed_stdout(dir: &Path, bin: &Path, stem: &str) -> (String, String) {
    let mut child = Command::new(bin)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("failed to run compiled binary");
    drop(child.stdout.take());
    let mut stderr = String::new();
    child.stderr.take().unwrap().read_to_string(&mut stderr).unwrap();
    let status = child.wait().unwrap();
    let script = fs::canonicalize(dir.join(format!("{stem}.php"))).unwrap().display().to_string();
    (describe(status), stderr.replace(&script, "%s"))
}

/// Runs a compiled program to completion and returns `(exit, stdout, stderr)` with the
/// canonical script path in stderr replaced by %s.
fn run_capture(dir: &Path, bin: &Path, stem: &str) -> (String, String, String) {
    let output = Command::new(bin).output().expect("failed to run compiled binary");
    let script = fs::canonicalize(dir.join(format!("{stem}.php"))).unwrap().display().to_string();
    (
        describe(output.status),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).replace(&script, "%s"),
    )
}

/// stream_copy_to_stream() into a closed pipe stops after PHP's notice (8192-byte chunk)
/// and returns false instead of copying /dev/zero forever, and fputcsv() reports the whole
/// record's length and returns false (silently under `@`). Programs pass `$escape` and
/// send diagnostics to stderr, as `php -d display_errors=stderr` does.
#[test]
fn copy_and_csv_writes_to_closed_pipe_fail_like_php() {
    let dir = make_test_dir("elephc_sigpipe_copy");
    let bin = compile(
        &dir,
        r#"<?php ini_set("display_errors", "stderr");
$out = popen('head -c1 >/dev/null', 'w');
usleep(300000);
fwrite(STDERR, var_export(stream_copy_to_stream(fopen('/dev/zero', 'r'), $out), true) . "\n");
fwrite(STDERR, var_export(fputcsv(STDOUT, [str_repeat("z", 100000), "b"], ",", "\"", ""), true) . "\n");
fwrite(STDERR, var_export(@fputcsv(STDOUT, ["a"], ",", "\"", ""), true) . "\n");
fwrite(STDERR, "end\n");
"#,
        "copy_epipe",
    );
    let (status, stderr) = run_with_closed_stdout(&dir, &bin, "copy_epipe");
    assert_eq!(status, "code=0", "stderr: {stderr}");
    assert_eq!(
        stderr,
        concat!(
            "Notice: stream_copy_to_stream(): Write of 8192 bytes failed with errno=32 Broken pipe in %s on line 4\n",
            "false\n",
            "Notice: fputcsv(): Write of 100003 bytes failed with errno=32 Broken pipe in %s on line 5\n",
            "false\n",
            "false\n",
            "end\n",
        )
    );
    let _ = fs::remove_dir_all(&dir);
}

/// Socket writes follow PHP's socket transport: a full non-blocking socket reports int(0)
/// without a notice (EAGAIN), and a write to a peer-closed socket says "Send of".
#[test]
fn socket_writes_report_eagain_silently_and_send_of_on_epipe() {
    let dir = make_test_dir("elephc_sigpipe_socket");
    let bin = compile(
        &dir,
        r#"<?php ini_set("display_errors", "stderr");
$srv = stream_socket_server("tcp://127.0.0.1:0");
$name = stream_socket_get_name($srv, false);
$c = stream_socket_client("tcp://$name");
$peer = stream_socket_accept($srv);
stream_set_blocking($c, false);
$n = 0;
while (true) {
    $r = fwrite($c, str_repeat("x", 65536));
    $n++;
    if ($r === false || $r === 0 || $n > 2000) { var_dump($r); break; }
}
$c2 = stream_socket_client("tcp://$name");
$peer2 = stream_socket_accept($srv);
fclose($peer2);
usleep(100000);
var_dump(fwrite($c2, "a"));
usleep(100000);
var_dump(fwrite($c2, "b"));
"#,
        "socket_epipe",
    );
    let (status, stdout, stderr) = run_capture(&dir, &bin, "socket_epipe");
    assert_eq!(status, "code=0", "stderr: {stderr}");
    assert_eq!(stdout, "int(0)\nint(1)\nbool(false)\n");
    assert_eq!(
        stderr,
        "Notice: fwrite(): Send of 1 bytes failed with errno=32 Broken pipe in %s on line 19\n"
    );
    let _ = fs::remove_dir_all(&dir);
}

/// A user wrapper whose stream_write() hits a failing inner fwrite() and reports failure
/// produces PHP's single inner notice: the outer fwrite() must not repeat the inner
/// descriptor's errno as its own.
#[test]
fn wrapper_fwrite_does_not_repeat_nested_write_failure() {
    let dir = make_test_dir("elephc_sigpipe_wrapper");
    let bin = compile(
        &dir,
        r#"<?php ini_set("display_errors", "stderr");
class W {
    public $context;
    function stream_open($p, $m, $o, &$op) { return true; }
    function stream_write(string $d) { $h = popen("true", "w"); usleep(200000); fwrite($h, "zz"); pclose($h); return -1; }
}
stream_wrapper_register("wrp", "W");
$f = fopen("wrp://x", "w");
var_dump(fwrite($f, "hello"));
echo "end\n";
"#,
        "wrapper_epipe",
    );
    let (status, stdout, stderr) = run_capture(&dir, &bin, "wrapper_epipe");
    assert_eq!(status, "code=0", "stderr: {stderr}");
    assert_eq!(stdout, "bool(false)\nend\n");
    assert_eq!(
        stderr,
        "Notice: fwrite(): Write of 2 bytes failed with errno=32 Broken pipe in %s on line 5\n"
    );
    let _ = fs::remove_dir_all(&dir);
}

/// Writes from eval()'d code to an eval-owned closed pipe emit the same notices and results
/// as PHP. elephc reports eval diagnostics at the host line (`on line 2`) where PHP says
/// `e.php(2) : eval()'d code on line 1`; that difference predates this fix.
#[test]
fn eval_stream_writes_to_closed_pipe_report_epipe() {
    let dir = make_test_dir("elephc_sigpipe_eval");
    let bin = compile(
        &dir,
        r#"<?php ini_set("display_errors", "stderr");
eval('$p = popen("true", "w"); usleep(200000); var_dump(fwrite($p, "ab")); var_dump(fprintf($p, "%s", "xyz")); var_dump(vfprintf($p, "%s", ["xy"])); var_dump(fputcsv($p, ["a", "b"], ",", "\"", "")); var_dump(@fwrite($p, "q"));');
echo "end\n";
"#,
        "eval_epipe",
    );
    let (status, stdout, stderr) = run_capture(&dir, &bin, "eval_epipe");
    assert_eq!(status, "code=0", "stderr: {stderr}");
    assert_eq!(stdout, "bool(false)\nint(3)\nint(2)\nbool(false)\nbool(false)\nend\n");
    assert_eq!(
        stderr,
        concat!(
            "Notice: fwrite(): Write of 2 bytes failed with errno=32 Broken pipe in %s(2) : eval()'d code on line 1\n",
            "Notice: fprintf(): Write of 3 bytes failed with errno=32 Broken pipe in %s(2) : eval()'d code on line 1\n",
            "Notice: vfprintf(): Write of 2 bytes failed with errno=32 Broken pipe in %s(2) : eval()'d code on line 1\n",
            "Notice: fputcsv(): Write of 4 bytes failed with errno=32 Broken pipe in %s(2) : eval()'d code on line 1\n",
        )
    );
    let _ = fs::remove_dir_all(&dir);
}

/// echo into a non-blocking stdout pipe whose reader is slow delivers every byte, as
/// php-cli does: EAGAIN waits for room (poll) and retries instead of dropping the rest.
#[test]
fn echo_to_full_nonblocking_stdout_delivers_everything() {
    use std::os::fd::{FromRawFd, OwnedFd};
    let dir = make_test_dir("elephc_sigpipe_nonblock");
    let bin = compile(
        &dir,
        r#"<?php
for ($i = 0; $i < 20000; $i++) { echo str_repeat("y", 99), "\n"; }
"#,
        "nonblock_echo",
    );
    let mut fds = [0; 2];
    assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
    unsafe {
        // Close-on-exec keeps parallel tests' children from holding the pipe open;
        // `Command` still dup2()s the write end onto the child's stdout.
        libc::fcntl(fds[0], libc::F_SETFD, libc::FD_CLOEXEC);
        libc::fcntl(fds[1], libc::F_SETFD, libc::FD_CLOEXEC);
        // Make the child's stdout non-blocking so a full pipe reports EAGAIN.
        let flags = libc::fcntl(fds[1], libc::F_GETFL);
        libc::fcntl(fds[1], libc::F_SETFL, flags | libc::O_NONBLOCK);
    }
    let (read_end, write_end) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
    let mut child = Command::new(&bin)
        .stdout(Stdio::from(write_end))
        .spawn()
        .expect("failed to run compiled binary");
    std::thread::sleep(std::time::Duration::from_millis(500));
    let mut output = Vec::new();
    fs::File::from(read_end).read_to_end(&mut output).unwrap();
    let status = child.wait().unwrap();
    assert_eq!(describe(status), "code=0");
    assert_eq!(output.len(), 2_000_000);
    let _ = fs::remove_dir_all(&dir);
}

/// fputcsv() keeps its own failure record isolated: a negative user-wrapper total is plain
/// false without reusing an earlier fwrite() errno, a nested fputcsv() failure inside
/// stream_write() does not leak into the outer record (PHP: int(2)), and a full
/// non-blocking socket reports int(0) like PHP's EAGAIN handling. The socket is filled until
/// a pass made after a pause accepts no byte, so bytes still in flight to the peer cannot
/// free room for the record. The nested wrapper accepts
/// the whole record, so the result does not depend on how many writes deliver it.
#[test]
fn fputcsv_failure_record_is_isolated_like_php() {
    let dir = make_test_dir("elephc_sigpipe_csv_record");
    let bin = compile(
        &dir,
        r#"<?php ini_set("display_errors", "stderr");
class Neg {
    public $context;
    function stream_open($p, $m, $o, &$op) { return true; }
    function stream_write($d) { return -1; }
}
class Nest {
    public $context;
    function stream_open($p, $m, $o, &$op) { return true; }
    function stream_write(string $d) { $h = popen("true", "w"); usleep(100000); @fputcsv($h, ["inner"], ",", "\"", ""); pclose($h); return strlen($d); }
}
stream_wrapper_register("neg", "Neg");
stream_wrapper_register("nest", "Nest");
$p = popen('true', 'w');
usleep(200000);
var_dump(@fwrite($p, "zz"));
var_dump(fputcsv(fopen("neg://x", "w"), ["a"], ",", "\"", ""));
var_dump(fputcsv(fopen("nest://x", "w"), ["a"], ",", "\"", ""));
$srv = stream_socket_server("tcp://127.0.0.1:0");
$name = stream_socket_get_name($srv, false);
$c = stream_socket_client("tcp://$name");
$peer = stream_socket_accept($srv);
stream_set_blocking($c, false);
$n = 0;
while (true) {
    $r = fwrite($c, str_repeat("x", 65536));
    $n++;
    if ($r === false || $r === 0 || $n > 2000) { break; }
}
for ($round = 0; $round < 50; $round++) {
    $more = 0;
    for ($k = 4096; $k >= 1; $k = intdiv($k, 2)) { while (($w = fwrite($c, str_repeat("y", $k))) > 0) { $more += $w; } }
    if ($round > 0 && $more === 0) { break; }
    usleep(20000);
}
var_dump(fputcsv($c, ["a", "b"], ",", "\"", ""));
echo "end\n";
"#,
        "csv_record",
    );
    let (status, stdout, stderr) = run_capture(&dir, &bin, "csv_record");
    assert_eq!(status, "code=0", "stderr: {stderr}");
    assert_eq!(stdout, "bool(false)\nbool(false)\nint(2)\nint(0)\nend\n");
    assert_eq!(stderr, "");
    let _ = fs::remove_dir_all(&dir);
}

/// SplFileObject::fwrite()/fputcsv() return PHP's false (not int 0) when the write fails.
/// elephc's notice names the underlying `fwrite()`/`fputcsv()` where PHP names the
/// `SplFileObject::` method, so only the return values are pinned here.
#[test]
fn spl_file_object_write_failure_returns_false() {
    let dir = make_test_dir("elephc_sigpipe_spl");
    fs::write(dir.join("ro.txt"), "x\n").unwrap();
    let bin = compile(
        &dir,
        r#"<?php ini_set("display_errors", "stderr");
$o = new SplFileObject(__DIR__ . "/ro.txt", "r");
var_dump(@$o->fwrite("ab"));
var_dump(@$o->fputcsv(["a", "b"], ",", "\"", ""));
echo "end\n";
"#,
        "spl_write",
    );
    let (status, stdout, stderr) = run_capture(&dir, &bin, "spl_write");
    assert_eq!(status, "code=0", "stderr: {stderr}");
    assert_eq!(stdout, "bool(false)\nbool(false)\nend\n");
    let _ = fs::remove_dir_all(&dir);
}
