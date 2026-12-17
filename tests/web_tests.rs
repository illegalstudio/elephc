//! Purpose:
//! End-to-end tests for `--web`: compile PHP into a prefork HTTP server binary,
//! launch it with `--listen`, drive it over raw TCP, and assert the response.
//!
//! Called from:
//! - `cargo test --test integration web_tests::` through Rust's test harness.
//!
//! Key details:
//! - Tests invoke the elephc CLI (CARGO_BIN_EXE_elephc) as a subprocess in an
//!   isolated temp dir with a private XDG cache root and the shared
//!   runtime-object cache, mirroring cdylib_tests.
//! - The HTTP client is a hand-written minimal HTTP/1.1 request over a
//!   std::net::TcpStream so the test pulls in no HTTP client dependency.
//! - Host-target only: each platform/arch covers itself (macOS aarch64 local,
//!   Linux x86_64/aarch64 via the Docker test scripts).

use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

#[path = "web/apm.rs"]
mod apm;

#[path = "web/application.rs"]
mod application;

#[path = "web/exit.rs"]
mod exit;

#[path = "web/isolated_json.rs"]
mod isolated_json;

#[path = "web/runtime_warning_display.rs"]
mod runtime_warning_display;

#[path = "web/trusted_proxy.rs"]
mod trusted_proxy;

#[path = "web/uds.rs"]
mod uds;

#[path = "support/managed_pcre2.rs"]
mod managed_pcre2_support;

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

/// Compiles `source` in web mode with extra compiler flags and returns the binary path.
fn compile_web_with_flags(dir: &Path, source: &str, stem: &str, flags: &[&str]) -> PathBuf {
    compile_web_with_native(dir, source, stem, flags, false)
}

/// Compiles `source` in web mode against a hermetic managed-PCRE2 project, for `preg_*` fixtures.
fn compile_web_with_regex(dir: &Path, source: &str, stem: &str, flags: &[&str]) -> PathBuf {
    compile_web_with_native(dir, source, stem, flags, true)
}

/// Compiles `source` in web mode, optionally providing the managed PCRE2 package.
fn compile_web_with_native(
    dir: &Path,
    source: &str,
    stem: &str,
    flags: &[&str],
    regex: bool,
) -> PathBuf {
    let php = dir.join(format!("{}.php", stem));
    fs::write(&php, source).unwrap();
    let mut cmd = Command::new(elephc_bin());
    cmd.arg("build");
    cmd.env("XDG_CACHE_HOME", dir.join("cache-root"));
    if regex {
        managed_pcre2_support::configure_host_managed_pcre2(&mut cmd, dir);
    }
    cmd.env("ELEPHC_RUNTIME_CACHE_DIR", crate::shared_runtime_cache_dir());
    cmd.current_dir(dir);
    cmd.arg("--web").args(flags).arg(&php);
    let output = crate::output_with_requested_eval(&mut cmd).expect("failed to spawn elephc");
    assert!(
        output.status.success(),
        "elephc build --web failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    dir.join(stem)
}

/// Compiles `source` in web mode without extra compiler flags.
fn compile_web(dir: &Path, source: &str, stem: &str) -> PathBuf {
    compile_web_with_flags(dir, source, stem, &[])
}

/// Compiles one explicit web-isolation model for broker-specific tests.
fn compile_isolated_web(dir: &Path, source: &str, stem: &str, mode: &str) -> PathBuf {
    let flag = match mode {
        "pool" => "--web-isolation=pool",
        "request" => "--web-isolation=request",
        other => panic!("unsupported isolated web test mode: {other}"),
    };
    compile_web_with_flags(dir, source, stem, &[flag])
}

/// Picks an ephemeral localhost port by binding :0 and releasing it.
fn free_port() -> u16 {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    l.local_addr().unwrap().port()
}

/// Blocks until `addr` accepts a TCP connection (server ready), or panics at the deadline.
///
/// The deadline costs nothing when the server starts promptly — the loop returns on the first
/// successful connect — so it is sized for the worst case rather than the common one. Ten
/// seconds was not: a loaded machine (a parallel `--web` compile, or the security scanners
/// walking a 250 MB binary) pushed startup past it and failed 76 of 83 tests at once, every one
/// of them with this same panic and none of them a real defect. `ELEPHC_WEB_TEST_READY_SECS`
/// overrides it.
fn wait_until_ready(addr: &str) {
    let seconds = std::env::var("ELEPHC_WEB_TEST_READY_SECS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(60);
    let deadline = Instant::now() + Duration::from_secs(seconds);
    while Instant::now() < deadline {
        if TcpStream::connect(addr).is_ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    panic!("server did not start listening on {}", addr);
}

/// Returns a short `/tmp` path for a Unix-domain socket.
///
/// `sun_path` is 104 bytes on macOS; the test `TMPDIR` is longer than that, so
/// every UDS test uses this fixed short prefix instead.
fn uds_path() -> PathBuf {
    let id = TEST_ID.fetch_add(1, Ordering::SeqCst);
    PathBuf::from(format!("/tmp/elephc-uds-{}-{}.sock", std::process::id(), id))
}

/// Blocks until `path` accepts a Unix connection (server ready), or panics after 10s.
fn wait_until_ready_unix(path: &Path) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if UnixStream::connect(path).is_ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    panic!("server did not start listening on unix:{}", path.display());
}

/// RAII guard around a spawned web-server child process.
///
/// `std::process::Child` does *not* kill the process when its handle is
/// dropped, so any test that panics before its manual `child.kill()` — a failed
/// assertion, or an `unwrap` in `http_get`/`http_request`/`wait_until_ready` —
/// leaks a resident server (plus its prefork workers, which stay alive while the
/// master does). Under load that accumulation exhausts memory and triggers the
/// OS OOM killer. Wrapping the child in this guard makes `Drop` reap it
/// unconditionally, even while unwinding, so a failing test can never leak a
/// server. Killing the master reaps its workers (verified: they exit on parent
/// death), so the guard only needs to kill the master.
struct ServerGuard {
    child: std::process::Child,
}

/// Spawns web-server children in their own process group, owned by a
/// [`ServerGuard`] that tears the whole group down.
trait SpawnGroup {
    /// Spawns the command as the leader of a new process group with stdin and
    /// stdout detached, so the server (and its forked workers) never hold the
    /// test harness's captured pipes and can be killed together via `killpg`.
    fn spawn_group(&mut self) -> std::io::Result<ServerGuard>;
}

impl SpawnGroup for Command {
    /// See [`SpawnGroup::spawn_group`].
    fn spawn_group(&mut self) -> std::io::Result<ServerGuard> {
        use std::os::unix::process::CommandExt;
        self.process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .map(ServerGuard::new)
    }
}

impl ServerGuard {
    /// Wraps an already-spawned server child so it is reaped on scope exit.
    fn new(child: std::process::Child) -> Self {
        Self { child }
    }

    /// Terminates the server gracefully so its prefork workers are reaped too.
    ///
    /// `std::process::Child::kill` sends `SIGKILL`, which the master cannot
    /// trap — so its worker children are reparented to `launchd`/`init` and
    /// survive as orphans (verified: `SIGKILL` on the master leaves the workers
    /// running). Across a suite that spawns dozens of servers those orphans
    /// accumulate and exhaust memory. Sending `SIGTERM` first lets the master
    /// run its shutdown path and reap its own workers; a `SIGKILL` fallback
    /// covers a wedged master after a ten-second grace period. This inherent method
    /// shadows `Child::kill` through the `Deref`, so every existing
    /// `child.kill()` call site becomes graceful with no change. Idempotent: an
    /// already-reaped child returns `Ok` immediately.
    ///
    /// The group signals are all sent BEFORE the leader is reaped: its zombie
    /// keeps the pid, so the process group id cannot be handed to an unrelated
    /// group while `killpg` still targets it. Reaping is left to `wait()`.
    fn kill(&mut self) -> std::io::Result<()> {
        let pgid = self.child.id() as libc::pid_t;
        match self.leader_state() {
            LeaderState::Reaped => return Ok(()),
            LeaderState::Exited => {
                // Sweep any worker that outlived the master.
                unsafe { libc::killpg(pgid, libc::SIGKILL) };
                return Ok(());
            }
            LeaderState::Running => {}
        }
        // Signal only the master: it forwards SIGTERM to its workers and lets
        // them shut their brokers down. Signalling the whole group also hits
        // grandchildren (handler brokers), which then log a normal exit during
        // shutdown and make lifecycle assertions look like crashes.
        unsafe { libc::kill(pgid, libc::SIGTERM) };
        // The prefork master must reap its workers and remove the Unix socket
        // before it exits. A loaded host can delay that path past three
        // seconds; killing it early leaves the socket file behind and turns
        // the cleanup assertions into flakes.
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if self.leader_state() != LeaderState::Running {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        // Sweep the workers, or force-kill a wedged master with them.
        if self.leader_state() != LeaderState::Reaped {
            unsafe { libc::killpg(pgid, libc::SIGKILL) };
        }
        Ok(())
    }

    /// Reports whether the group leader still runs, has exited (a zombie not
    /// reaped yet, so its pgid is still reserved) or was already reaped, without
    /// reaping it (`WNOWAIT`).
    fn leader_state(&self) -> LeaderState {
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        let flags = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
        let status = unsafe { libc::waitid(libc::P_PID, self.child.id() as libc::id_t, &mut info, flags) };
        if status != 0 {
            // ECHILD: `wait()`/`try_wait()` already reaped it.
            LeaderState::Reaped
        } else if unsafe { info.si_pid() } == 0 {
            LeaderState::Running
        } else {
            LeaderState::Exited
        }
    }
}

/// What `ServerGuard::leader_state` observed about the server process.
#[derive(Clone, Copy, PartialEq, Eq)]
enum LeaderState {
    /// The leader still runs.
    Running,
    /// The leader exited and is a zombie: its pid, and so the group id, stays reserved.
    Exited,
    /// The leader was reaped: the group id may already belong to someone else.
    Reaped,
}

impl std::ops::Deref for ServerGuard {
    type Target = std::process::Child;
    /// Exposes the wrapped child for read-only access (`id`, `stdout`).
    fn deref(&self) -> &std::process::Child {
        &self.child
    }
}

impl std::ops::DerefMut for ServerGuard {
    /// Exposes the wrapped child for `kill`/`wait`/`try_wait`/`stdout.take()`.
    fn deref_mut(&mut self) -> &mut std::process::Child {
        &mut self.child
    }
}

impl Drop for ServerGuard {
    /// Gracefully terminates and reaps the server unconditionally, even during a
    /// panic unwind, so neither the master nor its workers leak. Best-effort: an
    /// already-reaped child is a no-op. `kill` signals the whole group before
    /// `wait()` reaps the leader, never after (the group id could be reused).
    fn drop(&mut self) {
        let _ = self.kill();
        let _ = self.child.wait();
    }
}

/// Spawns the server binary on `addr`, waits until it accepts connections, and
/// returns an RAII [`ServerGuard`] that reaps it on scope exit. The child is
/// wrapped in the guard *before* `wait_until_ready`, so a readiness-timeout
/// panic still reaps the process instead of orphaning it.
fn spawn_server(bin: &Path, addr: &str, workers: &str) -> ServerGuard {
    spawn_server_with_args(bin, addr, workers, &[])
}

/// Spawns a server with additional runtime options and waits for readiness.
fn spawn_server_with_args(
    bin: &Path,
    addr: &str,
    workers: &str,
    extra_args: &[&str],
) -> ServerGuard {
    let child = Command::new(bin)
        .arg("--listen").arg(addr)
        .arg("--workers").arg(workers)
        .args(extra_args)
        .spawn_group()
        .expect("failed to spawn web server");
    wait_until_ready(addr);
    child
}

/// Spawns a server on a Unix socket, waits until it accepts connections, and
/// returns an RAII guard that reaps it on scope exit.
fn spawn_server_unix(
    bin: &Path,
    path: &Path,
    workers: &str,
    extra_args: &[&str],
) -> ServerGuard {
    let listen = format!("unix:{}", path.display());
    let child = Command::new(bin)
        .arg("--listen").arg(&listen)
        .arg("--workers").arg(workers)
        .args(extra_args)
        .spawn_group()
        .expect("failed to spawn web server");
    wait_until_ready_unix(path);
    child
}

/// Runs a command to completion, killing it after `timeout` so a startup
/// regression cannot hang the test suite.
fn output_with_timeout(mut command: Command, timeout: Duration) -> std::process::Output {
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("failed to spawn command");
    let deadline = Instant::now() + timeout;
    loop {
        if child.try_wait().unwrap().is_some() {
            break;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    child.wait_with_output().unwrap()
}

/// Sends one HTTP/1.1 GET and returns the response with any complete chunked body decoded.
fn http_get(addr: &str, path: &str) -> String {
    let mut s = TcpStream::connect(addr).unwrap();
    let req = format!("GET {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n", path, addr);
    s.write_all(req.as_bytes()).unwrap();
    let mut buf = String::new();
    s.read_to_string(&mut buf).unwrap();
    normalize_complete_http_response(buf)
}

/// Sends one HTTP/1.1 GET over a Unix socket and returns the decoded response.
fn http_get_unix(path: &Path, request_path: &str) -> String {
    http_request_unix(path, "GET", request_path, &[], "")
}

/// Sends one HTTP/1.1 request with headers over a Unix socket.
fn http_request_unix(
    path: &Path,
    method: &str,
    request_path: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> String {
    let mut stream = UnixStream::connect(path).unwrap();
    let mut request = format!(
        "{} {} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n",
        method, request_path
    );
    for (name, value) in headers {
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    request.push_str(&format!("Content-Length: {}\r\n\r\n{}", body.len(), body));
    stream.write_all(request.as_bytes()).unwrap();
    let mut buf = String::new();
    stream.read_to_string(&mut buf).unwrap();
    normalize_complete_http_response(buf)
}

/// Decodes a complete chunked response body for assertions while preserving its headers.
///
/// Intentionally incomplete responses are returned unchanged so crash/timeout tests can still
/// inspect the exact transfer framing emitted before the connection was aborted.
fn normalize_complete_http_response(response: String) -> String {
    let Some((headers, body)) = response.split_once("\r\n\r\n") else {
        return response;
    };
    let is_chunked = headers.lines().any(|line| {
        let Some((name, value)) = line.split_once(':') else {
            return false;
        };
        name.eq_ignore_ascii_case("transfer-encoding")
            && value
                .split(',')
                .any(|encoding| encoding.trim().eq_ignore_ascii_case("chunked"))
    });
    if !is_chunked {
        return response;
    }
    let Some(decoded) = decode_complete_chunked_body(body.as_bytes()) else {
        return response;
    };
    format!("{headers}\r\n\r\n{}", String::from_utf8_lossy(&decoded))
}

/// Decodes one complete HTTP chunk stream and rejects truncated or malformed framing.
fn decode_complete_chunked_body(mut body: &[u8]) -> Option<Vec<u8>> {
    let mut decoded = Vec::new();
    loop {
        let size_end = body.windows(2).position(|window| window == b"\r\n")?;
        let size_line = std::str::from_utf8(&body[..size_end]).ok()?;
        let size_text = size_line.split(';').next()?.trim();
        let size = usize::from_str_radix(size_text, 16).ok()?;
        body = &body[size_end + 2..];
        if size == 0 {
            return body.starts_with(b"\r\n").then_some(decoded);
        }
        let chunk = body.get(..size)?;
        body = body.get(size..)?;
        if !body.starts_with(b"\r\n") {
            return None;
        }
        decoded.extend_from_slice(chunk);
        body = &body[2..];
    }
}

/// Reads exactly one complete HTTP response without waiting for a keep-alive socket to close.
fn read_complete_http_response(stream: &mut TcpStream) -> String {
    let mut response = Vec::new();
    loop {
        let mut chunk = [0u8; 1024];
        let read = stream.read(&mut chunk).expect("read HTTP response");
        assert!(read > 0, "connection closed before a complete HTTP response");
        response.extend_from_slice(&chunk[..read]);
        assert!(response.len() <= 1024 * 1024, "HTTP test response exceeded 1 MiB");

        let text = String::from_utf8_lossy(&response);
        let Some((headers, body)) = text.split_once("\r\n\r\n") else {
            continue;
        };
        let is_chunked = headers.lines().any(|line| {
            let Some((name, value)) = line.split_once(':') else {
                return false;
            };
            name.eq_ignore_ascii_case("transfer-encoding")
                && value
                    .split(',')
                    .any(|encoding| encoding.trim().eq_ignore_ascii_case("chunked"))
        });
        let content_length = headers.lines().find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse::<usize>().ok())?
        });
        if (is_chunked && decode_complete_chunked_body(body.as_bytes()).is_some())
            || content_length.is_some_and(|length| body.len() >= length)
            || (!is_chunked && content_length.is_none())
        {
            return normalize_complete_http_response(text.into_owned());
        }
    }
}

/// Verifies the web test client decodes complete chunks but preserves an interrupted stream.
#[test]
fn web_test_client_normalizes_only_complete_chunked_responses() {
    let complete = "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nok\r\n0\r\n\r\n";
    assert_eq!(
        normalize_complete_http_response(complete.to_string()),
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nok"
    );

    let interrupted = "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nok\r\n";
    assert_eq!(
        normalize_complete_http_response(interrupted.to_string()),
        interrupted
    );
}

/// Returns direct child PIDs from procfs on supported Linux targets.
#[cfg(target_os = "linux")]
fn direct_child_process_ids(parent_pid: u32) -> Vec<u32> {
    let path = format!("/proc/{parent_pid}/task/{parent_pid}/children");
    fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("failed to read {path}: {error}"))
        .split_whitespace()
        .filter_map(|pid| pid.parse::<u32>().ok())
        .collect()
}

/// Returns direct child PIDs from the BSD process table on macOS.
#[cfg(target_os = "macos")]
fn direct_child_process_ids(parent_pid: u32) -> Vec<u32> {
    let output = Command::new("ps")
        .args(["-axo", "pid=,ppid="])
        .output()
        .expect("failed to inspect the web process tree");
    assert!(output.status.success(), "ps failed while inspecting web children");
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let mut columns = line.split_whitespace();
            let pid = columns.next()?.parse::<u32>().ok()?;
            let ppid = columns.next()?.parse::<u32>().ok()?;
            (ppid == parent_pid).then_some(pid)
        })
        .collect()
}

/// Waits until a process has exactly `expected` direct children, returning their PIDs.
fn wait_for_direct_child_count(parent_pid: u32, expected: usize) -> Vec<u32> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let children = direct_child_process_ids(parent_pid);
        if children.len() == expected {
            return children;
        }
        assert!(
            Instant::now() < deadline,
            "PID {parent_pid} retained {} direct children; expected {expected}: {children:?}",
            children.len()
        );
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// Returns whether a PID still names a live or zombie process.
fn process_exists(pid: u32) -> bool {
    let result = unsafe { libc::kill(pid as libc::pid_t, 0) };
    result == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

/// Waits for every recorded descendant PID to disappear after master shutdown.
fn wait_for_processes_to_exit(pids: &[u32]) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let live = pids
            .iter()
            .copied()
            .filter(|pid| process_exists(*pid))
            .collect::<Vec<_>>();
        if live.is_empty() {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "web shutdown left descendant PIDs alive: {live:?}"
        );
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// Sends a bounded HTTP request so a dead broker cannot hang the test harness.
fn http_get_with_timeout(addr: &str, path: &str, timeout: Duration) -> std::io::Result<String> {
    let mut stream = TcpStream::connect(addr)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(request.as_bytes())?;
    let mut response = String::new();
    stream.read_to_string(&mut response)?;
    Ok(normalize_complete_http_response(response))
}

/// Returns the raw HTTP body section while leaving transfer framing intact.
fn raw_response_body(response: &str) -> &str {
    response.split_once("\r\n\r\n").map_or("", |(_, body)| body)
}

/// Reads all bytes delivered before EOF, reset, or timeout so tests can inspect
/// intentionally aborted HTTP responses without treating the abort as a harness failure.
fn read_raw_response_allowing_abort(stream: &mut TcpStream) -> String {
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => bytes.extend_from_slice(&chunk[..read]),
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock
                        | std::io::ErrorKind::TimedOut
                        | std::io::ErrorKind::ConnectionReset
                        | std::io::ErrorKind::ConnectionAborted
                ) =>
            {
                break;
            }
            Err(error) => panic!("failed to read raw HTTP response: {error}"),
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Verifies a trivial program compiles under --web and produces an executable file.
#[test]
fn web_compile_produces_binary() {
    let dir = make_test_dir("web_compile");
    let bin = compile_web(&dir, "<?php echo \"Hello World\";", "app");
    assert!(bin.exists(), "expected binary at {}", bin.display());
}

/// Verifies a dynamically probed constant name does not create an undefined reset symbol.
#[test]
fn web_compile_skips_reset_for_constant_probe_without_global_storage() {
    let _eval = crate::with_eval();
    let dir = make_test_dir("web_constant_probe");
    let source = "<?php eval('$x = 1;'); echo defined('NEVER_DEFINED') ? 'bad' : 'ok';";
    let bin = compile_web(&dir, source, "app");
    assert!(bin.exists(), "expected binary at {}", bin.display());
}

/// Verifies each compile-time model produces its intended idle process topology
/// and removes every recorded worker, broker, and handler PID during shutdown.
#[test]
fn web_isolation_modes_have_expected_process_trees() {
    for (mode, expected_handler_children) in [
        ("worker", 0usize),
        ("pool", 2usize),
        ("request", 0usize),
    ] {
        let dir = make_test_dir(&format!("web_process_tree_{mode}"));
        let bin = if mode == "worker" {
            compile_web(&dir, "<?php echo 'ok';", "app")
        } else {
            compile_isolated_web(&dir, "<?php echo 'ok';", "app", mode)
        };
        let port = free_port();
        let addr = format!("127.0.0.1:{port}");
        let extra = if mode == "worker" {
            Vec::new()
        } else {
            vec!["--handler-concurrency", "2"]
        };
        let mut server = spawn_server_with_args(&bin, &addr, "1", &extra);
        let worker = wait_for_direct_child_count(server.id(), 1)[0];
        let mut descendants = vec![worker];
        if mode == "worker" {
            assert!(
                direct_child_process_ids(worker).is_empty(),
                "default worker isolation unexpectedly started a broker"
            );
        } else {
            let broker = wait_for_direct_child_count(worker, 1)[0];
            descendants.push(broker);
            descendants.extend(wait_for_direct_child_count(
                broker,
                expected_handler_children,
            ));
        }
        let response = http_get(&addr, "/");
        assert!(
            raw_response_body(&response).contains("ok"),
            "{mode} isolation failed its smoke request: {response:?}"
        );
        let _ = server.kill();
        let _ = server.wait();
        wait_for_processes_to_exit(&descendants);
    }
}

/// Verifies pool children persist across requests and retire at their exact quota.
#[test]
fn web_pool_reuses_and_recycles_handler_children() {
    let dir = make_test_dir("web_pool_recycle");
    let bin = compile_isolated_web(&dir, "<?php echo 'ok';", "app", "pool");
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let mut server = spawn_server_with_args(
        &bin,
        &addr,
        "1",
        &[
            "--handler-concurrency",
            "1",
            "--max-handler-requests",
            "2",
        ],
    );
    let worker = wait_for_direct_child_count(server.id(), 1)[0];
    let broker = wait_for_direct_child_count(worker, 1)[0];
    let initial = wait_for_direct_child_count(broker, 1)[0];

    assert!(raw_response_body(&http_get(&addr, "/")).contains("ok"));
    assert_eq!(
        wait_for_direct_child_count(broker, 1)[0],
        initial,
        "pool child was replaced before reaching its request quota"
    );
    assert!(raw_response_body(&http_get(&addr, "/")).contains("ok"));
    let deadline = Instant::now() + Duration::from_secs(5);
    let replacement = loop {
        let children = direct_child_process_ids(broker);
        if let Some(pid) = children.first().copied().filter(|pid| *pid != initial) {
            break pid;
        }
        assert!(Instant::now() < deadline, "pool child did not retire at its quota");
        std::thread::sleep(Duration::from_millis(25));
    };
    assert_ne!(replacement, initial);

    let _ = server.kill();
    let _ = server.wait();
}

/// Regression: an object that only a reference cycle keeps alive is destructed when its
/// request ends, as PHP's shutdown does, so a pooled handler does not leak what its
/// destructor releases (an open PDO connection, one per request) into later requests.
#[test]
fn web_pool_destructs_request_cycles_before_the_next_request() {
    let dir = make_test_dir("web_pool_cycle_destruct");
    let log = dir.join("destructed.log");
    let source = format!(
        r#"<?php
final class Node {{
    public ?Node $next = null;
    public function __construct(private string $name) {{}}
    public function __destruct() {{
        file_put_contents('{log}', $this->name, FILE_APPEND);
    }}
}}
$seen = file_exists('{log}') ? file_get_contents('{log}') : '';
echo 'seen:', $seen, ';';
$a = new Node('a');
$b = new Node('b');
$a->next = $b;
$b->next = $a;
"#,
        log = log.display()
    );
    let bin = compile_isolated_web(&dir, &source, "app", "pool");
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let mut server = spawn_server_with_args(
        &bin,
        &addr,
        "1",
        &["--handler-concurrency", "1", "--max-handler-requests", "0"],
    );

    assert!(raw_response_body(&http_get(&addr, "/")).contains("seen:;"));
    let response = http_get(&addr, "/");
    let second = raw_response_body(&response);
    assert!(
        second.contains("seen:ab;") || second.contains("seen:ba;"),
        "the first request's cycle was not destructed before the second: {second}"
    );

    let _ = server.kill();
    let _ = server.wait();
}

/// Regression: concurrent pool traffic must tolerate handlers that close immediately
/// after a framed response, while still keeping SIGPIPE contained as an I/O error.
#[test]
fn web_pool_worker_survives_concurrent_connection_load() {
    let dir = make_test_dir("web_pool_sigpipe");
    let bin = compile_isolated_web(&dir, "<?php echo 'ok';", "app", "pool");
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let mut server = spawn_server_with_args(
        &bin,
        &addr,
        "1",
        &[
            "--handler-concurrency",
            "8",
            "--max-handler-requests",
            "0",
        ],
    );
    let worker = wait_for_direct_child_count(server.id(), 1)[0];
    let clients = (0..8)
        .map(|_| {
            let addr = addr.clone();
            std::thread::spawn(move || {
                for request in 0..100 {
                    let response = http_get(&addr, "/");
                    assert!(
                        response.starts_with("HTTP/1.1 200")
                            && raw_response_body(&response).contains("ok"),
                        "concurrent pool request {request} failed: {response:?}"
                    );
                }
            })
        })
        .collect::<Vec<_>>();
    for client in clients {
        client.join().expect("concurrent pool client panicked");
    }

    assert_eq!(
        wait_for_direct_child_count(server.id(), 1),
        vec![worker],
        "concurrent pool load unexpectedly recycled the web worker"
    );
    let _ = server.kill();
    let _ = server.wait();
}

/// Regression: concurrent request-isolated traffic must acknowledge every
/// descriptor transfer before either side closes its copy.
#[test]
fn web_request_worker_survives_concurrent_connection_load() {
    let dir = make_test_dir("web_request_dispatch_ack");
    let bin = compile_isolated_web(&dir, "<?php echo 'ok';", "app", "request");
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let mut server = spawn_server_with_args(
        &bin,
        &addr,
        "1",
        &["--handler-concurrency", "8"],
    );
    let worker = wait_for_direct_child_count(server.id(), 1)[0];
    let clients = (0..8)
        .map(|_| {
            let addr = addr.clone();
            std::thread::spawn(move || {
                for request in 0..50 {
                    let response = http_get(&addr, "/");
                    assert!(
                        response.starts_with("HTTP/1.1 200")
                            && raw_response_body(&response).contains("ok"),
                        "concurrent request-isolated request {request} failed: {response:?}"
                    );
                }
            })
        })
        .collect::<Vec<_>>();
    for client in clients {
        client.join().expect("concurrent request client panicked");
    }

    assert_eq!(
        wait_for_direct_child_count(server.id(), 1),
        vec![worker],
        "concurrent request load unexpectedly recycled the web worker"
    );
    let _ = server.kill();
    let _ = server.wait();
}

/// Reproduces disconnecting no-output handlers and proves request PIDs are cancelled and reaped.
#[test]
fn web_request_disconnect_cancels_and_reaps_no_output_handlers() {
    let dir = make_test_dir("web_request_disconnect_cancel");
    let src = r#"<?php
if (($_SERVER['REQUEST_URI'] ?? '') === '/hang') { while (true) {} }
echo 'ok';
"#;
    let bin = compile_isolated_web(&dir, src, "app", "request");
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let mut server = spawn_server_with_args(
        &bin,
        &addr,
        "1",
        &["--handler-concurrency", "2", "--max-execution-time", "0"],
    );
    let worker = wait_for_direct_child_count(server.id(), 1)[0];
    let broker = wait_for_direct_child_count(worker, 1)[0];

    for _ in 0..8 {
        let mut stream = TcpStream::connect(&addr).expect("connect no-output handler");
        stream
            .write_all(
                format!("GET /hang HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n")
                    .as_bytes(),
            )
            .expect("dispatch no-output handler");
        drop(stream);
        assert!(
            direct_child_process_ids(broker).len() <= 2,
            "request broker exceeded --handler-concurrency after disconnect"
        );
    }
    wait_for_direct_child_count(broker, 0);
    let healthy = http_get(&addr, "/");
    assert!(
        raw_response_body(&healthy).contains("ok"),
        "request broker did not recover after cancellations: {healthy:?}"
    );

    let _ = server.kill();
    let _ = server.wait();
}

/// Verifies killing a worker's dedicated handler broker does not leave that
/// worker permanently returning failures or hanging subsequent requests.
#[test]
fn web_worker_recovers_after_handler_broker_death() {
    let dir = make_test_dir("web_broker_recovery");
    let bin = compile_isolated_web(&dir, "<?php echo 'alive';", "app", "request");
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let mut server = spawn_server(&bin, &addr, "1");
    let baseline = http_get(&addr, "/");
    assert!(
        baseline.starts_with("HTTP/1.1 200") && baseline.contains("alive"),
        "broker fixture did not serve its baseline request: {baseline:?}"
    );

    let deadline = Instant::now() + Duration::from_secs(5);
    let (worker_pid, broker_pid) = loop {
        let workers = direct_child_process_ids(server.id());
        if let Some(worker_pid) = workers.first().copied() {
            let brokers = direct_child_process_ids(worker_pid);
            if let Some(broker_pid) = brokers.first().copied() {
                break (worker_pid, broker_pid);
            }
        }
        assert!(Instant::now() < deadline, "handler broker did not start");
        std::thread::sleep(Duration::from_millis(25));
    };
    assert_ne!(worker_pid, broker_pid, "worker and broker PIDs must differ");
    let killed = unsafe { libc::kill(broker_pid as libc::pid_t, libc::SIGKILL) };
    assert_eq!(killed, 0, "failed to kill handler broker");

    let deadline = Instant::now() + Duration::from_secs(8);
    let recovered = loop {
        if let Ok(response) = http_get_with_timeout(&addr, "/", Duration::from_millis(500)) {
            if response.starts_with("HTTP/1.1 200") && response.contains("alive") {
                break true;
            }
        }
        if Instant::now() >= deadline {
            break false;
        }
        std::thread::sleep(Duration::from_millis(50));
    };

    let _ = server.kill();
    let _ = server.wait();
    assert!(recovered, "web worker did not recover after its broker died");
}

/// Verifies per-request reset of top-level PHP variables between two real HTTP
/// requests: each response body must be exactly "x" (not accumulated).
#[test]
fn web_reset_clears_globals_between_runs() {
    let dir = make_test_dir("web_reset");
    let src = "<?php $g = \"\"; $g = $g . \"x\"; echo $g;";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let r1 = http_get(&addr, "/");
    let r2 = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        r1.ends_with("x") || r1.ends_with("x\r\n0\r\n\r\n"),
        "first response body: {:?}",
        r1
    );
    assert!(
        r2.ends_with("x") || r2.ends_with("x\r\n0\r\n\r\n"),
        "second response body: {:?}",
        r2
    );
}

/// Returns a process's virtual size in KiB, as `ps` reports it on macOS and Linux alike.
fn process_virtual_kib(pid: u32) -> u64 {
    let output = Command::new("ps")
        .args(["-o", "vsz=", "-p", &pid.to_string()])
        .output()
        .expect("failed to read the worker's virtual size");
    String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse()
        .unwrap_or_else(|_| panic!("unreadable ps vsz output: {output:?}"))
}

/// A generator no root releases -- here one caught in a reference cycle -- is dropped with the
/// heap arena at the request boundary. Its 2 MB fiber stack used to go with it: mapped, never
/// unmapped, one more per request, until the worker hit the kernel's mapping limit. Symfony's
/// Twig pages left eight per request. The boundary now hands every such stack back.
#[test]
fn web_request_boundary_returns_unreleased_generator_stacks() {
    let dir = make_test_dir("web_generator_stacks");
    let src = r#"<?php
class Holder { public $gen; }
function cycle(Holder $h) { yield $h; yield 2; }
$h = new Holder();
$gen = cycle($h);
$gen->current();
$h->gen = $gen;
unset($h, $gen);
echo "ok";
"#;
    let bin = compile_web(&dir, src, "app");
    let addr = format!("127.0.0.1:{}", free_port());
    let server = spawn_server(&bin, &addr, "1");
    let worker = wait_for_direct_child_count(server.id(), 1)[0];
    for _ in 0..5 {
        assert!(raw_response_body(&http_get(&addr, "/")).contains("ok"));
    }
    let before = process_virtual_kib(worker);
    for _ in 0..100 {
        assert!(raw_response_body(&http_get(&addr, "/")).contains("ok"));
    }
    let grown = process_virtual_kib(worker).saturating_sub(before);
    // One leaked stack per request is 100 * 2 MiB here; allow a tenth of that for noise.
    assert!(grown < 20 * 1024, "the worker's virtual size grew by {grown} KiB over 100 requests");
}

/// Verifies per-request reset of an ordinary global used through `global $g`.
#[test]
fn web_reset_clears_ordinary_global_alias_between_requests() {
    let dir = make_test_dir("web_reset_global_alias");
    let src = r#"<?php
function write_global(): void { global $g; $g = 7; }
function read_global(): int { global $g; return $g ?? 0; }
if (isset($_GET["set"])) { write_global(); }
echo read_global();
"#;
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let r1 = http_get(&addr, "/?set=1");
    let r2 = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert!(r1.ends_with("7"), "first response body: {:?}", r1);
    assert!(r2.ends_with("0"), "second response leaked ordinary global: {:?}", r2);
}

/// Verifies the written marker behind `$GLOBALS` is per-request state too: a global created by
/// one request must not appear in the next request's projection after its payload is released.
#[test]
fn web_reset_clears_globals_written_marker_between_requests() {
    let dir = make_test_dir("web_reset_global_marker");
    let src = r#"<?php
if (isset($_GET["set"])) { $GLOBALS["leak"] = 1; }
echo array_key_exists("leak", $GLOBALS) ? "y" : "n";
"#;
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let r1 = http_get(&addr, "/?set=1");
    let r2 = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert!(r1.ends_with('y'), "first response body: {:?}", r1);
    assert!(
        r2.ends_with('n'),
        "second request leaked a written global marker: {:?}",
        r2
    );
}

/// Verifies that a regex error recorded by one request is not reported by the next one.
#[test]
fn web_reset_clears_preg_last_error_between_requests() {
    let _eval = crate::with_eval();
    let dir = make_test_dir("web_reset_preg_error");
    let src = r#"<?php
if (isset($_GET["bad"])) { preg_match('/./u', "\xff"); }
echo preg_last_error();
"#;
    let bin = compile_web_with_regex(&dir, src, "app", &[]);
    let addr = format!("127.0.0.1:{}", free_port());
    let mut child = spawn_server(&bin, &addr, "1");
    let r1 = http_get(&addr, "/?bad=1");
    let r2 = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(raw_response_body(&r1), "4", "first response: {r1:?}");
    assert_eq!(raw_response_body(&r2), "0", "second response leaked the regex error: {r2:?}");
}

/// Verifies that an eval regex error recorded by one request is not reported by the next one:
/// the request boundary clears the `preg_last_error()` state eval shares with compiled code.
#[test]
fn web_reset_clears_eval_preg_last_error_between_requests() {
    let _eval = crate::with_eval();
    let dir = make_test_dir("web_reset_eval_preg_error");
    let src = r#"<?php
$code = 'echo preg_last_error();';
if (isset($_GET["bad"])) { $code = 'preg_match("/./u", "\xff"); ' . $code; }
eval($code . ' // ' . count($_GET));
"#;
    // An opaque eval reaches PCRE2 only with the explicit regex capability.
    let bin = compile_web_with_regex(&dir, src, "app", &["--with-regex"]);
    let addr = format!("127.0.0.1:{}", free_port());
    let mut child = spawn_server(&bin, &addr, "1");
    let r1 = http_get(&addr, "/?bad=1");
    let r2 = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(raw_response_body(&r1), "4", "first response: {r1:?}");
    assert_eq!(raw_response_body(&r2), "0", "second response leaked the eval regex error: {r2:?}");
}

/// the static re-initialized to 0, so each response ends with "1".
#[test]
fn web_reset_clears_function_static() {
    let dir = make_test_dir("web_reset_static");
    let src = "<?php function c() { static $n = 0; $n++; return $n; } echo c();";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let r1 = http_get(&addr, "/");
    let r2 = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert!(r1.ends_with("1"), "first response body: {:?}", r1);
    assert!(r2.ends_with("1"), "second response body: {:?}", r2);
}

/// Verifies per-request reset of a static class property: each request must see
/// the property re-initialized to 0, so each response ends with "1".
#[test]
fn web_reset_clears_static_property() {
    let dir = make_test_dir("web_reset_prop");
    let src = "<?php class C { public static int $n = 0; } C::$n = C::$n + 1; echo C::$n;";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let r1 = http_get(&addr, "/");
    let r2 = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert!(r1.ends_with("1"), "first response body: {:?}", r1);
    assert!(r2.ends_with("1"), "second response body: {:?}", r2);
}

/// Verifies an output buffer left open by one request is discarded before the next
/// request runs. `_ob_level` gates every `ob_*` operation and every terminal write's
/// capture branch, so a stale level would route the next request's output into heap
/// storage that `__rt_web_reset` already reclaimed.
#[test]
fn web_reset_discards_output_buffers_between_requests() {
    let dir = make_test_dir("web_reset_output_buffer");
    let src = r#"<?php
if (($_SERVER["REQUEST_URI"] ?? "") === "/leave") {
    ob_start();
    echo "LEFTOVER";
} else {
    $level = ob_get_level();
    $stale = $level > 0 ? ob_get_clean() : "";
    echo "level=", $level, ";stale=", $stale;
}
"#;
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let _ = http_get(&addr, "/leave");
    let r2 = http_get(&addr, "/check");
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        r2.ends_with("level=0;stale="),
        "second request inherited the previous output buffer: {:?}",
        r2
    );
    assert!(
        !r2.contains("LEFTOVER"),
        "second request read stale buffered bytes: {:?}",
        r2
    );
}

/// Verifies the request-scoped stream context options are cleared between requests.
/// `stream_context_create()` stores its options hash in a process-global slot; the
/// hash is request memory, so leaving it published would let a later request read or
/// free a reclaimed pointer. The pre-fix sequence crashed the worker with SIGSEGV.
#[test]
fn web_reset_clears_stream_context_between_requests() {
    let dir = make_test_dir("web_reset_stream_context");
    let src = r#"<?php
if (($_SERVER["REQUEST_URI"] ?? "") === "/set") {
    stream_context_create(["http" => ["header" => "X-Leak: req1"]]);
    echo "set";
} else {
    $opts = stream_context_get_options(stream_context_get_default());
    echo "opts=", json_encode($opts);
}
"#;
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let r1 = http_get(&addr, "/set");
    let r2 = http_get(&addr, "/get");
    let _ = child.kill();
    let _ = child.wait();
    assert!(r1.ends_with("set"), "first response body: {:?}", r1);
    assert!(
        r2.ends_with("opts=[]") || r2.ends_with("opts={}"),
        "second request inherited stream context options: {:?}",
        r2
    );
    assert!(
        !r2.contains("X-Leak"),
        "second request leaked the previous stream context: {:?}",
        r2
    );
}

/// Verifies state created by a destructor during the request reset cannot survive into
/// the next handler. Static-property release runs PHP destructors inside `__rt_web_reset`;
/// this destructor re-opens an output buffer and publishes a fresh stream context after
/// the early clears, so only the final clear before `emit_heap_arena_reset` prevents the
/// next request from observing pointers into the arena it is about to reclaim.
#[test]
fn web_reset_clears_state_created_by_destructors_during_reset() {
    let dir = make_test_dir("web_reset_destructor_residue");
    let src = r#"<?php
class ResetResidue {
    public function __destruct() {
        stream_context_create(["http" => ["header" => "X-Residue: 1"]]);
        ob_start();
        echo "RESIDUE";
    }
}
class ResetResidueHolder {
    public static $value = null;
}
ResetResidueHolder::$value = new ResetResidue();
if (($_SERVER["REQUEST_URI"] ?? "") === "/first") {
    echo "first";
} else {
    $level = ob_get_level();
    $stale = $level > 0 ? ob_get_clean() : "";
    $opts = stream_context_get_options(stream_context_get_default());
    echo "level=", $level, ";stale=", $stale, ";opts=", json_encode($opts);
}
"#;
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let r1 = http_get(&addr, "/first");
    let r2 = http_get(&addr, "/check");
    let _ = child.kill();
    let _ = child.wait();
    assert!(r1.ends_with("first"), "first response body: {:?}", r1);
    assert!(
        r2.ends_with("level=0;stale=;opts=[]") || r2.ends_with("level=0;stale=;opts={}"),
        "second request inherited state created by the reset destructor: {:?}",
        r2
    );
    assert!(
        !r2.contains("RESIDUE") && !r2.contains("X-Residue"),
        "second request leaked reset-destructor state: {:?}",
        r2
    );
}

/// Verifies the tick functions die with the request that registered them: the destructor of
/// an object only a tick function's arguments hold prints into that response, not into the
/// next one (`php -S` answers `reg;[dtor a]`, then `plain;`).
#[test]
fn web_tick_functions_are_released_at_the_end_of_their_request() {
    let dir = make_test_dir("web_tick_release");
    let src = r#"<?php
class T {
    public function __construct(public string $n) {}
    public function __destruct() { echo "[dtor {$this->n}]"; }
}
if (($_SERVER["REQUEST_URI"] ?? "") === "/reg") {
    register_tick_function(function ($t) {}, new T('a'));
    echo "reg;";
} else {
    echo "plain;";
}
"#;
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let r1 = http_get(&addr, "/reg");
    let r2 = http_get(&addr, "/plain");
    let _ = child.kill();
    let _ = child.wait();
    assert!(r1.ends_with("reg;[dtor a]"), "first response body: {:?}", r1);
    assert!(r2.ends_with("plain;"), "second response body: {:?}", r2);
}

/// Verifies a defaultless static property survives being assigned again on a later request.
///
/// `__rt_web_reset` releases what the property holds and leaves the pointer in the slot, and the
/// next request's prologue marks the property uninitialized again. A store releases whatever the
/// value word holds before overwriting it, so that leftover pointer used to be freed a second
/// time -- by then the arena had handed the same address to this request's own strings, and the
/// store quietly freed one of them. Symfony's `Container::get` is this exact shape and its
/// worker died with a segmentation fault on the second request.
#[test]
fn web_reset_leaves_no_stale_pointer_behind_an_uninitialized_static_property() {
    let dir = make_test_dir("web_reset_uninit_prop");
    let src = concat!(
        "<?php class Box { private static $make;",
        " public static function make(string $id): string { return \"made:\" . $id; }",
        " public static function get(string $id): string {",
        "  return (self::$make ??= self::make(...))($id); } }",
        " $pad = [];",
        " for ($i = 0; $i < 8; $i++) { $pad[] = \"padding-\" . $i; }",
        " echo Box::get($pad[3]), \"|\", implode(\",\", $pad);",
    );
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let responses = [
        http_get(&addr, "/"),
        http_get(&addr, "/"),
        http_get(&addr, "/"),
    ];
    let _ = child.kill();
    let _ = child.wait();
    let expected =
        "made:padding-3|padding-0,padding-1,padding-2,padding-3,padding-4,padding-5,padding-6,padding-7";
    for (index, response) in responses.iter().enumerate() {
        assert!(
            response.ends_with(expected),
            "request {} body: {:?}",
            index + 1,
            response
        );
    }
}

/// Verifies that "Hello World" is served as the response body.
#[test]
fn web_server_serves_echo_body() {
    let dir = make_test_dir("web_echo");
    let bin = compile_web(&dir, "<?php echo \"Hello World\";", "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert!(resp.ends_with("Hello World"), "response: {:?}", resp);
}

/// Verifies that the binary exits nonzero and prints "--listen" to stderr when
/// no --listen argument is supplied.
#[test]
fn web_server_requires_listen() {
    let dir = make_test_dir("web_nolisten");
    let bin = compile_web(&dir, "<?php echo \"ok\";", "app");
    let output = Command::new(&bin)
        .output()
        .expect("failed to spawn web binary");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "expected nonzero exit when --listen is missing");
    assert!(stderr.contains("--listen"), "expected --listen in stderr: {:?}", stderr);
}

/// Verifies that with --workers 2, two sequential requests both succeed and
/// each response ends with "ok".
#[test]
fn web_server_multiple_workers() {
    let dir = make_test_dir("web_multi");
    let bin = compile_web(&dir, "<?php echo \"ok\";", "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "2");
    let r1 = http_get(&addr, "/");
    let r2 = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert!(r1.ends_with("ok"), "first response: {:?}", r1);
    assert!(r2.ends_with("ok"), "second response: {:?}", r2);
}

/// Two workers must actually share the listening socket.
///
/// Darwin's `SO_REUSEPORT` sends every connection from one client address to
/// the same socket, so per-worker sockets answered the whole suite from one
/// process while the other workers idled. The shared listener is only useful if
/// it distributes work, which this asserts by collecting the PHP process id from
/// concurrent responses.
#[test]
fn web_workers_share_the_listener() {
    let dir = make_test_dir("web_workers_share");
    let bin = compile_web(&dir, "<?php echo getmypid();", "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "2");
    let mut pids = std::collections::HashSet::new();
    for _ in 0..4 {
        let handles: Vec<_> = (0..8)
            .map(|_| {
                let addr = addr.clone();
                std::thread::spawn(move || http_get(&addr, "/"))
            })
            .collect();
        for handle in handles {
            let response = handle.join().expect("request thread panicked");
            if let Some(body) = response.split("\r\n\r\n").nth(1) {
                pids.insert(body.trim().to_string());
            }
        }
        if pids.len() >= 2 {
            break;
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    assert!(pids.len() >= 2, "only one worker served requests: {pids:?}");
}

/// Sends one HTTP/1.1 request and returns it with any complete chunked body decoded.
fn http_request(addr: &str, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> String {
    use std::io::{Read, Write};
    let mut s = std::net::TcpStream::connect(addr).unwrap();
    let mut req = format!("{} {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n", method, path, addr);
    for (k, v) in headers { req.push_str(&format!("{}: {}\r\n", k, v)); }
    req.push_str(&format!("Content-Length: {}\r\n\r\n{}", body.len(), body));
    s.write_all(req.as_bytes()).unwrap();
    let mut buf = String::new();
    s.read_to_string(&mut buf).unwrap();
    normalize_complete_http_response(buf)
}

/// Like `http_request` GET, but tolerates a refused/reset connection (returns the
/// empty string). Used while a worker is crashing/respawning.
fn try_http_get(addr: &str, path: &str) -> String {
    use std::io::{Read, Write};
    let Ok(mut s) = std::net::TcpStream::connect(addr) else {
        return String::new();
    };
    let req = format!("GET {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n", path, addr);
    if s.write_all(req.as_bytes()).is_err() {
        return String::new();
    }
    let mut buf = String::new();
    let _ = s.read_to_string(&mut buf);
    normalize_complete_http_response(buf)
}

/// A SIGKILLed master must not leave workers holding the port, and the workers
/// must exit so a supervisor restart can bind immediately.
#[cfg(target_vendor = "apple")]
#[test]
fn web_master_sigkill_releases_port_and_workers() {
    let dir = make_test_dir("web_master_sigkill");
    let bin = compile_web(&dir, "<?php echo 'ok';", "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let mut server = spawn_server(&bin, &addr, "2");
    let master = server.id();
    let workers = wait_for_direct_child_count(master, 2);
    unsafe { libc::kill(master as libc::pid_t, libc::SIGKILL); }
    let _ = server.wait();

    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let live = workers
            .iter()
            .copied()
            .filter(|pid| process_exists(*pid))
            .collect::<Vec<_>>();
        if live.is_empty() {
            break;
        }
        if Instant::now() >= deadline {
            for pid in &live {
                unsafe { libc::kill(*pid as libc::pid_t, libc::SIGKILL); }
            }
            panic!("workers survived a master SIGKILL: {live:?}");
        }
        std::thread::sleep(Duration::from_millis(50));
    }

    // A fresh master must bind the same address; the old workers no longer
    // hold the listener.
    let mut restarted = spawn_server(&bin, &addr, "1");
    let response = http_get(&addr, "/");
    assert_eq!(raw_response_body(&response).trim(), "ok");
    let _ = restarted.kill();
    let _ = restarted.wait();
    let _ = fs::remove_dir_all(&dir);
}

/// Verifies the extern getters are callable from --web PHP and return request data.
#[test]
fn web_extern_method_getter() {
    let dir = make_test_dir("web_extern_method");
    let bin = compile_web(&dir, "<?php echo elephc_web_method();", "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_request(&addr, "POST", "/", &[], "");
    let _ = child.kill(); let _ = child.wait();
    assert!(resp.ends_with("POST"), "body: {:?}", resp);
}

/// Verifies a superglobal is READABLE inside a function without `global` (full
/// visibility + global-storage routing). Now that $_SERVER is populated by the
/// prelude, asserts the body is the actual REQUEST_METHOD ("DELETE").
#[test]
fn web_superglobal_visible_in_function() {
    let dir = make_test_dir("web_sg_fn");
    let src = "<?php function rm() { return $_SERVER['REQUEST_METHOD'] ?? 'unset'; } echo rm();";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_request(&addr, "DELETE", "/", &[], "");
    let _ = child.kill();
    let _ = child.wait();
    assert!(resp.ends_with("DELETE"), "body: {:?}", resp);
}

/// Verifies a returned array can retain a live alias to a request superglobal.
#[test]
fn web_array_reference_tracks_superglobal_reassignment() {
    let dir = make_test_dir("web_superglobal_array_reference");
    let src = r#"<?php
function request_data(): array {
    return ['session' => &$_SESSION];
}
$request = request_data();
$_SESSION = ['token' => 'updated'];
echo $request['session']['token'];
"#;
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert!(resp.ends_with("updated"), "body: {:?}", resp);
}

/// Boxed replacements retain native request-global storage and independent previous aliases.
#[test]
fn web_boxed_array_reassignment_keeps_request_superglobals_native() {
    let source = r#"<?php
function request_value(mixed $value): mixed { return $value; }
function install_request_values(mixed $value): void { $_REQUEST = $value; }
function empty_request_array(): array { return array(); }
function request_array_input(mixed $value): array {
    if (!is_array($value)) return array();
    return (array) $value;
}
function merge_request_arrays(array $arrays): array {
    $result = empty_request_array();
    foreach ($arrays as $value) {
        $source = request_array_input($value);
        foreach ($source as $key => $item) {
            if (is_int($key)) $result[] = $item;
            else $result[(string) $key] = $item;
        }
    }
    return $result;
}
function normalize_request_values(mixed $value): mixed {
    foreach ((array) $value as $key => $item) {
        if (is_array($item)) $value[$key] = normalize_request_values($item);
        elseif (is_string($item)) $value[$key] = addslashes($item);
    }
    return $value;
}
function replace_request_values(): void {
    $previous = $_GET;
    install_request_values(merge_request_arrays(array($_GET, $_POST)));
    $merged_count = count($_REQUEST);
    $merged_before = $_REQUEST['before'] ?? 'missing';
    $_GET = request_value(json_decode('{"changed":"cafés","0":"zero","nested":{"ok":true}}', true));
    $_GET = normalize_request_values($_GET);
    $_SERVER = normalize_request_values($_SERVER);
    echo $_SERVER['REQUEST_URI'], "\n", $merged_count, "\n", $merged_before, "\n",
        json_encode($_GET, JSON_UNESCAPED_UNICODE), "\n", ($previous['before'] ?? 'missing');
}
replace_request_values();
"#;
    for optimization in ["on", "off"] {
        let dir = make_test_dir("web_boxed_request_globals");
        let option = format!("--ir-opt={optimization}");
        let bin = compile_web_with_flags(&dir, source, "app", &[&option, "--web-isolation=request"]);
        let addr = format!("127.0.0.1:{}", free_port());
        let mut server = spawn_server(&bin, &addr, "1");
        for (path, count, merged, previous) in [
            ("/probe", 0, "missing", "missing"),
            ("/probe?before=one", 1, "one", "one"),
            ("/probe?before=two", 1, "two", "two"),
            ("/probe?before=one", 1, "one", "one"),
        ] {
            let response = http_get(&addr, path);
            let json = r#"{"changed":"cafés","0":"zero","nested":{"ok":true}}"#;
            assert_eq!(
                raw_response_body(&response),
                format!("{path}\n{count}\n{merged}\n{json}\n{previous}"),
                "IR {optimization}",
            );
        }
        let _ = server.kill();
        let _ = server.wait();
        fs::remove_dir_all(&dir).unwrap();
    }
}

/// Top-level `define()` constants keep their values inside functions under the `--web` catch-all.
#[test]
fn web_top_level_define_constants_keep_their_type_in_functions() {
    let source = r#"<?php
define('WEB_BASE_DIR', __DIR__ . '/site/');
define('WEB_PLUGIN_DIR', WEB_BASE_DIR . 'plugins');
define('WEB_PLUGIN_LABEL', 'plugins');
function plugin_folder(string $folder): string {
    return ltrim(substr($folder, strlen(WEB_PLUGIN_DIR)), '/');
}
function plugin_label(): string { return gettype(WEB_PLUGIN_LABEL) . ':' . WEB_PLUGIN_LABEL; }
echo plugin_folder(WEB_PLUGIN_DIR . '/akismet/akismet.php'), "\n", plugin_label();
"#;
    let dir = make_test_dir("web_define_constants");
    let bin = compile_web_with_flags(&dir, source, "app", &["--web-isolation=request"]);
    let addr = format!("127.0.0.1:{}", free_port());
    let mut server = spawn_server(&bin, &addr, "1");
    for _ in 0..2 {
        let response = http_get(&addr, "/");
        assert_eq!(raw_response_body(&response), "akismet/akismet.php\nstring:plugins");
    }
    let _ = server.kill();
    let _ = server.wait();
    fs::remove_dir_all(&dir).unwrap();
}

/// Verifies a router storing an interface-typed handler survives repeated web requests.
#[test]
fn web_router_interface_handler_survives_repeated_requests() {
    let dir = make_test_dir("web_router_iface");
    let src = r#"<?php
class Request {
    public string $method;
    public string $path;
    public function __construct() {
        $this->method = $_SERVER['REQUEST_METHOD'] ?? 'GET';
        $uri = $_SERVER['REQUEST_URI'] ?? '/';
        $cut = strpos($uri, '?');
        $this->path = $cut === false ? $uri : substr($uri, 0, $cut);
    }
    public function segment(int $index, string $default = ''): string {
        $n = 0;
        foreach (explode('/', $this->path) as $part) {
            if ($part === '') { continue; }
            if ($n === $index) { return $part; }
            $n++;
        }
        return $default;
    }
}
interface Handler { public function handle(Request $request): void; }
class Hello implements Handler {
    public function handle(Request $request): void {
        echo 'Hello, ' . $request->segment(1, 'world') . "\n";
    }
}
class Route {
    public string $method;
    public string $pattern;
    public Handler $handler;
    public function __construct(string $method, string $pattern, Handler $handler) {
        $this->method = $method;
        $this->pattern = $pattern;
        $this->handler = $handler;
    }
    public function matches(Request $request): bool {
        return $this->method === $request->method;
    }
    public function run(Request $request): void {
        $this->handler->handle($request);
    }
}
class Router {
    private array $routes = [];
    public function add(string $method, string $pattern, Handler $handler): void {
        $this->routes[] = new Route($method, $pattern, $handler);
    }
    public function dispatch(Request $request): void {
        foreach ($this->routes as $route) {
            if (!$route->matches($request)) { continue; }
            $route->run($request);
            return;
        }
        echo 'missing';
    }
}
$router = new Router();
$router->add('GET', '/hello/:name', new Hello());
$router->dispatch(new Request());
"#;
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    for i in 0..25 {
        let resp = http_get(&addr, "/hello/ada");
        assert!(
            resp.ends_with("Hello, ada\n"),
            "response {i} body: {:?}",
            resp
        );
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// Verifies $_SERVER is populated from the request line and headers.
#[test]
fn web_server_superglobal_populated() {
    let dir = make_test_dir("web_server_sg");
    let src = "<?php echo $_SERVER['REQUEST_METHOD'] . ' ' . $_SERVER['REQUEST_URI'];";
    let bin = compile_web(&dir, src, "app");
    let port = free_port(); let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_request(&addr, "GET", "/foo?a=1", &[], "");
    let _ = child.kill(); let _ = child.wait();
    assert!(resp.ends_with("GET /foo?a=1"), "body: {:?}", resp);
}

/// Verifies a request superglobal survives closure argument collection and runtime spreading.
#[test]
fn web_runtime_closure_spread_preserves_superglobal_string_values() {
    let dir = make_test_dir("web_runtime_closure_superglobal");
    let src = r#"<?php
class Loader {
    private array $values = [];
    private string $data = '';

    private function parse(): array {
        $path = __DIR__.'/runtime-context.env';
        file_put_contents($path, 'APP_ENV=dev');
        $this->data = str_replace(["\r\n", "\r"], "\n", file_get_contents($path));
        $this->values['APP_ENV'] = substr($this->data, 8);
        try {
            return $this->values;
        } finally {
            $this->values = [];
            $this->data = '';
        }
    }

    public function load(): void {
        foreach ($this->parse() as $name => $value) {
            $_ENV[$name] = $value;
            $_SERVER[$name] = $value;
        }
    }
}
(new Loader())->load();
$_SERVER += $_ENV;
class Application {
    public function __construct(string $environment) { echo $environment; }
}
$app = static function (array $context): void { new Application($context['APP_ENV']); };
$arguments = static function (): array { return [$_SERVER]; };
[$app, $args] = [$app, $arguments()];
$app(...$args);
"#;
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let mut child = spawn_server(&bin, &addr, "1");
    let response = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert!(response.ends_with("dev"), "unexpected response: {response:?}");
}

/// Verifies a captured runtime resolver closure preserves multiple environment strings.
///
/// A resolver-style closure returns a context array built from request globals after
/// several writes and an array union. The downstream callable must receive every
/// string intact when its spread arguments are materialized.
#[test]
fn web_runtime_resolver_closure_preserves_multiple_environment_strings() {
    let dir = make_test_dir("web_runtime_resolver_environment_context");
    let src = r#"<?php
class EnvironmentLoader {
    private array $values = [];
    private string $data = '';

    public function load(): void {
        $path = __DIR__.'/environment-context.env';
        file_put_contents($path, "APP_ENV=dev\nAPP_DEBUG=1\nAPP_SECRET=fixture-secret\nAPP_RUNTIME=runtime-class");
        $this->data = str_replace(["\r\n", "\r"], "\n", file_get_contents($path));
        foreach (explode("\n", $this->data) as $line) {
            $parts = explode('=', $line, 2);
            $this->values[$parts[0]] = $parts[1];
        }
        try {
            foreach ($this->values as $name => $value) {
                $_ENV[$name] = $value;
                $_SERVER[$name] = $value;
            }
        } finally {
            $this->values = [];
            $this->data = '';
        }
        $_SERVER += $_ENV;
    }
}

class Resolver {
    public function __construct(private \Closure $application) {}

    public function resolve(): array {
        $parameters = [true];
        $arguments = function () use ($parameters): array {
            $resolved = [];
            foreach ($parameters as $_) {
                $resolved[] = $_SERVER;
            }
            return $resolved;
        };

        return [$this->application, $arguments()];
    }
}

(new EnvironmentLoader())->load();
$application = static function (array $context): void {
    echo $context['APP_ENV'], ':', $context['APP_DEBUG'], ':', $context['APP_SECRET'], ':', $context['APP_RUNTIME'];
};
[$application, $arguments] = (new Resolver($application(...)))->resolve();
$application(...$arguments);
"#;
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let mut child = spawn_server(&bin, &addr, "1");
    let response = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        response.ends_with("dev:1:fixture-secret:runtime-class"),
        "unexpected response: {response:?}"
    );
}

/// Verifies entry-script server variables identify the compiled front controller.
#[test]
fn web_server_script_superglobals_match_compiled_entrypoint() {
    let dir = make_test_dir("web_server_script_sg");
    let src = "<?php echo $_SERVER['SCRIPT_FILENAME'] . '|' . $_SERVER['DOCUMENT_ROOT'] . '|' . $_SERVER['SCRIPT_NAME'] . '|' . $_SERVER['PHP_SELF'];";
    let bin = compile_web(&dir, src, "app");
    let entry = dir.join("app.php").canonicalize().unwrap();
    let expected = format!(
        "{}|{}|/app.php|/app.php",
        entry.display(),
        entry.parent().unwrap().display(),
    );
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_request(&addr, "GET", "/", &[], "");
    let _ = child.kill();
    let _ = child.wait();
    assert!(resp.ends_with(&expected), "body: {:?}", resp);
}

/// Verifies dynamic eval fragments inherit request superglobals through the bridge.
#[test]
fn web_dynamic_eval_sees_request_superglobals() {
    let _eval = crate::with_eval();
    let dir = make_test_dir("web_dynamic_eval_superglobal");
    let src = "<?php eval($_GET['code']);";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let code = "echo%20empty%28%24_SERVER%5B%27SCRIPT_FILENAME%27%5D%29%20%3F%20%27empty%27%20%3A%20basename%28%24_SERVER%5B%27SCRIPT_FILENAME%27%5D%29%3B";
    let resp = http_request(&addr, "GET", &format!("/?code={code}"), &[], "");
    let _ = child.kill();
    let _ = child.wait();
    assert!(resp.ends_with("app.php"), "body: {:?}", resp);
}

/// Verifies a web eval call can reflect a callable, return an interface object with two closures, and invoke it.
#[test]
fn web_eval_reflected_callable_method_returns_closure_pair() {
    let _eval = crate::with_eval();
    let dir = make_test_dir("web_eval_reflected_callable");
    let src = r#"<?php
interface WebEvalResolver {
    public function resolve(): string;
}

class WebEvalClosureResolver implements WebEvalResolver {
    public function __construct(
        private readonly Closure $callable,
        private readonly Closure $arguments,
    ) {}

    public function resolve(): string {
        return ($this->callable)(...($this->arguments)());
    }
}

class WebEvalRuntime {
    public function getResolver(
        callable $callable,
        ?ReflectionFunction $reflector = null,
    ): WebEvalResolver {
        $callable = $callable(...);
        $reflector ??= new ReflectionFunction($callable);
        $parameters = [];
        $arguments = function () use ($parameters): array { return $parameters; };

        return new WebEvalClosureResolver($callable, $arguments);
    }
}

echo eval('$runtime = new WebEvalRuntime();
$callback = static function (): string { return "ok"; };
echo $runtime->getResolver($callback)->resolve();');
"#;
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let mut child = spawn_server(&bin, &addr, "1");
    let response = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();

    assert!(response.ends_with("ok"), "response: {response:?}");
}

/// Verifies an eval-declared grandchild invokes an inherited AOT constructor by its declaring class.
#[test]
fn web_eval_dynamic_grandchild_constructs_through_aot_ancestor() {
    let _eval = crate::with_eval();
    let dir = make_test_dir("web_eval_dynamic_grandchild_constructor");
    let src = r#"<?php
interface WebEvalConstructorParent {}

abstract class WebEvalConstructorOwner {
    public function __construct(
        ?string $name,
        ?WebEvalConstructorParent $parent = null,
    ) {
        echo $name;
    }
}

class WebEvalConstructorAotParent extends WebEvalConstructorOwner {}

echo eval('class WebEvalConstructorDynamicMiddle extends WebEvalConstructorAotParent {}
class WebEvalConstructorDynamicLeaf extends WebEvalConstructorDynamicMiddle {}
$node = new WebEvalConstructorDynamicLeaf("ok");
');
"#;
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let mut child = spawn_server(&bin, &addr, "1");
    let response = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();

    assert!(response.ends_with("ok"), "response: {response:?}");
}

/// Verifies a null-context runtime include inherits AOT constructor metadata from its seed context.
#[test]
fn web_runtime_include_fallback_inherits_aot_constructor_metadata() {
    let _eval = crate::with_eval();
    let dir = make_test_dir("web_runtime_include_fallback_metadata");
    let included = dir.join("loaded.php");
    fs::write(
        &included,
        r#"<?php
class WebFallbackMetadataDynamic extends WebFallbackMetadataAotParent {}
$node = new WebFallbackMetadataDynamic("ok");
"#,
    )
    .expect("write runtime include fixture");
    let src = r#"<?php
interface WebFallbackMetadataParent {}

abstract class WebFallbackMetadataOwner {
    public function __construct(
        ?string $name,
        ?WebFallbackMetadataParent $parent = null,
    ) {
        echo $name;
    }
}

class WebFallbackMetadataAotParent extends WebFallbackMetadataOwner {}

function web_fallback_metadata_seed(): void {
    eval('');
}

function web_fallback_metadata_include(string $path): void {
    include $path;
}

web_fallback_metadata_seed();
web_fallback_metadata_include($_GET['file']);
"#;
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let mut child = spawn_server(&bin, &addr, "1");
    let response = http_get(&addr, &format!("/?file={}", included.display()));
    let _ = child.kill();
    let _ = child.wait();

    assert!(response.ends_with("ok"), "response: {response:?}");
}

/// Verifies a runtime include materializing an AOT-known class preserves its exact backing class.
#[test]
fn web_runtime_include_materializes_known_class_with_exact_aot_backing() {
    let _eval = crate::with_eval();
    let dir = make_test_dir("web_runtime_include_materialized_aot_class");
    let included = dir.join("loaded.php");
    fs::write(
        &included,
        r#"<?php
class WebMaterializedBackingDynamic extends WebMaterializedBackingAotParent {}
$node = new WebMaterializedBackingDynamic('ok');
echo $node->fluent() instanceof WebMaterializedBackingDynamic ? '' : 'bad';
"#,
    )
    .expect("write materialized runtime include fixture");
    let src = r#"<?php
interface WebMaterializedBackingParent {}

abstract class WebMaterializedBackingOwner {
    public function __construct(
        ?string $name,
        ?WebMaterializedBackingParent $parent = null,
    ) {
        echo $name;
    }

    public function fluent(): static {
        return $this;
    }
}

class WebMaterializedBackingAotParent extends WebMaterializedBackingOwner {}

if (false) {
    include __DIR__ . '/loaded.php';
}

function web_materialized_backing_seed(): void {
    eval('');
}

function web_materialized_backing_include(string $path): void {
    include $path;
}

web_materialized_backing_seed();
web_materialized_backing_include($_GET['file']);
"#;
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let mut child = spawn_server(&bin, &addr, "1");
    let response = http_get(&addr, &format!("/?file={}", included.display()));
    let _ = child.kill();
    let _ = child.wait();

    assert!(response.ends_with("ok"), "response: {response:?}");
}

/// Verifies an AOT dynamic class-string construction keeps a fluent static return in a property.
#[test]
fn web_aot_dynamic_class_string_construction_keeps_fluent_property_result() {
    let dir = make_test_dir("web_aot_dynamic_class_string_fluent");
    let src = r#"<?php
class WebDynamicChainNode {
    public function setParent(object $parent): static {
        return $this;
    }

    public function getNode(): string {
        return 'ok';
    }
}

class WebDynamicChainBuilder {
    private ?WebDynamicChainNode $root = null;

    public function __construct(string $type) {
        $classes = ['node' => WebDynamicChainNode::class];
        $class = $classes[$type];
        $this->root = (new $class())->setParent($this);
    }

    public function build(): string {
        return $this->root->getNode();
    }
}

echo (new WebDynamicChainBuilder('node'))->build();
"#;
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let mut child = spawn_server(&bin, &addr, "1");
    let response = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();

    assert!(response.ends_with("ok"), "response: {response:?}");
}

/// Verifies a dense AOT class set uses the eval bridge instead of expanding every class string.
#[test]
fn web_dense_aot_dynamic_class_string_construction_uses_compact_bridge_dispatch() {
    let dir = make_test_dir("web_dense_aot_dynamic_class_string");
    let mut src = String::from(
        r#"<?php
interface WebDenseDynamicNewParent {}

class WebDenseDynamicNewBase {
    private string $value;
    protected ?WebDenseDynamicNewParent $parent = null;

    public function __construct(array $values, ?WebDenseDynamicNewParent $parent = null) {
        $this->value = $values['value'];
        $this->parent = $parent;
    }

    public function setParent(WebDenseDynamicNewParent $parent): static {
        $this->parent = $parent;

        return $this;
    }

    public function value(): string {
        return $this->value;
    }
}

class WebDenseDynamicNewCollection extends WebDenseDynamicNewBase implements WebDenseDynamicNewParent {
    private array $children = [];

    public function append(WebDenseDynamicNewBase $node): static {
        $this->children['node'] = $node->setParent($this);

        return $this;
    }

    public function createNode(): string {
        foreach ($this->children as $child) {
            $child->parent = $this;

            return $child->value();
        }

        return 'missing';
    }
}
"#,
    );
    for index in 0..48 {
        src.push_str(&format!(
            "class WebDenseDynamicNew{index} extends WebDenseDynamicNewBase {{}}\n"
        ));
    }
    src.push_str("$classes = [\n");
    for index in 0..48 {
        src.push_str(&format!("    '{index}' => WebDenseDynamicNew{index}::class,\n"));
    }
    src.push_str(
        r#"];
$class = $classes[$_GET['class'] ?? '47'];
$collection = new WebDenseDynamicNewCollection(['value' => 'collection']);
$collection->append(new $class(['value' => 'ok']));
echo $collection->createNode();
"#,
    );

    let bin = compile_web(&dir, &src, "app");
    let asm = fs::read_to_string(bin.with_extension("s")).expect("read generated assembly");
    assert!(
        !asm.contains("_eir_main_dynamic_new_mixed_case_"),
        "dense dynamic construction must avoid per-class AOT dispatch"
    );
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let mut child = spawn_server(&bin, &addr, "1");
    let response = http_get(&addr, "/?class=47");
    let _ = child.kill();
    let _ = child.wait();

    assert!(response.ends_with("ok"), "response: {response:?}");
}

/// Verifies a compact dynamic-new result survives a BuilderAware parent/clone flow into children.
#[test]
fn web_dense_dynamic_node_builder_flow_keeps_child_for_create_node() {
    let dir = make_test_dir("web_dense_dynamic_node_builder");
    let mut src = String::from(
        r#"<?php
interface WebDenseNodeParent {}

interface WebDenseRuntimeNode {}

interface WebDenseBuilderAware {
    public function setBuilder(WebDenseNodeBuilder $builder): void;
}

class WebDenseNodeBase {
    protected ?string $name = null;
    protected object $normalization;
    protected object $validation;
    protected mixed $defaultValue;
    protected bool $default = false;
    protected bool $required = false;
    protected array $deprecation = [];
    protected object $merge;
    protected bool $allowEmptyValue = true;
    protected mixed $nullEquivalent = null;
    protected mixed $trueEquivalent = true;
    protected mixed $falseEquivalent = false;
    protected string $pathSeparator = ".";
    protected WebDenseNodeParent|WebDenseRuntimeNode|null $parent = null;
    protected array $attributes = [];

    public function __construct(?string $name, ?WebDenseNodeParent $parent = null) {
        $this->name = $name;
        $this->parent = $parent;
    }

    public function setParent(WebDenseNodeParent $parent): static {
        $this->parent = $parent;

        return $this;
    }

    public function getNode(): string {
        return $this->name ?? 'missing';
    }
}

class WebDenseNodeRuntime implements WebDenseRuntimeNode {}

class WebDenseNodeCollection extends WebDenseNodeBase implements WebDenseNodeParent {
    private array $children = [];
    protected WebDenseNodeBase $prototype;

    public function append(mixed $node): static {
        $this->children[$node->name ?? ''] = $node->setParent($this);

        return $this;
    }

    public function createNode(): string {
        $result = 'missing';
        $node = new WebDenseNodeRuntime();

        foreach ($this->children as $child) {
            $child->parent = $node;
            $result = $child->getNode();
        }

        return $result;
    }

    public function prototype(WebDenseNodeBuilder $builder, string $type): WebDenseNodeBase {
        return $this->prototype = $builder->node('prototype', $type)->setParent($this);
    }

    public function createPrototype(): string {
        if (!isset($this->prototype)) {
            return 'missing';
        }

        return $this->prototype->getNode();
    }
}

class WebDenseNodeBuilder implements WebDenseNodeParent {
    private ?WebDenseNodeCollection $parent;
    private array $mapping;

    public function __construct(WebDenseNodeCollection $parent) {
        $this->parent = $parent;
        $this->mapping = [
"#,
    );
    for index in 0..48 {
        src.push_str(&format!("            '{index}' => WebDenseNode{index}::class,\n"));
    }
    src.push_str(
        r#"        ];
    }

    public function setParent(?WebDenseNodeCollection $parent): static {
        $this->parent = $parent;

        return $this;
    }

    public function append(WebDenseNodeBase $node): static {
        if ($node instanceof WebDenseBuilderAware) {
            $builder = clone $this;
            $builder->setParent(null);
            $node->setBuilder($builder);
        }

        if (null !== $this->parent) {
            $this->parent->append($node);
            $node->setParent($this);
        }

        return $this;
    }

    public function node(?string $name, string $type): WebDenseNodeBase {
        $class = $this->mapping[$type];
        $node = new $class($name);
        $this->append($node);

        return $node;
    }
}
"#,
    );
    for index in 0..48 {
        if index == 47 {
            src.push_str(
                r#"class WebDenseNode47 extends WebDenseNodeCollection implements WebDenseBuilderAware {
    private WebDenseNodeBuilder $builder;

    public function setBuilder(WebDenseNodeBuilder $builder): void {
        $this->builder = $builder;
    }
}
"#,
            );
        } else {
            src.push_str(&format!("class WebDenseNode{index} extends WebDenseNodeBase {{}}\n"));
        }
    }
    src.push_str(
        r#"
$root = new WebDenseNodeCollection('root');
$builder = new WebDenseNodeBuilder($root);
for ($i = 0; $i < 48; ++$i) {
    $builder->node('n'.$i, (string) $i);
}
for ($i = 0; $i < 48; ++$i) {
    $builder->node('duplicate', (string) $i);
}
$lastChild = $root->createNode();
$root->prototype($builder, '47');
echo $lastChild, ':', $root->createPrototype();
"#,
    );

    let bin = compile_web(&dir, &src, "app");
    let asm = fs::read_to_string(bin.with_extension("s")).expect("read generated assembly");
    assert!(
        !asm.contains("_eir_WebDenseNodeBuilder__node_dynamic_new_mixed_case_"),
        "dense node-builder construction must avoid per-class AOT dispatch"
    );
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let mut child = spawn_server(&bin, &addr, "1");
    let response = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();

    assert!(
        response.ends_with("duplicate:prototype"),
        "response: {response:?}"
    );
}

/// Verifies a retained fallback autoloader refreshes AOT metadata published after its creation.
#[test]
fn web_retained_fallback_autoloader_refreshes_aot_constructor_metadata() {
    let _eval = crate::with_eval();
    let dir = make_test_dir("web_retained_fallback_metadata");
    let loader = dir.join("loader.php");
    fs::write(
        &loader,
        r#"<?php
spl_autoload_register(static function (string $class): void {
    if ($class === 'WebDeferredMetadataDynamic') {
        eval('class WebDeferredMetadataDynamic extends WebDeferredMetadataAotParent {}');
    }
});
"#,
    )
    .expect("write deferred runtime autoloader fixture");
    let src = r#"<?php
interface WebDeferredMetadataParent {}

abstract class WebDeferredMetadataOwner {
    public function __construct(
        ?string $name,
        ?WebDeferredMetadataParent $parent = null,
    ) {
        echo $name;
    }

    public function fluent(): static {
        return $this;
    }
}

class WebDeferredMetadataAotParent extends WebDeferredMetadataOwner {}

function web_deferred_metadata_include(string $path): void {
    include $path;
}

function web_deferred_metadata_seed(): void {
    eval('');
}

function web_deferred_metadata_construct(): void {
    $node = new WebDeferredMetadataDynamic('ok');
    echo $node->fluent() instanceof WebDeferredMetadataDynamic ? '' : 'bad';
}

web_deferred_metadata_include($_GET['file']);
web_deferred_metadata_seed();
web_deferred_metadata_construct();
"#;
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let mut child = spawn_server(&bin, &addr, "1");
    let response = http_get(&addr, &format!("/?file={}", loader.display()));
    let _ = child.kill();
    let _ = child.wait();

    assert!(response.ends_with("ok"), "response: {response:?}");
}

/// Verifies a first-class method callable built by interpreted code is safe on the next request.
///
/// The closure's receiver edge is recorded in a process-wide registry keyed by the closure
/// object's address. The object and its receiver form a cycle, so nothing releases the entry
/// before the arena is wiped. The next request's closure lands at the same address, the stale
/// entry is "replaced", and its children are released -- by then they are that request's live
/// receiver. Laravel's `LoadConfiguration` does this with `$app->environment(...)`; its worker
/// died on the second or third request with heap corruption, "Target class [app] does not
/// exist" or "A facade root has not been set".
#[test]
fn web_interpreted_method_callable_survives_the_next_request() {
    let _eval = crate::with_eval();
    let dir = make_test_dir("web_method_callable_edge");
    fs::write(
        dir.join("boot.php"),
        r#"<?php
final class WebEdgeRepo
{
    public ?Closure $detector = null;

    public function __construct(private array $items) {}

    public function get(string $key, string $default): string
    {
        return $this->items[$key] ?? $default;
    }
}

final class WebEdgeBoot
{
    public function bootstrap(array $items): string
    {
        $config = new WebEdgeRepo($items);
        $config->detector = $config->get(...);
        return ($config->detector)('env', 'production') . ':' . $config->get('name', 'none');
    }
}
"#,
    )
    .expect("write runtime-loaded bootstrap fixture");
    // The include path is only known at run time, so the classes are interpreted.
    let src = r#"<?php
function web_edge_load(string $path): void { include $path; }
web_edge_load(__DIR__ . '/' . ($_GET['f'] ?? 'boot') . '.php');
$out = [];
for ($i = 0; $i < 4; $i++) {
    $out[] = (new WebEdgeBoot())->bootstrap(['env' => 'local' . $i, 'name' => 'demo']);
}
echo implode(',', $out);
"#;
    let bin = compile_web_with_flags(&dir, src, "app", &["--heap-debug"]);
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let mut child = spawn_server(&bin, &addr, "1");
    let responses: Vec<String> = (0..4).map(|_| http_get(&addr, "/")).collect();
    let _ = child.kill();
    let _ = child.wait();

    let expected = "local0:demo,local1:demo,local2:demo,local3:demo";
    for (index, response) in responses.iter().enumerate() {
        assert!(
            response.ends_with(expected),
            "request {} body: {:?}",
            index + 1,
            response
        );
    }
}

/// Verifies a `putenv()` lasts one request, as php restores the environment at request end.
///
/// The compiled `putenv` also copied its `NAME=value` string into the request heap and gave libc
/// that pointer, which libc keeps: once the next request reused the heap, the environment pointed
/// at someone else's bytes. Laravel's Dotenv `putenv()`s every `.env` entry on every request.
#[test]
fn web_putenv_does_not_outlive_its_request() {
    let dir = make_test_dir("web_putenv_request_scope");
    let src = r#"<?php
echo var_export(getenv('ELEPHC_WEB_PUTENV_PROBE'), true), '|';
putenv('ELEPHC_WEB_PUTENV_PROBE=request-' . str_repeat('x', 40));
$pad = [];
for ($i = 0; $i < 32; $i++) { $pad[] = str_repeat('p', 40 + $i); }
echo getenv('ELEPHC_WEB_PUTENV_PROBE'), '|', count($pad);
"#;
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let mut child = spawn_server(&bin, &addr, "1");
    let responses: Vec<String> = (0..3).map(|_| http_get(&addr, "/")).collect();
    let _ = child.kill();
    let _ = child.wait();

    let expected = format!("false|request-{}|32", "x".repeat(40));
    for (index, response) in responses.iter().enumerate() {
        assert!(
            response.ends_with(&expected),
            "request {} body: {:?}",
            index + 1,
            response
        );
    }
}

/// Verifies each request starts from php's default timezone, as `php -S` does.
///
/// Two request-boundary leaks met here. The environment restore removed the `TZ=UTC` the runtime
/// had applied for the first request, so later requests parsed local wall-clock strings in the
/// machine's own zone while still reporting UTC (symfony/demo's post dates showed an hour early
/// after the first page). And a request's `date_default_timezone_set()` carried into the next one.
/// The timestamps below are zone-dependent, so both leaks change the response.
#[test]
fn web_default_timezone_is_request_scoped() {
    let dir = make_test_dir("web_timezone_request_scope");
    let src = r#"<?php
if (isset($_GET['set'])) {
    date_default_timezone_set($_GET['set']);
}
$d = new DateTimeImmutable('2023-02-12 17:48:59');
echo date_default_timezone_get(), '|', $d->getTimestamp(), '|', date('H:i T', 1676224139);
"#;
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let mut child = spawn_server(&bin, &addr, "1");
    let responses: Vec<String> = ["/", "/", "/?set=Europe/Paris", "/"]
        .iter()
        .map(|path| http_get(&addr, path))
        .collect();
    let _ = child.kill();
    let _ = child.wait();

    let expected = [
        "UTC|1676224139|17:48 UTC",
        "UTC|1676224139|17:48 UTC",
        "Europe/Paris|1676220539|18:48 CET",
        "UTC|1676224139|17:48 UTC",
    ];
    for (index, (response, expected)) in responses.iter().zip(expected).enumerate() {
        assert!(
            response.ends_with(expected),
            "request {} body: {:?}",
            index + 1,
            response
        );
    }
}

/// An eval'd call into a compiled function runs the eval-to-native global sync, which stores the
/// eval scope's `$argc`/`$argv` boxes in program global storage no PHP code names. The web reset
/// never cleared that storage, so the second request's sync released the first request's box
/// after the arena reset had reclaimed it, and the heap-debug worker died on every other request.
#[test]
fn web_eval_native_call_global_sync_is_request_scoped() {
    let _eval = crate::with_eval();
    let dir = make_test_dir("web_eval_native_global_sync");
    let src = r#"<?php
final class Holder {
    public function __construct(private string $n) {}
    public function name(): string { return $this->n; }
}
final class State {
    public static $held = null;
}
function keep($h): bool
{
    State::$held = $h;
    return true;
}
eval('return keep(new Holder("fresh"));');
echo State::$held->name();
"#;
    let bin = compile_web_with_flags(&dir, src, "app", &["--heap-debug"]);
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let mut child = spawn_server(&bin, &addr, "1");
    let responses: Vec<String> = (0..4).map(|_| http_get(&addr, "/")).collect();
    let _ = child.kill();
    let _ = child.wait();
    for (index, response) in responses.iter().enumerate() {
        assert!(
            response.ends_with("fresh"),
            "request {} body: {:?}",
            index + 1,
            response
        );
    }
}

/// Verifies $_GET is parsed from the query string, with percent-decoding.
#[test]
fn web_get_superglobal_parsed() {
    let dir = make_test_dir("web_get_sg");
    let src = "<?php echo $_GET['name'] . '/' . $_GET['city'];";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_request(&addr, "GET", "/?name=bob&city=new%20york", &[], "");
    let _ = child.kill();
    let _ = child.wait();
    assert!(resp.ends_with("bob/new york"), "body: {:?}", resp);
}

/// Verifies $_POST is parsed from a urlencoded body when the Content-Type matches.
#[test]
fn web_post_superglobal_parsed() {
    let dir = make_test_dir("web_post_sg");
    let src = "<?php echo $_POST['user'] . ':' . $_POST['pw'];";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_request(
        &addr,
        "POST",
        "/",
        &[("Content-Type", "application/x-www-form-urlencoded")],
        "user=alice&pw=s%40fe",
    );
    let _ = child.kill();
    let _ = child.wait();
    assert!(resp.ends_with("alice:s@fe"), "body: {:?}", resp);
}

/// Issue #513: a urlencoded POST body far past the old ~73 KB ceiling reaches the handler.
///
/// The worker used to die with `heap memory exhausted` and an empty response (curl exit 52)
/// somewhere past 73 KB, *before* the handler ran -- so an application-level size check never
/// got the chance to reject the request itself. The threshold was fixed: identical at an 8 MB
/// and a 64 MB heap, which is what made it a parser limit rather than a heap one.
///
/// 300 KB here is four times the old ceiling and still the default 8 MB heap, and the handler
/// is what answers. Measured while revalidating: 74 KB, 100 KB, 200 KB and 300 KB all round-trip
/// at 8 MB, and a 4 MB body round-trips at 64 MB -- so what is left scales with the heap the way
/// the issue asked for.
#[test]
fn web_post_body_past_the_old_parser_ceiling_reaches_the_handler() {
    let dir = make_test_dir("web_post_large");
    let src = "<?php echo 'len=' . strlen((string) ($_POST['body'] ?? ''));";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let body = format!("body={}", "a".repeat(300_000));
    let resp = http_request(
        &addr,
        "POST",
        "/",
        &[("Content-Type", "application/x-www-form-urlencoded")],
        &body,
    );
    let _ = child.kill();
    let _ = child.wait();
    assert!(resp.ends_with("len=300000"), "body: {:?}", resp);
}

/// Issue #510, raised in review on the CLI regression: the reported corruption was seen across
/// repeated `--web` requests, so the `--web` lifecycle needs its own coverage.
///
/// `$x = substr($x, ...)` on a non-literal buffer returned eight bytes of allocator metadata in
/// front of otherwise correct text, and they changed on every request -- which is what pointed
/// at the worker's reused heap rather than at the expression. A one-shot native program
/// repeats the operation but never repeats request setup, teardown, or worker reuse.
///
/// One worker, so every request lands on the same process and the same heap, and the response
/// is compared byte for byte each time: the failure was never in the length.
#[test]
fn web_substr_self_reassignment_is_stable_across_requests() {
    let dir = make_test_dir("web_substr_alias");
    let src = r#"<?php
function body(): string { return "private function foo() {}
"; }

class Paste {
    public function __construct(public string $body) {}
}

$code = body();
$code = substr($code, 0, -1);

$p = new Paste("second body here
");
$t = $p->body;
$t = substr($t, 0, -1);

echo $code, "|", $t, "|", strlen($code);
"#;
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let mut seen = Vec::new();
    for _ in 0..8 {
        seen.push(http_request(&addr, "GET", "/", &[], ""));
    }
    let _ = child.kill();
    let _ = child.wait();
    for (i, resp) in seen.iter().enumerate() {
        assert!(
            resp.ends_with("private function foo() {}|second body here|25"),
            "request {i} came back corrupted: {resp:?}"
        );
    }
}

/// Follow-up for #1129: the same #510 shape under `--web-isolation=request`.
///
/// The fixture above serves every request from ONE long-lived worker, which is the lifecycle
/// the corruption was reported on. `request` isolation is the opposite end: the broker hands
/// each request to a handler process that exits when it is done, so the heap the self-aliasing
/// store runs against is fresh every time and the request-teardown path runs eight times
/// instead of once. Measured during #1017 and never added to the suite.
///
/// The response is compared byte for byte, leading token included: the failure was eight bytes
/// of allocator metadata in front of correct text, never a wrong length.
#[test]
fn web_substr_self_reassignment_is_stable_under_request_isolation() {
    let dir = make_test_dir("web_substr_alias_request");
    let src = r#"<?php
function body(): string { return "private function foo() {}
"; }

class Paste {
    public function __construct(public string $body) {}
}

$code = body();
$code = substr($code, 0, -1);

$p = new Paste("second body here
");
$t = $p->body;
$t = substr($t, 0, -1);

echo $code, "|", $t, "|", strlen($code);
"#;
    let bin = compile_isolated_web(&dir, src, "app", "request");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server_with_args(&bin, &addr, "1", &["--handler-concurrency", "2"]);
    let mut seen = Vec::new();
    for _ in 0..8 {
        seen.push(http_request(&addr, "GET", "/", &[], ""));
    }
    let _ = child.kill();
    let _ = child.wait();
    for (i, resp) in seen.iter().enumerate() {
        assert!(
            resp.ends_with("private function foo() {}|second body here|25"),
            "request {i} came back corrupted: {resp:?}"
        );
    }
}

/// Verifies echoing a superglobal value directly (a boxed Mixed string) reaches
/// the HTTP response body, not the worker's stdout. This is the output-capture
/// completeness fix: `__rt_mixed_write_stdout` routes through `__rt_stdout_write`.
#[test]
fn web_echo_superglobal_value_captured() {
    let dir = make_test_dir("web_mixed_cap");
    let src = "<?php echo $_GET['name'];";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_request(&addr, "GET", "/?name=bob", &[], "");
    let _ = child.kill();
    let _ = child.wait();
    assert!(resp.ends_with("bob"), "Mixed echo must be captured: {:?}", resp);
}

/// Verifies request superglobals do not leak/stale across requests: a second
/// request with a different query sees only its own $_GET (__rt_web_reset
/// releases the prior request's hash so there is no per-request leak).
#[test]
fn web_get_does_not_leak_across_requests() {
    let dir = make_test_dir("web_get_leak");
    let src = "<?php echo isset($_GET['a']) ? $_GET['a'] : 'none';";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let r1 = http_request(&addr, "GET", "/?a=first", &[], "");
    let r2 = http_request(&addr, "GET", "/", &[], "");
    let _ = child.kill();
    let _ = child.wait();
    assert!(r1.ends_with("first"), "r1: {:?}", r1);
    assert!(r2.ends_with("none"), "r2 leaked stale $_GET: {:?}", r2);
}

/// Verifies `headers_sent()` is false again for the SECOND request a worker serves.
///
/// `_headers_sent` is process storage that PHP scopes to a request: `__rt_stdout_write` raises it
/// the first time bytes escape the output-buffering stack, and nothing used to put it back. A CLI
/// build cannot see that (one process, one request), but a prefork worker can, and Symfony is the
/// program that reads it -- `Response::sendHeaders()` returns early when `headers_sent()` is true,
/// so from request 2 onward every response kept its body and silently lost its `Content-Type` and
/// `Cache-Control`. The guard below is that check, written out.
#[test]
fn web_headers_sent_resets_between_requests() {
    let dir = make_test_dir("web_headers_sent_reset");
    let src = "<?php if (headers_sent()) { echo 'stale'; } else { header('X-Elephc-Probe: fresh'); echo 'fresh'; }";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let r1 = http_request(&addr, "GET", "/", &[], "");
    let r2 = http_request(&addr, "GET", "/", &[], "");
    let r3 = http_request(&addr, "GET", "/", &[], "");
    let _ = child.kill();
    let _ = child.wait();
    assert!(r1.ends_with("fresh"), "r1: {:?}", r1);
    assert!(r2.ends_with("fresh"), "r2 saw request 1's headers_sent(): {:?}", r2);
    assert!(r3.ends_with("fresh"), "r3 saw an earlier request's headers_sent(): {:?}", r3);
    for (n, resp) in [(2, &r2), (3, &r3)] {
        assert!(
            resp.to_ascii_lowercase().contains("x-elephc-probe: fresh"),
            "r{n} lost the header it set: {:?}",
            resp
        );
    }
}

/// Verifies eval-declared state does not cross a worker's request boundary.
///
/// The interpreter keeps its per-request tables in a context, and one context is deliberately
/// leaked for the whole process so that a null-handle bridge call has somewhere to put hash
/// resources. Everything in it is a raw pointer into the PHP arena, and `__rt_web_reset` hands
/// that arena back to pure-bump allocation between requests, so a table that survives the
/// boundary answers request N+1 with storage that now belongs to something else. What that looks
/// like from outside is a static that reads back as a different type, a property that comes back
/// null, and -- when the stale handle is RELEASED -- a live block on the free chain that faults
/// the next allocator walk. The contract is simply that request 2 sees what request 1 saw.
#[test]
fn web_eval_declared_state_does_not_cross_requests() {
    let _eval = crate::with_eval();
    let dir = make_test_dir("web_eval_state_reset");
    // Only a static property and a dynamic one: a COMPILED write to a DECLARED property of an
    // eval-declared class is dropped today (the eval bridge exports a property get and no set),
    // which is a separate defect and would mask what this test is about.
    let src = concat!(
        "<?php ",
        "eval('class Counter { public static $n = 0; }'); ",
        "Counter::$n++; ",
        "$c = new Counter(); ",
        "$c->extra = 'dynamic'; ",
        "echo Counter::$n, ':', $c->extra;",
    );
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let responses: Vec<String> = (0..5)
        .map(|_| http_request(&addr, "GET", "/", &[], ""))
        .collect();
    let _ = child.kill();
    let _ = child.wait();
    for (index, response) in responses.iter().enumerate() {
        assert!(
            response.ends_with("1:dynamic"),
            "request {index} saw another request's eval state: {:?}",
            response
        );
    }
}

/// Verifies file_get_contents('php://input') returns the raw request body under --web.
#[test]
fn web_php_input_returns_body() {
    let dir = make_test_dir("web_php_input");
    let src = "<?php echo file_get_contents('php://input');";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_request(&addr, "POST", "/", &[("Content-Type", "application/json")], "{\"k\":42}");
    let _ = child.kill();
    let _ = child.wait();
    assert!(resp.ends_with("{\"k\":42}"), "body: {:?}", resp);
}

/// Verifies http_response_code() sets the HTTP response status.
#[test]
fn web_http_response_code_sets_status() {
    let dir = make_test_dir("web_status");
    let bin = compile_web(&dir, "<?php http_response_code(404); echo \"nope\";", "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_request(&addr, "GET", "/", &[], "");
    let _ = child.kill();
    let _ = child.wait();
    assert!(resp.starts_with("HTTP/1.1 404"), "status line: {:?}", resp);
    assert!(resp.ends_with("nope"), "body: {:?}", resp);
}

/// Verifies header() adds a response header (hyper lowercases header names on the wire).
#[test]
fn web_header_sets_response_header() {
    let dir = make_test_dir("web_header");
    let bin = compile_web(&dir, "<?php header(\"X-Greeting: hello\"); echo \"ok\";", "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_request(&addr, "GET", "/", &[], "");
    let _ = child.kill();
    let _ = child.wait();
    assert!(resp.to_lowercase().contains("x-greeting: hello"), "headers: {:?}", resp);
    assert!(resp.ends_with("ok"), "body: {:?}", resp);
}

/// Verifies PHP's default `Content-Type: text/html; charset=UTF-8` goes out when the script set
/// none, and that any explicit Content-Type retires it for the request, as measured against
/// `php -S` 8.5.10: an empty value is sent empty, a set-then-removed one sends no Content-Type at
/// all, and removing one nobody set keeps the default.
///
/// Symfony renders its error pages outside `Response::prepare()`, so a 404 relied on this default
/// and went out with no Content-Type.
#[test]
fn web_response_gets_php_default_content_type() {
    let dir = make_test_dir("web_default_content_type");
    let src = "<?php $m = $_GET['m'] ?? ''; \
        if ($m === 'none') { header('Content-Type:'); } \
        elseif ($m === 'json') { header('Content-Type: application/json'); } \
        elseif ($m === 'removed') { header('Content-Type: text/plain'); header_remove('Content-Type'); } \
        elseif ($m === 'rmonly') { header_remove('Content-Type'); } \
        elseif ($m === 'rmall') { header('X-A: 1'); header_remove(); } \
        echo 'ok';";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let content_types = |query: &str| -> Vec<String> {
        http_request(&addr, "GET", &format!("/?m={}", query), &[], "")
            .lines()
            .filter(|line| line.to_ascii_lowercase().starts_with("content-type:"))
            .map(|line| line["content-type:".len()..].trim().to_string())
            .collect()
    };
    let default = content_types("");
    let json = content_types("json");
    let none = content_types("none");
    let removed = content_types("removed");
    let rmonly = content_types("rmonly");
    let rmall = content_types("rmall");
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(default, vec!["text/html; charset=UTF-8".to_string()]);
    assert_eq!(json, vec!["application/json".to_string()]);
    assert_eq!(none, vec![String::new()]);
    assert!(removed.is_empty(), "removed: {:?}", removed);
    assert_eq!(rmonly, vec!["text/html; charset=UTF-8".to_string()]);
    assert_eq!(rmall, vec!["text/html; charset=UTF-8".to_string()]);
}

/// Verifies `$_SESSION[$key] = ...` inside a function keeps the session array alive when the
/// program also puts `&$_SESSION` in an array, which moves the superglobal into a shared reference
/// cell.
///
/// The write-back after an in-place `__rt_hash_set` released the container the cell still held,
/// so the next element write reused a freed hash and the worker died. Symfony's session storage
/// takes `&$_SESSION`, and every request after a login crashed decoding the session.
/// Expected body measured against `php -S` 8.5.10.
#[test]
fn web_superglobal_reference_cell_survives_element_writes_in_functions() {
    let dir = make_test_dir("web_superglobal_ref_cell_writeback");
    let src = "<?php\n\
        function put(string $key, string $value): void { $_SESSION[$key] = $value; }\n\
        function holder(): array { return [&$_SESSION]; }\n\
        put('a', str_repeat('x', 20));\n\
        put('b', 'y');\n\
        $held = holder();\n\
        put('c', 'z');\n\
        for ($i = 0; $i < 20; $i++) { put('k' . $i, str_repeat('v', $i)); }\n\
        echo count($_SESSION), ' ', $_SESSION['a'], ' ', $_SESSION['c'], ' ', $_SESSION['k19'], ' ', count($held);\n";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let first = http_get(&addr, "/");
    let second = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    let expected = "23 xxxxxxxxxxxxxxxxxxxx z vvvvvvvvvvvvvvvvvvv 1";
    assert_eq!(raw_response_body(&first), expected, "first: {first:?}");
    assert_eq!(raw_response_body(&second), expected, "second: {second:?}");
}

/// Verifies `headers_list()` reports the pending `Name: value` lines in send order, from compiled
/// code and from `eval()`, and that `header_remove()` in `eval()` edits the same list.
///
/// The expected body is `php -S` 8.5.10's: `expose_php` opens the list with `X-Powered-By`, which
/// `header_remove()` drops like any other. Symfony's `SessionUtils::popSessionCookie()`
/// walks this list to find the session cookie, so every route that starts a session died on the
/// undefined function.
#[test]
fn web_headers_list_reports_pending_lines_in_compiled_and_eval_code() {
    let _eval = crate::with_eval();
    let dir = make_test_dir("web_headers_list");
    let src = "<?php\n\
        $empty = headers_list();\n\
        header('X-A: 1');\n\
        header('Set-Cookie: s=1; path=/', false);\n\
        header('Set-Cookie: t=2', false);\n\
        header('x-b: two');\n\
        $aot = headers_list();\n\
        $fromEval = eval('return headers_list();');\n\
        eval('header_remove(\"x-A\");');\n\
        $afterEvalRemove = headers_list();\n\
        eval('header_remove(null);');\n\
        $afterEvalClear = headers_list();\n\
        header('X-C: 3');\n\
        header('X-D: 4');\n\
        header_remove('x-c');\n\
        $aotRemove = headers_list();\n\
        echo json_encode([$empty, $aot, $fromEval, $afterEvalRemove, $afterEvalClear, $aotRemove]);\n";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(
        raw_response_body(&resp),
        "[[\"X-Powered-By: PHP\\/8.5.0\"],\
         [\"X-Powered-By: PHP\\/8.5.0\",\"X-A: 1\",\"Set-Cookie: s=1; path=\\/\",\"Set-Cookie: t=2\",\"x-b: two\"],\
         [\"X-Powered-By: PHP\\/8.5.0\",\"X-A: 1\",\"Set-Cookie: s=1; path=\\/\",\"Set-Cookie: t=2\",\"x-b: two\"],\
         [\"X-Powered-By: PHP\\/8.5.0\",\"Set-Cookie: s=1; path=\\/\",\"Set-Cookie: t=2\",\"x-b: two\"],[],[\"X-D: 4\"]]",
        "response: {resp:?}"
    );
    let head = resp.split_once("\r\n\r\n").map_or("", |(head, _)| head).to_lowercase();
    assert!(head.contains("x-d: 4"), "headers: {resp:?}");
    assert!(!head.contains("x-b: two"), "headers: {resp:?}");
}

/// Verifies header/status mutations after the first streamed byte are ignored
/// with PHP's "headers already sent" diagnostics instead of failing silently.
#[test]
fn web_late_header_and_status_emit_headers_already_sent_warnings() {
    let dir = make_test_dir("web_late_headers_warning");
    let bin = compile_isolated_web(
        &dir,
        "<?php echo 'body'; header('X-Late: ignored'); http_response_code(418);",
        "app",
        "request",
    );
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let stderr_path = dir.join("server.stderr");
    let stderr = fs::File::create(&stderr_path).expect("create late-header stderr capture");
    let mut child = Command::new(&bin)
        .args(["--listen", &addr, "--workers", "1"])
        .stderr(Stdio::from(stderr))
        .spawn_group()
        .expect("spawn late-header warning server");
    wait_until_ready(&addr);

    let response = http_request(&addr, "GET", "/", &[], "");
    let pid = child.id();
    let _ = Command::new("kill")
        .args(["-TERM", &pid.to_string()])
        .status();
    let _ = child.wait();
    // Before: the diagnostics were asserted on the worker's stderr. php displays them in the
    // response body (`php -n -S`), which is where the shared diagnostic path now puts them.
    let _ = fs::read_to_string(&stderr_path);
    let diagnostics = raw_response_body(&response).to_string();

    assert!(response.starts_with("HTTP/1.1 200"), "late status changed response: {response:?}");
    assert!(!response.to_ascii_lowercase().contains("x-late:"));
    assert!(raw_response_body(&response).contains("body"));
    // Every web binary builds its superglobals through the query engine of the mbstring
    // bridge, so `header()` takes that bridge's response path: its late warning is php's
    // displayed diagnostic in the response body, not the legacy line on stderr.
    let body = raw_response_body(&response);
    assert!(
        body.contains("Warning: Cannot modify header information - headers already sent by (output started at ")
            && body.contains(".php:1)"),
        "missing late header warning: {diagnostics:?}"
    );
    assert!(
        diagnostics.contains("Warning: http_response_code(): Cannot set response code - headers already sent (output started at ")
            && diagnostics.matches("headers already sent").count() >= 2,
        "missing late response-code warning: {diagnostics:?}"
    );
}

/// Serves one request of a worker-isolation web program and returns the whole response.
fn serve_once_with_flags(name: &str, source: &str, flags: &[&str]) -> String {
    let dir = make_test_dir(name);
    let bin = compile_web_with_flags(&dir, source, "app", flags);
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let mut child = spawn_server(&bin, &addr, "1");
    let response = http_request(&addr, "GET", "/", &[], "");
    let _ = child.kill();
    let _ = child.wait();
    response
}

/// The head-change diagnostics of a response body, in order, with their locations dropped.
fn head_warnings(response: &str) -> Vec<String> {
    raw_response_body(response)
        .lines()
        .filter_map(|line| line.strip_prefix("Warning: "))
        .map(|line| line.split(" (output started at ").next().unwrap_or(line).to_string())
        .collect()
}

/// php (`php -n -S`, output_buffering 0) sends the response head with the first output byte, so
/// `header()`, `header_remove()`, `http_response_code()` and `setcookie()` after an echo warn and
/// change nothing. The refusal lives in the runtime routines every route reaches, so a direct
/// call, `call_user_func('header')`, `array_map('header')`, a first-class callable and an
/// interpreted call all behave alike. Reference: the same script under `php -n -S`, whose eight
/// warnings come in exactly this order, and a refused `http_response_code(404)` answers `false`.
/// Known residual: an eval call names its caller's file and line where php names the
/// `eval()'d code` frame. That frame comes from the m2-eval commit a5f832248c (the interpreter
/// publishes its own `php_site`), which `__rt_diag_warning` already reads; it is not on this branch.
#[test]
fn web_head_changes_after_output_are_refused_like_php_in_every_call_form() {
    let _eval = crate::with_eval();
    let head = "Cannot modify header information - headers already sent by";
    let code = "http_response_code(): Cannot set response code - headers already sent";
    let source = "<?php\necho 'a';\nheader('X-A: 1');\nheader_remove('X-B');\nvar_dump(http_response_code(404));\nvar_dump(http_response_code());\nvar_dump(setcookie('c', 'v'));\ncall_user_func('header', 'X-C: 3');\narray_map('header', ['X-D: 4']);\n$f = header(...);\n$f('X-E: 5');\ncall_user_func('http_response_code', 201);\necho '|', json_encode(array_values(array_filter(headers_list(), fn($h) => str_starts_with($h, 'X-') && !str_starts_with($h, 'X-Powered'))));";
    let response = serve_once_with_flags("web_head_refusal_forms", source, &[]);
    assert_eq!(
        head_warnings(&response),
        [head, head, code, head, head, head, head, code].map(String::from),
        "{response:?}"
    );
    let body = raw_response_body(&response);
    assert!(body.contains("bool(false)\nint(200)"), "a refused set answers false, a read the status: {body:?}");
    assert!(body.ends_with("|[]"), "no head change may survive: {body:?}");
    assert!(!response.to_ascii_lowercase().contains("x-a:"), "{response:?}");

    let eval_source = "<?php\necho 'a';\neval('header(\"X-A: 1\"); var_dump(http_response_code(404)); header_remove(\"X-B\");');\neval('call_user_func(\"header\", \"X-C: 3\");');\necho '|', json_encode(array_values(array_filter(headers_list(), fn($h) => str_starts_with($h, 'X-') && !str_starts_with($h, 'X-Powered'))));";
    let response = serve_once_with_flags("web_head_refusal_eval", eval_source, &[]);
    assert_eq!(
        head_warnings(&response),
        [head, code, head, head].map(String::from),
        "{response:?}"
    );
    assert!(!response.to_ascii_lowercase().contains("x-a:"), "{response:?}");
}

/// `headers_list()` lists php's default `Content-type` (spelled with a lower-case t, after the
/// script's own headers) only once the head went out, and never when the script set its own
/// Content-Type. Reference: `php -n -S` 8.5.10 prints
/// `["X-Powered-By: PHP/8.5.10","X-A: 1"]` before the first byte and the same list plus
/// `"Content-type: text/html; charset=UTF-8"` after it.
#[test]
fn web_headers_list_shows_the_default_content_type_once_the_head_went_out() {
    let source = "<?php\nheader('X-A: 1');\n$before = json_encode(headers_list());\necho 'x';\necho $before, '|', json_encode(headers_list());";
    let response = serve_once_with_flags("web_headers_list_default_ct", source, &[]);
    let body = raw_response_body(&response);
    let (before, after) = body.trim_start_matches('x').split_once('|').expect("two lists");
    assert!(before.ends_with(r#""X-A: 1"]"#) && !before.contains("Content-type"), "{body:?}");
    assert!(after.ends_with(r#""X-A: 1","Content-type: text\/html; charset=UTF-8"]"#), "{body:?}");

    let own = "<?php\nheader('Content-Type: text/plain');\necho 'x';\necho json_encode(headers_list());";
    let response = serve_once_with_flags("web_headers_list_own_ct", own, &[]);
    let body = raw_response_body(&response);
    // php rewrites the script's own header (`Content-type: text/plain;charset=UTF-8`) and adds no second one.
    assert!(body.contains(r"text\/plain") && !body.contains(r"text\/html"), "{body:?}");
}

/// `output_buffering` reaches the runtime through `ELEPHC_INI_output_buffering` too, and the
/// environment variable wins over the compile-time `--ini` value (`0` turns buffering off).
#[test]
fn web_output_buffering_honours_the_runtime_environment() {
    let source = "<?php\necho 'a';\nheader('X-A: 1');\necho '|', ob_get_level();";
    let dir = make_test_dir("web_output_buffering_env");
    let bin = compile_web_with_flags(&dir, source, "app", &["--ini", "output_buffering=4096"]);
    for (value, buffered) in [("", true), ("0", false), ("8K", true), ("On", true)] {
        let port = free_port();
        let addr = format!("127.0.0.1:{port}");
        let mut command = Command::new(&bin);
        command.arg("--listen").arg(&addr).arg("--workers").arg("1");
        if !value.is_empty() {
            command.env("ELEPHC_INI_output_buffering", value);
        }
        let mut child = command.spawn_group().expect("spawn env buffering server");
        wait_until_ready(&addr);
        let response = http_request(&addr, "GET", "/", &[], "");
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!(
            response.to_ascii_lowercase().contains("x-a: 1"),
            buffered,
            "ELEPHC_INI_output_buffering={value:?}: {response:?}"
        );
        assert!(raw_response_body(&response).ends_with(if buffered { "|1" } else { "|0" }), "{value:?}: {response:?}");
    }
}

/// `output_buffering` is a real directive: 0 (php's default) freezes the head at the first byte,
/// `--ini output_buffering=4096` keeps it editable until 4096 bytes were produced, exactly as
/// `php -d output_buffering=4096 -S` does, and `ini_get()` reports the configured value.
#[test]
fn web_output_buffering_directive_controls_when_the_head_freezes() {
    let source = "<?php\necho 'a';\nheader('X-A: 1');\necho str_repeat('x', 5000);\nheader('X-B: 2');\necho '|', ini_get('output_buffering'), '|', ob_get_level();";
    let off = serve_once_with_flags("web_output_buffering_off", source, &[]);
    assert!(!off.to_ascii_lowercase().contains("x-a:"), "head frozen at the first byte: {off:?}");
    assert_eq!(head_warnings(&off).len(), 2, "{off:?}");
    assert!(raw_response_body(&off).ends_with("|0|0"), "{off:?}");

    let on = serve_once_with_flags("web_output_buffering_4096", source, &["--ini", "output_buffering=4096"]);
    assert!(on.to_ascii_lowercase().contains("x-a: 1"), "head editable below the chunk size: {on:?}");
    assert!(!on.to_ascii_lowercase().contains("x-b:"), "{on:?}");
    assert_eq!(head_warnings(&on).len(), 1, "only the header after the flush is refused: {on:?}");
    assert!(
        raw_response_body(&on).contains(".php:4)"),
        "output started where the buffer overflowed (line 4): {on:?}"
    );
    assert!(raw_response_body(&on).ends_with("|4096|1"), "{on:?}");
}

/// Verifies each request starts with its `define()` constants undefined, as php does: a guarded
/// define inside a function and an unconditional top-level define run again on every request
/// without "Constant already defined", and `defined()` answers from this request alone.
#[test]
fn web_define_constants_do_not_survive_the_request() {
    let dir = make_test_dir("web_define_per_request");
    let bin = compile_web(
        &dir,
        r#"<?php
define('WEB_TOP_LEVEL', 'top');
function guard(): string {
    $before = defined('WEB_GUARDED') ? 'y' : 'n';
    if (!defined('WEB_GUARDED')) {
        define('WEB_GUARDED', 7);
    }
    return $before . (defined('WEB_GUARDED') ? 'y' : 'n');
}
echo guard(), guard(), ' ', WEB_TOP_LEVEL, ' ', WEB_GUARDED;
"#,
        "app",
    );
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let stderr_path = dir.join("server.stderr");
    let stderr = fs::File::create(&stderr_path).expect("create define stderr capture");
    let mut child = Command::new(&bin)
        .args(["--listen", &addr, "--workers", "1"])
        .stderr(Stdio::from(stderr))
        .spawn()
        .expect("spawn define server");
    wait_until_ready(&addr);

    let bodies = (0..3)
        .map(|_| raw_response_body(&http_get(&addr, "/")).to_string())
        .collect::<Vec<_>>();
    let pid = child.id();
    let _ = Command::new("kill")
        .args(["-TERM", &pid.to_string()])
        .status();
    let _ = child.wait();
    let diagnostics = fs::read_to_string(&stderr_path).expect("read define diagnostics");

    for body in &bodies {
        assert_eq!(body, "nyyy top 7", "every request must see fresh constants: {bodies:?}");
    }
    assert!(
        !diagnostics.contains("already defined"),
        "a later request re-ran define() against the previous request's flag: {diagnostics:?}"
    );
}

/// Verifies header("Location: ...") implies a 302 redirect, matching PHP.
#[test]
fn web_header_location_implies_302() {
    let dir = make_test_dir("web_redirect");
    let bin = compile_web(&dir, "<?php header(\"Location: /elsewhere\");", "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_request(&addr, "GET", "/", &[], "");
    let _ = child.kill();
    let _ = child.wait();
    assert!(resp.starts_with("HTTP/1.1 302"), "status: {:?}", resp);
    assert!(resp.to_lowercase().contains("location: /elsewhere"), "headers: {:?}", resp);
}

/// Verifies http_response_code() + header() compose, function_exists sees them,
/// and the default $replace=true keeps only the last same-name header.
#[test]
fn web_response_control_combined() {
    let dir = make_test_dir("web_resp_combo");
    let src = "<?php \
        if (!function_exists('header') || !function_exists('http_response_code')) { echo 'MISSING'; return; } \
        http_response_code(201); \
        header('Content-Type: application/json'); \
        header('X-A: 1'); header('X-A: 2'); \
        echo '{\"ok\":true}';";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_request(&addr, "GET", "/", &[], "");
    let _ = child.kill();
    let _ = child.wait();
    let lower = resp.to_lowercase();
    assert!(resp.starts_with("HTTP/1.1 201"), "status: {:?}", resp);
    assert!(lower.contains("content-type: application/json"), "headers: {:?}", resp);
    assert!(lower.contains("x-a: 2") && !lower.contains("x-a: 1"), "replace failed: {:?}", resp);
    assert!(resp.ends_with("{\"ok\":true}"), "body: {:?}", resp);
}

/// Verifies a top-level `return` halts the --web handler: code after it must not run.
#[test]
fn web_top_level_return_halts_handler() {
    let dir = make_test_dir("web_return");
    let src = "<?php echo \"before\"; return; http_response_code(500); echo \"after\";";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_request(&addr, "GET", "/", &[], "");
    let _ = child.kill();
    let _ = child.wait();
    assert!(resp.starts_with("HTTP/1.1 200"), "status must stay 200: {:?}", resp);
    assert!(resp.ends_with("before"), "body must be exactly 'before': {:?}", resp);
    assert!(!resp.contains("after"), "code after return must not run: {:?}", resp);
}

/// Verifies the validate-then-return pattern: a conditional early `return` halts
/// the handler so the rest of the body does not run (the failing case from the
/// web-response example).
#[test]
fn web_conditional_early_return_halts() {
    let dir = make_test_dir("web_early_return");
    let src = "<?php if (!isset($_GET['ok'])) { http_response_code(400); echo \"bad\"; return; } echo \"good\";";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let bad = http_request(&addr, "GET", "/", &[], "");
    let good = http_request(&addr, "GET", "/?ok=1", &[], "");
    let _ = child.kill();
    let _ = child.wait();
    assert!(bad.starts_with("HTTP/1.1 400"), "no-ok status: {:?}", bad);
    assert!(bad.ends_with("bad"), "no-ok body must be 'bad': {:?}", bad);
    assert!(!bad.contains("good"), "no-ok must not run code after return: {:?}", bad);
    assert!(good.starts_with("HTTP/1.1 200"), "ok status: {:?}", good);
    assert!(good.ends_with("good"), "ok body must be 'good': {:?}", good);
}

/// Verifies `--gc-stats` emits one counter line after every web request,
/// including a request that leaves the top-level handler through early return.
#[test]
fn web_gc_stats_are_emitted_per_request() {
    let dir = make_test_dir("web_gc_stats");
    let src = "<?php if (!isset($_GET['ok'])) { echo 'early'; return; } echo 'normal';";
    let bin = compile_web_with_flags(&dir, src, "app", &["--gc-stats"]);
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let stderr_path = dir.join("server.stderr");
    let stderr_file = fs::File::create(&stderr_path).expect("create server stderr capture");
    let mut child = Command::new(&bin)
        .args(["--listen", &addr, "--workers", "1"])
        .stderr(Stdio::from(stderr_file))
        .spawn_group()
        .expect("spawn web server with gc stats");
    wait_until_ready(&addr);

    let early = http_request(&addr, "GET", "/", &[], "");
    let normal = http_request(&addr, "GET", "/?ok=1", &[], "");
    let pid = child.id();
    let signal = Command::new("kill")
        .args(["-TERM", &pid.to_string()])
        .status()
        .expect("send SIGTERM to web server");
    assert!(signal.success(), "failed to stop web server");
    let status = child.wait().expect("wait for web server shutdown");
    assert_eq!(status.code(), Some(0), "web server must stop cleanly");

    assert!(early.ends_with("early"), "early-return response: {:?}", early);
    assert!(normal.ends_with("normal"), "normal response: {:?}", normal);
    let stderr = fs::read_to_string(&stderr_path).expect("read captured server stderr");
    let stats: Vec<&str> = stderr
        .lines()
        .filter(|line| line.starts_with("GC: allocs="))
        .collect();
    assert_eq!(
        stats.len(),
        2,
        "expected one gc-stats line per handled request, stderr: {}",
        stderr
    );
    for line in stats {
        let Some((allocs, frees)) = line
            .strip_prefix("GC: allocs=")
            .and_then(|rest| rest.split_once(" frees="))
        else {
            panic!("malformed gc-stats line: {}", line);
        };
        assert!(allocs.parse::<u64>().is_ok(), "invalid allocation count: {}", line);
        assert!(frees.parse::<u64>().is_ok(), "invalid free count: {}", line);
    }
}

/// Reloading unchanged and unset typed superglobals must not grow retained storage across requests.
#[test]
fn web_eval_superglobal_reload_releases_replaced_owners() {
    let _eval = crate::with_eval();
    let dir = make_test_dir("web_eval_superglobal_owners");
    let started = Instant::now();
    eprintln!("web eval superglobal owners: compiling web and eval fixture");
    let source = r#"<?php
$snapshot = $_GET;
$code = '$_GET = $_GET; // ' . $_GET['token'];
$rounds = (int) $_GET['rounds'];
for ($i = 0; $i < $rounds; $i++) { eval($code); }
echo $_GET['token'], ":", $snapshot['token'], "|";
$remove = 'unset($_GET); // ' . $snapshot['token'];
eval($remove);
unset($snapshot); unset($code); unset($remove);
echo "cleared";
"#;
    let bin = compile_web_with_flags(&dir, source, "app", &["--gc-stats"]);
    eprintln!("web eval superglobal owners: fixture compiled in {:?}", started.elapsed());
    let addr = format!("127.0.0.1:{}", free_port());
    let stderr_path = dir.join("server.stderr");
    let stderr_file = fs::File::create(&stderr_path).expect("create server stderr capture");
    let mut child = Command::new(&bin)
        .args(["--listen", &addr, "--workers", "1"])
        .stderr(Stdio::from(stderr_file))
        .spawn_group()
        .expect("spawn eval superglobal server");
    wait_until_ready(&addr);
    for rounds in [1, 2, 4, 8] {
        let request_started = Instant::now();
        let response = http_get_with_timeout(&addr, &format!("/?token=owned&rounds={rounds}"), Duration::from_secs(10))
            .expect("superglobal reload request must complete");
        assert!(response.ends_with("owned:owned|cleared"), "response: {response:?}");
        eprintln!(
            "web eval superglobal owners: rounds={rounds} completed in {:?}",
            request_started.elapsed(),
        );
    }
    child.kill().expect("stop eval superglobal server");
    child.wait().expect("reap eval superglobal server");
    let stderr = fs::read_to_string(stderr_path).expect("read allocation counters");
    let live = stderr.lines().filter_map(|line| line.strip_prefix("GC: allocs="))
        .map(|line| {
            let (allocs, frees) = line.split_once(" frees=").expect("well-formed GC counters");
            allocs.parse::<i64>().unwrap() - frees.parse::<i64>().unwrap()
        }).collect::<Vec<_>>();
    assert_eq!(live.len(), 4, "{stderr}");
    // Warm up once, then require stable live storage despite increasing reload counts.
    assert_eq!(live[1], live[2], "{stderr}");
    assert_eq!(live[2], live[3], "{stderr}");
}

/// Native and eval handler owners, stacks, and reporting masks do not survive a request.
#[test]
fn web_resets_core_handlers_between_requests() {
    let _eval = crate::with_eval();
    let dir = make_test_dir("web_core_handler_reset");
    let started = Instant::now();
    eprintln!("web Core handler reset: compiling web and eval fixture");
    let src = r#"<?php
if (isset($_GET['first'])) {
    $capture = 'old';
    set_error_handler(function($level, $message) use ($capture) { echo $capture; return true; });
    set_exception_handler(function($e) use ($capture) { echo $capture; });
    $source = 'function webEvalError($level, $message) { echo "stale"; return true; }
function webEvalException($e) { echo "stale"; }
set_error_handler("webEvalError");
set_exception_handler("webEvalException");' . ' // ' . $_GET['first'];
    eval($source);
    error_reporting(0);
    echo 'registered';
    return;
}
echo error_reporting() === E_ALL ? 'mask:' : 'bad:';
echo set_error_handler(null) === null ? 'error:' : 'bad:';
echo set_exception_handler(null) === null ? 'exception:' : 'bad:';
restore_error_handler(); restore_error_handler(); restore_error_handler();
restore_exception_handler(); restore_exception_handler(); restore_exception_handler();
error_reporting(0);
trigger_error('new request', E_USER_WARNING);
echo 'clean';
"#;
    let bin = compile_web(&dir, src, "app");
    eprintln!("web Core handler reset: fixture compiled in {:?}", started.elapsed());
    let addr = format!("127.0.0.1:{}", free_port());
    let mut child = spawn_server(&bin, &addr, "1");
    let first = http_get_with_timeout(&addr, "/?first=1", Duration::from_secs(10))
        .expect("handler registration request must complete");
    let second = http_get_with_timeout(&addr, "/", Duration::from_secs(10))
        .expect("first handler-reset request must complete");
    let third = http_get_with_timeout(&addr, "/", Duration::from_secs(10))
        .expect("second handler-reset request must complete");
    let _ = child.kill();
    let _ = child.wait();
    assert!(first.ends_with("registered"), "first response: {first:?}");
    for response in [second, third] {
        assert!(response.ends_with("mask:error:exception:clean"), "response: {response:?}");
    }
}

/// Verifies each request starts with default GC controls and no leaked stream lock.
#[test]
fn web_resets_gc_state_and_closes_unreachable_resources_between_requests() {
    let dir = make_test_dir("web_gc_resource_reset");
    let src = r#"<?php
class WebGcResourceCycle {
    public $self = null;
    public $handle = null;
}
$lockPath = __DIR__ . "/request.lock";
if (isset($_GET["first"])) {
    gc_disable();
    $cycle = new WebGcResourceCycle();
    $cycle->self = $cycle;
    unset($cycle);
    gc_collect_cycles();

    $resourceCycle = new WebGcResourceCycle();
    $resourceCycle->self = $resourceCycle;
    $resourceCycle->handle = fopen($lockPath, "w+");
    flock($resourceCycle->handle, LOCK_EX);
    unset($resourceCycle);
    $status = gc_status();
    echo !gc_enabled() && $status["runs"] > 0 ? "dirty" : "bad";
    return;
}
$handle = fopen($lockPath, "r+");
$locked = flock($handle, LOCK_EX | LOCK_NB);
$status = gc_status();
echo gc_enabled() && $status["runs"] === 0 && $status["collected"] === 0 ? "clean:" : "bad:";
echo $locked ? "unlocked" : "leaked";
"#;
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let first = http_request(&addr, "GET", "/?first=1", &[], "");
    let second = http_request(&addr, "GET", "/", &[], "");
    let _ = child.kill();
    let _ = child.wait();
    assert!(first.ends_with("dirty"), "first response: {first:?}");
    assert!(second.ends_with("clean:unlocked"), "second response: {second:?}");
}

/// Verifies a request body over --max-body-size is rejected with 413, and a body
/// under the limit is served normally.
#[test]
fn web_body_size_limit_returns_413() {
    let dir = make_test_dir("web_bodylimit");
    let src = "<?php echo strlen(file_get_contents('php://input'));";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = Command::new(&bin)
        .args(["--listen", &addr, "--workers", "1", "--max-body-size", "64"])
        .spawn_group()
        .expect("spawn");
    wait_until_ready(&addr);
    let small = http_request(&addr, "POST", "/", &[("Content-Type", "text/plain")], &"x".repeat(10));
    let big = http_request(&addr, "POST", "/", &[("Content-Type", "text/plain")], &"x".repeat(1000));
    let _ = child.kill();
    let _ = child.wait();
    assert!(small.ends_with("10"), "under-limit body should serve: {:?}", small);
    assert!(big.starts_with("HTTP/1.1 413"), "over-limit body should be 413: {:?}", big);
}

/// Verifies a client that advertises a body and then trickles no remaining
/// bytes is terminated by the configured body-read deadline with HTTP 408.
#[test]
fn web_body_read_timeout_returns_408_for_trickled_request() {
    let dir = make_test_dir("web_body_timeout");
    let src = "<?php echo strlen(file_get_contents('php://input'));";
    let bin = compile_isolated_web(&dir, src, "app", "request");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = Command::new(&bin)
        .args([
            "--listen",
            &addr,
            "--workers",
            "1",
            "--body-read-timeout",
            "1",
        ])
        .spawn_group()
        .expect("spawn body-timeout server");
    wait_until_ready(&addr);

    let mut stream = TcpStream::connect(&addr).expect("connect trickle client");
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    stream
        .write_all(
            b"POST / HTTP/1.1\r\nHost: localhost\r\nContent-Length: 1000\r\nConnection: close\r\n\r\nx",
        )
        .unwrap();
    let mut response = String::new();
    let read = stream.read_to_string(&mut response);

    let _ = child.kill();
    let _ = child.wait();
    assert!(read.is_ok(), "body timeout must close the connection: {read:?}");
    assert!(
        response.starts_with("HTTP/1.1 408"),
        "trickled body should receive 408, got: {response:?}"
    );
}

/// Verifies one slow PHP handler does not head-of-line block an unrelated
/// request accepted by the same web worker.
#[test]
fn web_worker_keeps_serving_while_another_handler_is_slow() {
    for mode in ["pool", "request"] {
        let dir = make_test_dir(&format!("web_handler_concurrency_{mode}"));
        let src = r#"<?php
if (($_GET['slow'] ?? '0') === '1') { usleep(1000000); }
echo $_GET['name'] ?? 'missing';
"#;
        let bin = compile_isolated_web(&dir, src, "app", mode);
        let port = free_port();
        let addr = format!("127.0.0.1:{}", port);
        let mut child = spawn_server_with_args(
            &bin,
            &addr,
            "1",
            &["--handler-concurrency", "2"],
        );

        let slow_addr = addr.clone();
        let slow = std::thread::spawn(move || {
            http_request(&slow_addr, "GET", "/?slow=1&name=slow", &[], "")
        });
        std::thread::sleep(Duration::from_millis(100));
        let started = Instant::now();
        let quick = http_request(&addr, "GET", "/?name=quick", &[], "");
        let quick_elapsed = started.elapsed();
        let slow_response = slow.join().expect("slow request thread");

        let _ = child.kill();
        let _ = child.wait();
        assert!(
            raw_response_body(&quick).contains("quick"),
            "{mode} quick response was not served: {quick:?}"
        );
        assert!(
            raw_response_body(&slow_response).contains("slow"),
            "{mode} slow response was not served: {slow_response:?}"
        );
        assert!(
            quick_elapsed < Duration::from_millis(500),
            "{mode} handler stalled an unrelated request for {quick_elapsed:?}"
        );
    }
}

/// Guards the prestarted broker's steady-state fork/IPC overhead with a small
/// sequential request sample that excludes compilation and server startup.
#[test]
fn web_handler_broker_dispatch_overhead_stays_bounded() {
    let dir = make_test_dir("web_broker_dispatch_benchmark");
    let bin = compile_isolated_web(&dir, "<?php echo 'ok';", "app", "request");
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let mut child = spawn_server(&bin, &addr, "1");

    let started = Instant::now();
    for sample in 0..25 {
        let response = http_request(&addr, "GET", "/", &[], "");
        assert!(
            raw_response_body(&response).contains("ok"),
            "broker benchmark request {sample} failed: {response:?}"
        );
    }
    let elapsed = started.elapsed();

    let _ = child.kill();
    let _ = child.wait();
    assert!(
        elapsed < Duration::from_secs(5),
        "25 isolated handler dispatches took {elapsed:?}"
    );
}

/// Verifies response bytes reach the client before a slow handler completes,
/// avoiding full-response buffering and a second whole-body IPC copy.
#[test]
fn web_response_streams_before_handler_completion() {
    let dir = make_test_dir("web_response_streaming");
    let src = r#"<?php
echo str_repeat("A", 4096);
usleep(1000000);
echo "done";
"#;
    let bin = compile_isolated_web(&dir, src, "app", "request");
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let mut child = spawn_server(&bin, &addr, "1");

    let mut stream = TcpStream::connect(&addr).expect("connect streaming client");
    stream
        .set_read_timeout(Some(Duration::from_millis(100)))
        .expect("set bounded streaming read timeout");
    let request = format!(
        "GET / HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n"
    );
    stream
        .write_all(request.as_bytes())
        .expect("send streaming request");

    let deadline = Instant::now() + Duration::from_millis(700);
    let mut early = Vec::new();
    while Instant::now() < deadline && !early.windows(64).any(|bytes| bytes == [b'A'; 64]) {
        let mut chunk = [0u8; 8192];
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => early.extend_from_slice(&chunk[..read]),
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(error) => panic!("streaming response read failed: {error}"),
        }
    }

    let _ = child.kill();
    let _ = child.wait();
    assert!(
        early.windows(64).any(|bytes| bytes == [b'A'; 64]),
        "the first response chunk was still buffered until handler completion: {} bytes received",
        early.len()
    );
}

/// Verifies the server shuts down cleanly (exit code 0) on SIGTERM, promptly.
#[test]
fn web_sigterm_shuts_down_cleanly() {
    let dir = make_test_dir("web_sigterm");
    let bin = compile_web(&dir, "<?php echo \"ok\";", "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "2");
    assert!(http_request(&addr, "GET", "/", &[], "").ends_with("ok"));
    let pid = child.id();
    let _ = Command::new("kill").args(["-TERM", &pid.to_string()]).status();
    let start = Instant::now();
    let status = loop {
        if let Some(s) = child.try_wait().expect("try_wait") {
            break s;
        }
        if start.elapsed() > Duration::from_secs(8) {
            let _ = child.kill();
            panic!("master did not exit within 8s of SIGTERM");
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(status.code(), Some(0), "master should exit 0 on SIGTERM");
}

/// Verifies that a worker which dies mid-request is respawned, so the single-worker
/// server keeps serving subsequent requests.
#[test]
fn web_worker_respawns_after_crash() {
    let dir = make_test_dir("web_respawn");
    // A real crash: `abort()` raises SIGABRT. (`exit()` no longer kills the worker.)
    let src = "<?php extern function abort(): void;\nif (($_SERVER['REQUEST_URI'] ?? '') === '/crash') { abort(); } echo \"alive\";";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    assert!(http_request(&addr, "GET", "/", &[], "").ends_with("alive"));
    // Crash the only worker (the connection is dropped mid-handler).
    let _ = try_http_get(&addr, "/crash");
    // The master must respawn a worker; retry until / serves again.
    let mut served = false;
    for _ in 0..40 {
        if try_http_get(&addr, "/").ends_with("alive") {
            served = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = child.kill();
    let _ = child.wait();
    assert!(served, "worker was not respawned after a crash");
}

/// `exit()` ends the request, not the worker or handler process, in every isolation mode: the
/// output before it is sent with a 200 and the next request is served, as `php -S` answers
/// `echo "a;"; exit(1); echo "b";` with 200 `a;`.
#[test]
fn web_exit_ends_the_request_in_every_isolation_mode() {
    let src = "<?php echo \"a;\"; if (($_SERVER['REQUEST_URI'] ?? '') === '/exit') { exit(1); } echo \"b\";";
    for mode in ["worker", "pool", "request"] {
        let dir = make_test_dir(&format!("web_exit_request_{mode}"));
        let bin = match mode {
            "worker" => compile_web(&dir, src, "app"),
            _ => compile_isolated_web(&dir, src, "app", mode),
        };
        let addr = format!("127.0.0.1:{}", free_port());
        let mut child = spawn_server(&bin, &addr, "1");
        let exited = http_request(&addr, "GET", "/exit", &[], "");
        let next = http_request(&addr, "GET", "/", &[], "");
        let _ = child.kill();
        let _ = child.wait();
        assert!(exited.starts_with("HTTP/1.1 200"), "{mode}: {exited:?}");
        assert_eq!(raw_response_body(&exited), "a;", "{mode}");
        assert_eq!(raw_response_body(&next), "a;b", "{mode}");
    }
}

/// Verifies an isolated handler crash yields a bounded HTTP 500 and does not
/// poison the worker's ability to serve the following request. The crash is a SIGKILL of the
/// handler process: `exit(1)` ends the request as php does (200, empty body) and kills nothing.
#[test]
fn web_handler_crash_returns_500_and_next_request_survives() {
    for mode in ["pool", "request"] {
        let dir = make_test_dir(&format!("web_handler_crash_500_{mode}"));
        let src = "<?php extern function abort(): void;\nif (($_SERVER['REQUEST_URI'] ?? '') === '/crash') { abort(); } echo \"alive\";";
        let bin = compile_isolated_web(&dir, src, "app", mode);
        let port = free_port();
        let addr = format!("127.0.0.1:{port}");
        let mut child = spawn_server(&bin, &addr, "1");

        let failed = http_request(&addr, "GET", "/crash", &[], "");
        let healthy = http_request(&addr, "GET", "/", &[], "");

        let _ = child.kill();
        let _ = child.wait();
        assert!(
            failed.starts_with("HTTP/1.1 500"),
            "{mode} crashed handler did not produce an explicit 500: {failed:?}"
        );
        assert!(
            failed.ends_with("Internal Server Error"),
            "{mode} crashed handler returned an unbounded failure: {failed:?}"
        );
        assert!(
            raw_response_body(&healthy).contains("alive"),
            "{mode} worker did not recover after handler crash: {healthy:?}"
        );
    }
}

/// Verifies a handler that dies after committing output cannot be presented as
/// a cleanly terminated, cacheable chunked success response.
#[test]
fn web_handler_crash_after_commit_aborts_chunked_response() {
    let dir = make_test_dir("web_handler_crash_after_commit");
    let src = r#"<?php
if (($_SERVER['REQUEST_URI'] ?? '') === '/crash') {
    echo str_repeat("A", 4096);
    throw new Exception("after commit");
}
echo "healthy";
"#;
    let bin = compile_isolated_web(&dir, src, "app", "request");
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let mut child = spawn_server(&bin, &addr, "1");

    let mut stream = TcpStream::connect(&addr).expect("connect crash-after-commit client");
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .expect("set crash-after-commit timeout");
    stream
        .write_all(
            format!(
                "GET /crash HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n"
            )
            .as_bytes(),
        )
        .expect("send crash-after-commit request");
    let failed = read_raw_response_allowing_abort(&mut stream);
    let healthy = http_request(&addr, "GET", "/", &[], "");

    let _ = child.kill();
    let _ = child.wait();
    assert!(
        failed.starts_with("HTTP/1.1 200"),
        "the fixture must commit its success status before crashing: {failed:?}"
    );
    assert!(
        raw_response_body(&failed).contains("AAAA"),
        "the fixture did not commit its first body chunk: {failed:?}"
    );
    assert!(
        !failed.ends_with("0\r\n\r\n"),
        "an incomplete handler response was terminated as a valid chunked success: {failed:?}"
    );
    assert!(
        raw_response_body(&healthy).contains("healthy"),
        "the broker did not survive a post-commit handler crash: {healthy:?}"
    );
}

/// Verifies a configured response-write inactivity timeout frees all handler
/// slots pinned by clients that request unbounded output and never read it.
#[test]
fn web_response_write_timeout_releases_stalled_handler_slots() {
    let dir = make_test_dir("web_response_write_timeout");
    let src = r#"<?php
if (($_SERVER['REQUEST_URI'] ?? '') === '/stall') {
    while (true) { echo str_repeat("S", 65536); }
}
echo "fast";
"#;
    let bin = compile_isolated_web(&dir, src, "app", "request");
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let mut child = Command::new(&bin)
        .args([
            "--listen",
            &addr,
            "--workers",
            "1",
            "--handler-concurrency",
            "8",
            "--response-write-timeout",
            "1",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn_group()
        .expect("spawn response-timeout server");
    wait_until_ready(&addr);

    let mut stalled = Vec::new();
    for _ in 0..8 {
        let mut stream = TcpStream::connect(&addr).expect("connect stalled response client");
        stream
            .write_all(
                format!(
                    "GET /stall HTTP/1.1\r\nHost: {addr}\r\nConnection: keep-alive\r\n\r\n"
                )
                .as_bytes(),
            )
            .expect("send stalled response request");
        stalled.push(stream);
    }
    std::thread::sleep(Duration::from_millis(1500));

    let started = Instant::now();
    let mut fast = TcpStream::connect(&addr).expect("connect fast response client");
    fast.set_read_timeout(Some(Duration::from_secs(4)))
        .expect("set fast response timeout");
    fast.write_all(
        format!("GET / HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n").as_bytes(),
    )
    .expect("send fast response request");
    let response = read_raw_response_allowing_abort(&mut fast);

    drop(stalled);
    let pid = child.id();
    let _ = Command::new("kill")
        .args(["-TERM", &pid.to_string()])
        .status();
    let _ = child.wait();
    assert!(
        raw_response_body(&response).contains("fast"),
        "stalled clients kept every handler slot pinned: {response:?}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "the fast request waited beyond the configured response-write timeout"
    );
}

/// Verifies HTTP/1.1 keep-alive: two requests on ONE TCP connection both succeed.
#[test]
fn web_keep_alive_reuses_connection() {
    use std::io::Write;
    let dir = make_test_dir("web_keepalive");
    let bin = compile_web(&dir, "<?php echo \"hi\";", "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    wait_until_ready(&addr);
    let mut sock = TcpStream::connect(&addr).expect("connect");
    sock.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let req = format!("GET / HTTP/1.1\r\nHost: {}\r\n\r\n", addr);
    sock.write_all(req.as_bytes()).unwrap();
    let resp1 = read_complete_http_response(&mut sock);
    // Second request on the SAME socket (only works if keep-alive kept it open).
    sock.write_all(req.as_bytes()).unwrap();
    let resp2 = read_complete_http_response(&mut sock);
    let _ = child.kill();
    let _ = child.wait();
    assert!(resp1.contains("200") && resp1.contains("hi"), "resp1: {:?}", resp1);
    assert!(resp2.contains("200") && resp2.contains("hi"), "keep-alive reuse failed: {:?}", resp2);
}

/// Regression: a request with many query parameters must not corrupt $_GET. The
/// superglobal assoc array grows past its initial capacity; before the fix the
/// grown table pointer was not written back to global storage, corrupting the
/// array (count went wrong / the worker crashed). 30 params must all survive.
#[test]
fn web_get_many_params_not_corrupted() {
    let dir = make_test_dir("web_get_many");
    let src = "<?php echo count($_GET) . '|' . ($_GET['p29'] ?? '?');";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let mut query = String::from("/?");
    for i in 0..30 {
        query.push_str(&format!("p{}={}&", i, i));
    }
    let resp = http_request(&addr, "GET", &query, &[], "");
    let _ = child.kill();
    let _ = child.wait();
    assert!(resp.ends_with("30|29"), "many-param $_GET corrupted: {:?}", resp);
}

/// Verifies the extended $_SERVER keys (A1): REMOTE_ADDR, SERVER_PORT,
/// SERVER_PROTOCOL, REQUEST_SCHEME, SERVER_SOFTWARE, REQUEST_TIME.
#[test]
fn web_server_vars_populated() {
    let dir = make_test_dir("web_server_vars");
    let src = "<?php echo $_SERVER['REMOTE_ADDR'].'|'.$_SERVER['SERVER_PORT'].'|'\
        .$_SERVER['SERVER_PROTOCOL'].'|'.$_SERVER['REQUEST_SCHEME'].'|'\
        .$_SERVER['SERVER_SOFTWARE'].'|'.($_SERVER['REQUEST_TIME'] > 0 ? 't' : 'f');";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_request(&addr, "GET", "/", &[], "");
    let _ = child.kill();
    let _ = child.wait();
    let expected = format!("127.0.0.1|{}|HTTP/1.1|http|elephc|t", port);
    assert!(resp.ends_with(&expected), "expected {:?} at end of {:?}", expected, resp);
}

/// Verifies $_COOKIE (A2): the Cookie header is parsed into the superglobal,
/// values are percent-decoded.
#[test]
fn web_cookie_parsed() {
    let dir = make_test_dir("web_cookie");
    let src = "<?php echo ($_COOKIE['a'] ?? '?').'|'.($_COOKIE['b'] ?? '?').'|'.count($_COOKIE);";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_request(&addr, "GET", "/", &[("Cookie", "a=1; b=hello%20world")], "");
    let _ = child.kill();
    let _ = child.wait();
    assert!(resp.ends_with("1|hello world|2"), "cookie parse: {:?}", resp);
}

/// Verifies $_REQUEST (A4): merges $_GET then $_POST (POST overrides on collision).
#[test]
fn web_request_superglobal_merges_get_post() {
    let dir = make_test_dir("web_request_merge");
    let src = "<?php echo ($_REQUEST['x'] ?? '?').'|'.($_REQUEST['q'] ?? '?').'|'.count($_REQUEST);";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_request(
        &addr,
        "POST",
        "/?x=g&q=1",
        &[("Content-Type", "application/x-www-form-urlencoded")],
        "x=p",
    );
    let _ = child.kill();
    let _ = child.wait();
    assert!(resp.ends_with("p|1|2"), "$_REQUEST merge (POST overrides GET): {:?}", resp);
}

/// Verifies setcookie() (A3): emits a Set-Cookie response header (value
/// percent-encoded, attributes appended), and multiple calls produce multiple
/// headers (replace=false).
#[test]
fn web_setcookie_emits_header() {
    let dir = make_test_dir("web_setcookie");
    let src = "<?php setcookie('sid', 'ab c', 0, '/'); setcookie('x', 'y'); echo 'ok';";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_request(&addr, "GET", "/", &[], "");
    let _ = child.kill();
    let _ = child.wait();
    let lower = resp.to_lowercase();
    assert!(lower.contains("set-cookie: sid=ab%20c; path=/"), "first cookie: {:?}", resp);
    assert!(lower.contains("set-cookie: x=y"), "second cookie: {:?}", resp);
    assert!(resp.ends_with("ok"), "body: {:?}", resp);
}

/// Verifies $_ENV (A7) is populated from the process environment and `$_SERVER` is not (`php -n -S`).
#[test]
fn web_env_superglobal_populated() {
    let dir = make_test_dir("web_env");
    let src = "<?php echo ($_ENV['ELEPHC_WEB_TEST_ENV'] ?? '?').'|'.($_SERVER['ELEPHC_WEB_TEST_ENV'] ?? '?');";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child =         Command::new(&bin)
            .args(["--listen", &addr, "--workers", "1"])
            .env("ELEPHC_WEB_TEST_ENV", "present")
            .spawn_group()
            .expect("spawn");
    wait_until_ready(&addr);
    let resp = http_request(&addr, "GET", "/", &[], "");
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        resp.ends_with("present|?"),
        "process environment must reach $_ENV and stay out of $_SERVER, like php -S: {:?}",
        resp
    );
}

/// Verifies the produced binary answers --help and --version (exit 0) (D4).
#[test]
fn web_help_and_version() {
    let dir = make_test_dir("web_help");
    let bin = compile_web(&dir, "<?php echo 'x';", "app");
    let help = Command::new(&bin).arg("--help").output().expect("help");
    assert!(help.status.success(), "--help should exit 0");
    assert!(
        String::from_utf8_lossy(&help.stdout).contains("--listen"),
        "--help should describe --listen"
    );
    let help_text = String::from_utf8_lossy(&help.stdout);
    assert!(
        help_text.contains("respawn a worker")
            && help_text.contains("--trusted-proxy")
            && !help_text.contains("--handler-concurrency"),
        "default --web help must describe the in-process worker model: {help_text}"
    );

    let request_bin = compile_isolated_web(&dir, "<?php echo 'x';", "request-app", "request");
    let request_help = Command::new(&request_bin)
        .arg("--help")
        .output()
        .expect("request help");
    let request_help_text = String::from_utf8_lossy(&request_help.stdout);
    assert!(request_help.status.success(), "isolated --help should exit 0");
    assert!(
        request_help_text.contains("--response-write-timeout")
            && request_help_text.contains("--handler-concurrency")
            && request_help_text.contains("--trusted-proxy")
            && request_help_text.contains("timed-out handler process"),
        "request help must expose isolated-handler controls: {request_help_text}"
    );
    let ver = Command::new(&bin).arg("--version").output().expect("version");
    assert!(ver.status.success(), "--version should exit 0");
    assert!(
        String::from_utf8_lossy(&ver.stdout).to_lowercase().contains("elephc-web"),
        "--version should name elephc-web"
    );
    // Missing --listen is a usage error (non-zero exit).
    let none = Command::new(&bin).output().expect("noargs");
    assert!(!none.status.success(), "missing --listen must exit non-zero");
}

/// Verifies --max-requests recycles a single worker yet the server keeps serving
/// across the recycle (the master respawns it) (B5).
#[test]
fn web_max_requests_recycles_and_keeps_serving() {
    let dir = make_test_dir("web_maxreq");
    let bin = compile_web(&dir, "<?php echo 'ok';", "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child =         Command::new(&bin)
            .args(["--listen", &addr, "--workers", "1", "--max-requests", "2"])
            .spawn_group()
            .expect("spawn");
    wait_until_ready(&addr);
    // More requests than the cap: the server must keep serving across recycles.
    // A single-worker recycle has a brief no-listener window, so tolerate transient
    // connection-refused and retry — every logical request must eventually succeed.
    for _ in 0..6 {
        let mut ok = false;
        for _ in 0..40 {
            if try_http_get(&addr, "/").ends_with("ok") {
                ok = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(ok, "server stopped serving across a --max-requests recycle");
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// Verifies every isolation model stops accepting and closes an idle keep-alive
/// connection once its completed request reaches the recycle quota.
#[test]
fn web_max_requests_drains_keep_alive_before_recycle() {
    for mode in ["worker", "pool", "request"] {
        let dir = make_test_dir(&format!("web_{mode}_maxreq_keepalive"));
        let bin = if mode == "worker" {
            compile_web(&dir, "<?php echo 'ok';", "app")
        } else {
            compile_isolated_web(&dir, "<?php echo 'ok';", "app", mode)
        };
        let port = free_port();
        let addr = format!("127.0.0.1:{port}");
        let mut child =             Command::new(&bin)
                .args([
                    "--listen",
                    &addr,
                    "--workers",
                    "1",
                    "--max-requests",
                    "1",
                ])
                .spawn_group()
                .expect("spawn isolated web server");
        wait_until_ready(&addr);

        let mut socket = TcpStream::connect(&addr).expect("connect keep-alive client");
        socket.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let request = format!("GET / HTTP/1.1\r\nHost: {addr}\r\n\r\n");
        socket.write_all(request.as_bytes()).unwrap();
        let first = read_complete_http_response(&mut socket);
        assert!(
            first.contains("200") && first.ends_with("ok"),
            "{mode} first response failed: {first:?}"
        );

        let mut trailing = [0u8; 1];
        assert_eq!(
            socket.read(&mut trailing).expect("wait for graceful keep-alive close"),
            0,
            "{mode} worker left the keep-alive connection open after its quota"
        );

        let mut served_after_recycle = false;
        for _ in 0..40 {
            if try_http_get(&addr, "/").ends_with("ok") {
                served_after_recycle = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(
            served_after_recycle,
            "{mode} master did not replace the recycled worker"
        );

        let _ = child.kill();
        let _ = child.wait();
    }
}

/// Regression for issue #516 (caveat 2): planned --max-requests recycles used to
/// count toward the master's fast-death crash-loop guard, so sustained traffic
/// recycled a worker >10 times in under a second each and the master printed
/// "giving up" and shut the whole server down. Drive enough requests through a
/// tiny quota to force well past MAX_FAST_DEATHS (10) recycles and assert the
/// master is still alive and serving at the end.
#[test]
fn web_max_requests_survives_sustained_recycle_churn() {
    let dir = make_test_dir("web_maxreq_churn");
    let bin = compile_web(&dir, "<?php echo 'ok';", "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = Command::new(&bin)
        .args(["--listen", &addr, "--workers", "1", "--max-requests", "2"])
        .spawn_group()
        .expect("spawn");
    wait_until_ready(&addr);
    // 30 requests with a quota of 2 forces ~15 recycles (> MAX_FAST_DEATHS).
    // Recycling is not graceful, so tolerate transient failures at recycle
    // boundaries — but every logical request must eventually succeed.
    for i in 0..30 {
        let mut ok = false;
        for _ in 0..40 {
            if try_http_get(&addr, "/").ends_with("ok") {
                ok = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(ok, "server gave up during recycle churn at request {}", i + 1);
    }
    // The master must still be running (it must NOT have printed "giving up"
    // and exited after 10 fast recycles).
    assert!(
        child.try_wait().expect("try_wait").is_none(),
        "master exited during sustained --max-requests recycle churn"
    );
    let _ = child.kill();
    let _ = child.wait();
}

/// SIGTERM during --max-requests respawn churn must exit the master.
///
/// A worker inherits the master's flag-only SIGTERM handler across `fork` until
/// it resets it. A teardown SIGTERM delivered in that window used to be
/// swallowed, leaving the master blocked in `waitpid` for a live child.
#[test]
fn web_sigterm_during_respawn_churn_exits_master() {
    let dir = make_test_dir("web_sigterm_respawn");
    let bin = compile_web(&dir, "<?php echo 'ok';", "app");
    for attempt in 0..12 {
        let port = free_port();
        let addr = format!("127.0.0.1:{port}");
        let mut server =
            spawn_server_with_args(&bin, &addr, "2", &["--max-requests", "1"]);
        let mut flood = Vec::new();
        for _ in 0..8 {
            let addr = addr.clone();
            flood.push(std::thread::spawn(move || {
                for _ in 0..20 {
                    let _ = try_http_get(&addr, "/");
                }
            }));
        }
        std::thread::sleep(Duration::from_millis(300));
        let master = server.id();
        unsafe { libc::kill(master as libc::pid_t, libc::SIGTERM); }
        let deadline = Instant::now() + Duration::from_secs(4);
        let mut exited = false;
        while Instant::now() < deadline {
            if server.try_wait().expect("try_wait").is_some() {
                exited = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        for handle in flood {
            let _ = handle.join();
        }
        if !exited {
            unsafe { libc::killpg(master as libc::pid_t, libc::SIGKILL); }
            panic!(
                "master did not exit after SIGTERM during respawn churn (attempt {})",
                attempt + 1
            );
        }
    }
    let _ = fs::remove_dir_all(&dir);
}

/// Verifies an uncaught exception in the handler returns HTTP 500 instead of
/// crashing the worker / dropping the connection (B1), and the server keeps
/// serving other requests afterward.
#[test]
fn web_uncaught_exception_returns_500() {
    uncaught_exception_returns_500(
        "web_500",
        "<?php if (($_SERVER['REQUEST_URI'] ?? '') === '/boom') { throw new Exception('kaboom'); } echo 'ok';",
    );
}

/// The same net for a namespaced program: the catch-all is put in once the resolver has
/// flattened its namespaces. Without it the worker died (exit 255) and the connection
/// closed with no answer.
#[test]
fn web_uncaught_exception_in_a_namespaced_program_returns_500() {
    uncaught_exception_returns_500(
        "web_500_namespaced",
        "<?php namespace App;\nfunction boom(): void { throw new \\RuntimeException('kaboom'); }\nif (($_SERVER['REQUEST_URI'] ?? '') === '/boom') { boom(); }\necho 'ok';",
    );
}

/// And for a program using PDO, whose prelude brings namespaced classes (`Pdo\…`) into a
/// program that has none of its own.
#[test]
fn web_uncaught_exception_with_pdo_returns_500() {
    uncaught_exception_returns_500(
        "web_500_pdo",
        "<?php function db(): PDO { return new PDO('sqlite::memory:'); }\nif (($_SERVER['REQUEST_URI'] ?? '') === '/boom') { throw new RuntimeException('kaboom'); }\necho 'ok';",
    );
}

/// And for a program that includes a file: its functions are declared through the
/// include, and stay callable once the program is wrapped.
#[test]
fn web_uncaught_exception_with_an_include_returns_500() {
    let dir = make_test_dir("web_500_include");
    fs::write(dir.join("lib.php"), "<?php\nfunction answer(): string { return 'ok'; }\n").unwrap();
    uncaught_exception_returns_500_in(
        &dir,
        "<?php require __DIR__ . '/lib.php';\nif (($_SERVER['REQUEST_URI'] ?? '') === '/boom') { throw new RuntimeException('kaboom'); }\necho answer();",
    );
}

/// Serves `src` and checks that `/boom`, which throws, is answered 500 between two
/// requests answered normally.
fn uncaught_exception_returns_500(name: &str, src: &str) {
    uncaught_exception_returns_500_in(&make_test_dir(name), src);
}

/// `uncaught_exception_returns_500`, in a directory the caller prepared.
fn uncaught_exception_returns_500_in(dir: &Path, src: &str) {
    let dir = dir.to_path_buf();
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let ok = http_request(&addr, "GET", "/", &[], "");
    let boom = http_request(&addr, "GET", "/boom", &[], "");
    let after = http_request(&addr, "GET", "/", &[], "");
    let _ = child.kill();
    let _ = child.wait();
    assert!(raw_response_body(&ok).contains("ok"), "normal request: {:?}", ok);
    assert!(boom.starts_with("HTTP/1.1 500"), "uncaught exception must be 500: {:?}", boom);
    assert!(
        raw_response_body(&after).contains("ok"),
        "server must keep serving after a 500: {:?}",
        after
    );
}

/// Verifies --max-execution-time kills a runaway handler (and the master respawns
/// the worker so the server recovers) (B3).
#[test]
fn web_max_execution_time_kills_runaway_handler() {
    let dir = make_test_dir("web_exectime");
    let src = "<?php if (($_SERVER['REQUEST_URI'] ?? '') === '/slow') { while (true) {} } echo 'fast';";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child =         Command::new(&bin)
            .args(["--listen", &addr, "--workers", "1", "--max-execution-time", "1"])
            .spawn_group()
            .expect("spawn");
    wait_until_ready(&addr);
    assert!(http_request(&addr, "GET", "/", &[], "").ends_with("fast"));
    // The runaway request is killed by the watchdog (dropped connection); tolerate it.
    let _ = try_http_get(&addr, "/slow");
    // The master must respawn the worker; / serves again within a few seconds.
    let mut recovered = false;
    for _ in 0..40 {
        if try_http_get(&addr, "/").ends_with("fast") {
            recovered = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = child.kill();
    let _ = child.wait();
    assert!(recovered, "worker did not recover after a runaway handler was killed");
}

/// Verifies isolated timeouts replace only the handler process, preserving worker and broker PIDs.
#[test]
fn web_isolated_max_execution_time_preserves_worker_and_broker() {
    let src = "<?php if (($_SERVER['REQUEST_URI'] ?? '') === '/slow') { while (true) {} } echo 'fast';";
    for mode in ["pool", "request"] {
        let dir = make_test_dir(&format!("web_isolated_timeout_{mode}"));
        let bin = compile_isolated_web(&dir, src, "app", mode);
        let port = free_port();
        let addr = format!("127.0.0.1:{port}");
        let mut server = spawn_server_with_args(
            &bin,
            &addr,
            "1",
            &["--handler-concurrency", "1", "--max-execution-time", "1"],
        );
        let worker = wait_for_direct_child_count(server.id(), 1)[0];
        let broker = wait_for_direct_child_count(worker, 1)[0];
        assert!(raw_response_body(&http_get(&addr, "/")).contains("fast"));

        let _ = http_get_with_timeout(&addr, "/slow", Duration::from_secs(3));
        let deadline = Instant::now() + Duration::from_secs(5);
        let recovered = loop {
            if let Ok(response) = http_get_with_timeout(&addr, "/", Duration::from_millis(500)) {
                if raw_response_body(&response).contains("fast") {
                    break true;
                }
            }
            if Instant::now() >= deadline {
                break false;
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        assert!(recovered, "{mode} did not recover after handler timeout");
        assert_eq!(
            wait_for_direct_child_count(server.id(), 1)[0],
            worker,
            "{mode} timeout recycled the web worker"
        );
        assert_eq!(
            wait_for_direct_child_count(worker, 1)[0],
            broker,
            "{mode} timeout recycled the handler broker"
        );

        let _ = server.kill();
        let _ = server.wait();
    }
}

/// Verifies --gzip compresses the response when the client sends Accept-Encoding:
/// gzip (and only then) (C3).
#[test]
fn web_gzip_compresses_when_accepted() {
    let dir = make_test_dir("web_gzip");
    let bin = compile_web(
        &dir,
        "<?php header('Content-Length: 2000'); echo str_repeat('ABCD', 500);",
        "app",
    );
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child =         Command::new(&bin)
            .args(["--listen", &addr, "--workers", "1", "--gzip"])
            .spawn_group()
            .expect("spawn");
    wait_until_ready(&addr);
    // The gzipped body is binary, so read raw bytes and inspect the (ASCII) header
    // block rather than http_request's read_to_string.
    let gz_head = {
        use std::io::{Read, Write};
        let mut sock = TcpStream::connect(&addr).unwrap();
        let req = format!(
            "GET / HTTP/1.1\r\nHost: {}\r\nAccept-Encoding: gzip\r\nConnection: close\r\n\r\n",
            addr
        );
        sock.write_all(req.as_bytes()).unwrap();
        let mut buf = Vec::new();
        sock.read_to_end(&mut buf).unwrap();
        String::from_utf8_lossy(&buf[..buf.len().min(512)]).to_string()
    };
    let plain = http_request(&addr, "GET", "/", &[], "");
    let _ = child.kill();
    let _ = child.wait();
    assert!(gz_head.to_lowercase().contains("content-encoding: gzip"), "gzip not applied: {:?}", gz_head);
    assert!(
        !gz_head.to_lowercase().contains("content-length: 2000"),
        "gzip retained the handler's uncompressed Content-Length: {gz_head:?}"
    );
    assert!(!plain.to_lowercase().contains("content-encoding"), "must not compress without Accept-Encoding");
    // The uncompressed response carries the full 2000-byte body.
    assert!(plain.ends_with(&"ABCD".repeat(500)), "plain body mismatch");
}

/// Verifies multipart/form-data parsing (A5): text fields land in $_POST and file
/// uploads populate $_FILES (name, type, size). The request is built by hand to
/// avoid depending on a multipart client.
#[test]
fn web_multipart_post_and_files() {
    let dir = make_test_dir("web_multipart");
    let src = "<?php echo ($_POST['greeting'] ?? '?').'|'.($_FILES['upload']['name'] ?? '?')\
        .'|'.($_FILES['upload']['type'] ?? '?').'|'.($_FILES['upload']['size'] ?? '?');";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let boundary = "Xbnd";
    let body = format!(
        "--{b}\r\nContent-Disposition: form-data; name=\"greeting\"\r\n\r\nhello\r\n\
         --{b}\r\nContent-Disposition: form-data; name=\"upload\"; filename=\"up.txt\"\r\n\
         Content-Type: text/plain\r\n\r\nFILEDATA-123\r\n--{b}--\r\n",
        b = boundary
    );
    let ct = format!("multipart/form-data; boundary={}", boundary);
    let resp = http_request(&addr, "POST", "/", &[("Content-Type", &ct)], &body);
    let _ = child.kill();
    let _ = child.wait();
    assert!(resp.ends_with("hello|up.txt|text/plain|12"), "multipart parse: {:?}", resp);
}

/// php fills `$_POST` only for a POST request, and `request_parse_body()` (php 8.4) parses the
/// body of PUT / PATCH / DELETE instead: urlencoded and multipart bodies parse, any other (or
/// no) content type throws `RequestParseBodyException`. symfony/http-foundation's
/// `Request::createFromGlobals()` calls it for every non-POST body method.
/// Expected output verified against php 8.5 (`php -S`).
#[test]
fn web_request_parse_body_for_put_patch_delete() {
    let dir = make_test_dir("web_request_parse_body");
    let src = "<?php try { [$p, $f] = request_parse_body(); \
        echo json_encode([$p, array_map(fn($x) => [$x['name'], $x['full_path'], $x['type'], $x['size']], $f), $_POST]); } \
        catch (RequestParseBodyException $e) { echo get_class($e), ': ', $e->getMessage(); }";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let urlenc = [("Content-Type", "application/x-www-form-urlencoded")];
    let put = http_request(&addr, "PUT", "/", &urlenc, "a=1&b%5B%5D=2");
    let patch = http_request(&addr, "PATCH", "/", &[("Content-Type", "APPLICATION/X-WWW-FORM-URLENCODED; charset=utf-8")], "a=1");
    let delete = http_request(&addr, "DELETE", "/", &[], "");
    let json = http_request(&addr, "PUT", "/", &[("Content-Type", "application/json")], "{}");
    let multipart_body = "--B\r\nContent-Disposition: form-data; name=\"a\"\r\n\r\nv\r\n\
        --B\r\nContent-Disposition: form-data; name=\"f\"; filename=\"n.txt\"\r\n\
        Content-Type: text/plain\r\n\r\nfile body\r\n--B--\r\n";
    let multipart = http_request(&addr, "PUT", "/", &[("Content-Type", "multipart/form-data; boundary=B")], multipart_body);
    let _ = child.kill();
    let _ = child.wait();
    assert!(put.ends_with(r#"[{"a":"1","b":["2"]},[],[]]"#), "put: {:?}", put);
    assert!(patch.ends_with(r#"[{"a":"1"},[],[]]"#), "patch: {:?}", patch);
    assert!(delete.ends_with("RequestParseBodyException: Request does not provide a content type"), "delete: {:?}", delete);
    assert!(json.ends_with(r#"RequestParseBodyException: Content-Type "application/json" is not supported"#), "json: {:?}", json);
    assert!(multipart.ends_with(r#"[{"a":"v"},{"f":["n.txt","n.txt","text\/plain",9]},[]]"#), "multipart: {:?}", multipart);
}

/// Verifies an uploaded file can be READ back via file_get_contents on its
/// tmp_name. This exercises both A5 and the multi-bridge link fix: a dynamic
/// file_get_contents pulls in the TLS bridge, which must co-link with the web
/// bridge without duplicate-symbol errors.
#[test]
fn web_multipart_file_contents_readable() {
    let dir = make_test_dir("web_upload_read");
    let src = "<?php $f = $_FILES['doc']['tmp_name'] ?? ''; echo $f === '' ? 'NOFILE' : file_get_contents($f);";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let boundary = "Zbnd";
    let body = format!(
        "--{b}\r\nContent-Disposition: form-data; name=\"doc\"; filename=\"d.txt\"\r\n\
         Content-Type: application/octet-stream\r\n\r\nUPLOAD-CONTENT-OK\r\n--{b}--\r\n",
        b = boundary
    );
    let ct = format!("multipart/form-data; boundary={}", boundary);
    let resp = http_request(&addr, "POST", "/", &[("Content-Type", &ct)], &body);
    let _ = child.kill();
    let _ = child.wait();
    assert!(resp.ends_with("UPLOAD-CONTENT-OK"), "upload content not read back: {:?}", resp);
}

/// Builds one `multipart/form-data` part (boundary `B`) for the upload tests.
fn upload_part(name: &str, filename: Option<&str>, content_type: Option<&str>, data: &str) -> String {
    let mut head = format!("Content-Disposition: form-data; name=\"{name}\"");
    if let Some(filename) = filename {
        head.push_str(&format!("; filename=\"{filename}\""));
    }
    if let Some(content_type) = content_type {
        head.push_str(&format!("\r\nContent-Type: {content_type}"));
    }
    format!("--B\r\n{head}\r\n\r\n{data}\r\n")
}

/// POSTs `parts` as one multipart body to `path` and returns the response body.
fn post_multipart(addr: &str, path: &str, parts: &[String]) -> String {
    let body = format!("{}--B--\r\n", parts.concat());
    let response = http_request(
        addr,
        "POST",
        path,
        &[("Content-Type", "multipart/form-data; boundary=B")],
        &body,
    );
    response
        .split_once("\r\n\r\n")
        .map(|(_, body)| body.to_string())
        .unwrap_or(response)
}

/// Replaces every JSON string that holds a spooled upload path with `<TMP>`, so the
/// remaining text can be compared with what `php -S` printed for the same request.
fn mask_upload_paths(json: &str) -> String {
    json.split('"')
        .enumerate()
        .map(|(index, piece)| {
            if index % 2 == 1 && piece.contains("elephc_up") {
                "<TMP>"
            } else {
                piece
            }
        })
        .collect::<Vec<_>>()
        .join("\"")
}

/// Spawns a web server whose temp directory is `tmp`, so a test can see its spool.
fn spawn_server_in_tmp(bin: &Path, addr: &str, tmp: &Path, extra_args: &[&str]) -> ServerGuard {
    let child = Command::new(bin)
        .env("TMPDIR", tmp)
        .arg("--listen").arg(addr)
        .arg("--workers").arg("1")
        .args(extra_args)
        .spawn_group()
        .expect("failed to spawn web server");
    wait_until_ready(addr);
    child
}

/// Counts the spooled upload files currently in `tmp`.
fn spooled_uploads(tmp: &Path) -> usize {
    fs::read_dir(tmp)
        .unwrap()
        .filter(|entry| {
            entry
                .as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with("elephc_up")
        })
        .count()
}

/// The `$_FILES` shapes match what `php -S` 8.5.10 printed for the same bodies: the client
/// name is split into `name` and `full_path` on `/` and `\`, array form names nest, empty
/// inputs are error 4, `MAX_FILE_SIZE` refuses before writing, and unregistrable names drop.
#[test]
fn web_files_shapes_match_php() {
    let dir = make_test_dir("web_files_shapes");
    let src = "<?php echo json_encode(['FILES' => $_FILES], JSON_UNESCAPED_SLASHES);";
    let bin = compile_web(&dir, src, "app");
    let addr = format!("127.0.0.1:{}", free_port());
    let _server = spawn_server(&bin, &addr, "1");
    let big = "this is longer than ten bytes";
    let cases: Vec<(&str, Vec<String>, &str)> = vec![
        (
            "traversal",
            vec![upload_part("f", Some("../../../../tmp/evil.php"), Some("text/x-foo"), "AAA")],
            r#"{"FILES":{"f":{"name":"evil.php","full_path":"../../../../tmp/evil.php","type":"text/x-foo","tmp_name":"<TMP>","error":0,"size":3}}}"#,
        ),
        (
            "windows",
            vec![upload_part("f", Some("C:\\dir\\x.txt"), Some("text/plain"), "AAA")],
            r#"{"FILES":{"f":{"name":"x.txt","full_path":"C:\\dir\\x.txt","type":"text/plain","tmp_name":"<TMP>","error":0,"size":3}}}"#,
        ),
        (
            "empty",
            vec![upload_part("f", Some(""), None, "")],
            r#"{"FILES":{"f":{"name":"","full_path":"","type":"","tmp_name":"","error":4,"size":0}}}"#,
        ),
        (
            "empty with data",
            vec![upload_part("f", Some(""), None, "zzz")],
            r#"{"FILES":{"f":{"name":"","full_path":"","type":"","tmp_name":"","error":4,"size":0}}}"#,
        ),
        (
            "array",
            vec![
                upload_part("f[]", Some("a/one.txt"), None, "1"),
                upload_part("f[]", Some("b/two.txt"), None, "22"),
            ],
            r#"{"FILES":{"f":{"name":["one.txt","two.txt"],"full_path":["a/one.txt","b/two.txt"],"type":["",""],"tmp_name":["<TMP>","<TMP>"],"error":[0,0],"size":[1,2]}}}"#,
        ),
        (
            "nested",
            vec![
                upload_part("f[a][b]", Some("../x.txt"), None, "1"),
                upload_part("f[a][c]", Some("y.txt"), None, "22"),
            ],
            r#"{"FILES":{"f":{"name":{"a":{"b":"x.txt","c":"y.txt"}},"full_path":{"a":{"b":"../x.txt","c":"y.txt"}},"type":{"a":{"b":"","c":""}},"tmp_name":{"a":{"b":"<TMP>","c":"<TMP>"}},"error":{"a":{"b":0,"c":0}},"size":{"a":{"b":1,"c":2}}}}}"#,
        ),
        (
            "dots and trailing separators",
            vec![
                upload_part("f", Some(".."), None, "A"),
                upload_part("g", Some("."), None, "A"),
                upload_part("h", Some("dir/"), None, "A"),
                upload_part("i", Some("/"), None, "A"),
            ],
            r#"{"FILES":{"f":{"name":"..","full_path":"..","type":"","tmp_name":"<TMP>","error":0,"size":1},"g":{"name":".","full_path":".","type":"","tmp_name":"<TMP>","error":0,"size":1},"h":{"name":"","full_path":"dir/","type":"","tmp_name":"<TMP>","error":0,"size":1},"i":{"name":"","full_path":"/","type":"","tmp_name":"<TMP>","error":0,"size":1}}}"#,
        ),
        (
            "MAX_FILE_SIZE before the file",
            vec![upload_part("MAX_FILE_SIZE", None, None, "10"), upload_part("f", Some("a.txt"), Some("text/plain; charset=x"), big)],
            r#"{"FILES":{"f":{"name":"a.txt","full_path":"a.txt","type":"","tmp_name":"","error":2,"size":0}}}"#,
        ),
        (
            "MAX_FILE_SIZE changes between files",
            vec![
                upload_part("MAX_FILE_SIZE", None, None, "10"),
                upload_part("f", Some("a.txt"), None, "short"),
                upload_part("g", Some("b.txt"), None, big),
                upload_part("MAX_FILE_SIZE", None, None, "100"),
                upload_part("h", Some("c.txt"), None, big),
            ],
            r#"{"FILES":{"f":{"name":"a.txt","full_path":"a.txt","type":"","tmp_name":"<TMP>","error":0,"size":5},"g":{"name":"b.txt","full_path":"b.txt","type":"","tmp_name":"","error":2,"size":0},"h":{"name":"c.txt","full_path":"c.txt","type":"","tmp_name":"<TMP>","error":0,"size":29}}}"#,
        ),
        (
            "type loses its parameters",
            vec![upload_part("f", Some("x.txt"), Some("text/html; charset=utf-8"), "AA")],
            r#"{"FILES":{"f":{"name":"x.txt","full_path":"x.txt","type":"text/html","tmp_name":"<TMP>","error":0,"size":2}}}"#,
        ),
        (
            "type keeps its case",
            vec![upload_part("f", Some("a.txt"), Some("TEXT/Plain"), "A")],
            r#"{"FILES":{"f":{"name":"a.txt","full_path":"a.txt","type":"TEXT/Plain","tmp_name":"<TMP>","error":0,"size":1}}}"#,
        ),
        (
            "duplicate name keeps the last",
            vec![upload_part("f", Some("a.txt"), None, "AA"), upload_part("f", Some("b.txt"), None, "BBB")],
            r#"{"FILES":{"f":{"name":"b.txt","full_path":"b.txt","type":"","tmp_name":"<TMP>","error":0,"size":3}}}"#,
        ),
        (
            "dot and space in the name",
            vec![upload_part("a.b", Some("x.txt"), None, "1"), upload_part("c d", Some("y.txt"), None, "2")],
            r#"{"FILES":{"a_b":{"name":"x.txt","full_path":"x.txt","type":"","tmp_name":"<TMP>","error":0,"size":1},"c_d":{"name":"y.txt","full_path":"y.txt","type":"","tmp_name":"<TMP>","error":0,"size":1}}}"#,
        ),
        (
            "unregistrable name",
            vec![upload_part("e[f", Some("x.txt"), None, "1")],
            r#"{"FILES":[]}"#,
        ),
    ];
    for (label, parts, expected) in cases {
        let body = post_multipart(&addr, "/", &parts);
        assert_eq!(mask_upload_paths(&body), expected, "case `{label}`");
    }
}

/// `--max-file-uploads` bounds the files written, as `php -d max_file_uploads=3` does: the
/// parts after the limit get no entry (an empty input among them too) and are never spooled.
#[test]
fn web_files_limit_flag_matches_php() {
    let dir = make_test_dir("web_files_limit");
    let tmp = dir.join("spool");
    fs::create_dir_all(&tmp).unwrap();
    let src = "<?php echo json_encode(['FILES' => $_FILES], JSON_UNESCAPED_SLASHES);";
    let bin = compile_web(&dir, src, "app");
    let addr = format!("127.0.0.1:{}", free_port());
    let _server = spawn_server_in_tmp(&bin, &addr, &tmp, &["--max-file-uploads", "3"]);
    let mut parts: Vec<String> = (0..5)
        .map(|i| upload_part(&format!("f{i}"), Some(&format!("n{i}.txt")), Some("text/plain"), &format!("d{i}")))
        .collect();
    parts.push(upload_part("late", None, None, "L"));
    parts.push(upload_part("lateempty", Some(""), None, ""));
    parts.push(upload_part("latefile", Some("z.txt"), None, "Z"));
    let body = post_multipart(&addr, "/", &parts);
    let expected = r#"{"FILES":{"f0":{"name":"n0.txt","full_path":"n0.txt","type":"text/plain","tmp_name":"<TMP>","error":0,"size":2},"f1":{"name":"n1.txt","full_path":"n1.txt","type":"text/plain","tmp_name":"<TMP>","error":0,"size":2},"f2":{"name":"n2.txt","full_path":"n2.txt","type":"text/plain","tmp_name":"<TMP>","error":0,"size":2}}}"#;
    assert_eq!(mask_upload_paths(&body), expected);
    assert_eq!(spooled_uploads(&tmp), 0, "the request's files are removed once it ends");
}

/// The attributes elephc generates for an upload are not form variables: with
/// `max_input_vars=4`, a plain field, a three-file group, a single file and a nested pair all
/// keep every attribute, exactly as `php -n -d max_input_vars=4 -S` answers, and no
/// "Input variables exceeded" warning is raised for them.
#[test]
fn web_files_are_not_cut_by_max_input_vars() {
    let dir = make_test_dir("web_files_input_vars");
    let tmp = dir.join("spool");
    fs::create_dir_all(&tmp).unwrap();
    let src = "<?php echo json_encode(['FILES' => $_FILES, 'POST' => $_POST], JSON_UNESCAPED_SLASHES);";
    let bin = compile_web_with_flags(&dir, src, "app", &["--ini", "max_input_vars=4"]);
    let addr = format!("127.0.0.1:{}", free_port());
    let stderr_path = dir.join("server.stderr");
    let stderr = fs::File::create(&stderr_path).expect("create stderr capture");
    let mut server = Command::new(&bin)
        .env("TMPDIR", &tmp)
        .args(["--listen", &addr, "--workers", "1"])
        .stderr(Stdio::from(stderr))
        .spawn_group()
        .expect("spawn server");
    wait_until_ready(&addr);
    let file = |name: &str, filename: &str| upload_part(name, Some(filename), Some("text/plain"), "abc");
    let parts = vec![
        upload_part("x", None, None, "1"),
        file("f[]", "a.txt"),
        file("f[]", "b.txt"),
        file("f[]", "a.txt"),
        file("g", "b.txt"),
        file("h[a][b]", "a.txt"),
        file("h[a][c]", "b.txt"),
    ];
    let body = post_multipart(&addr, "/", &parts);
    // Measured: `php -n -d max_input_vars=4 -S` 8.5.10 answers the same body with this JSON.
    let expected = r#"{"FILES":{"f":{"name":["a.txt","b.txt","a.txt"],"full_path":["a.txt","b.txt","a.txt"],"type":["text/plain","text/plain","text/plain"],"tmp_name":["<TMP>","<TMP>","<TMP>"],"error":[0,0,0],"size":[3,3,3]},"g":{"name":"b.txt","full_path":"b.txt","type":"text/plain","tmp_name":"<TMP>","error":0,"size":3},"h":{"name":{"a":{"b":"a.txt","c":"b.txt"}},"full_path":{"a":{"b":"a.txt","c":"b.txt"}},"type":{"a":{"b":"text/plain","c":"text/plain"}},"tmp_name":{"a":{"b":"<TMP>","c":"<TMP>"}},"error":{"a":{"b":0,"c":0}},"size":{"a":{"b":3,"c":3}}}},"POST":{"x":"1"}}"#;
    assert_eq!(mask_upload_paths(&body), expected);
    let pid = server.id();
    let _ = Command::new("kill").args(["-TERM", &pid.to_string()]).status();
    let _ = server.wait();
    let log = fs::read_to_string(&stderr_path).expect("read stderr");
    assert!(!log.contains("Input variables exceeded"), "uploads are not form variables: {log:?}");
}

/// Uploads never count against `max_input_vars`, whatever its value: with `0` and `1`, three
/// plain-named files and a three-file `f[]` group arrive complete, as `php -n -d
/// max_input_vars=0|1 -S` 8.5.10 answers (measured), and a file count above the limit is not
/// cut.
#[test]
fn web_files_ignore_zero_and_one_max_input_vars() {
    let plain = r#"{"FILES":{"a":{"name":"a.txt","full_path":"a.txt","type":"text/plain","tmp_name":"<TMP>","error":0,"size":3},"b":{"name":"b.txt","full_path":"b.txt","type":"text/plain","tmp_name":"<TMP>","error":0,"size":3},"c":{"name":"a.txt","full_path":"a.txt","type":"text/plain","tmp_name":"<TMP>","error":0,"size":3}}}"#;
    let list = r#"{"FILES":{"f":{"name":["a.txt","b.txt","a.txt"],"full_path":["a.txt","b.txt","a.txt"],"type":["text/plain","text/plain","text/plain"],"tmp_name":["<TMP>","<TMP>","<TMP>"],"error":[0,0,0],"size":[3,3,3]}}}"#;
    for limit in ["0", "1"] {
        let dir = make_test_dir(&format!("web_files_vars_{limit}"));
        let tmp = dir.join("spool");
        fs::create_dir_all(&tmp).unwrap();
        let src = "<?php echo json_encode(['FILES' => $_FILES], JSON_UNESCAPED_SLASHES);";
        let ini = format!("max_input_vars={limit}");
        let bin = compile_web_with_flags(&dir, src, "app", &["--ini", &ini]);
        let addr = format!("127.0.0.1:{}", free_port());
        let _server = spawn_server_in_tmp(&bin, &addr, &tmp, &[]);
        let file = |name: &str, filename: &str| upload_part(name, Some(filename), Some("text/plain"), "abc");
        let body = post_multipart(&addr, "/", &[file("a", "a.txt"), file("b", "b.txt"), file("c", "a.txt")]);
        assert_eq!(mask_upload_paths(&body), plain, "max_input_vars={limit}, plain names");
        let body = post_multipart(&addr, "/", &[file("f[]", "a.txt"), file("f[]", "b.txt"), file("f[]", "a.txt")]);
        assert_eq!(mask_upload_paths(&body), list, "max_input_vars={limit}, f[] group");
    }
}

/// An upload nested deeper than `json_decode`'s default depth of 512 is registered whenever
/// `max_input_nesting_level` allows it, and it never hides the request's other uploads: with
/// 600 `[a]` groups, `php -n -S` 8.5.10 answers `2|o.txt|600|0|1` at levels 601 and 1024 (the
/// generated attribute counts as one more level) and `1|o.txt|-1|0|1` at 600 and the default
/// 64, where the whole name is dropped (measured).
#[test]
fn web_files_deep_names_keep_the_other_uploads() {
    let src = "<?php $d = -1; if (isset($_FILES['f'])) { $e = $_FILES['f']['error']; $d = 0; \
               while (is_array($e)) { $e = $e['a']; $d++; } } \
               echo count($_FILES), '|', $_FILES['ok']['name'], '|', $d, '|', $_FILES['ok']['error'], '|', $_FILES['ok']['size'];";
    let deep = format!("f{}", "[a]".repeat(600));
    let cases: [(&[&str], &str); 4] = [
        (&["--ini", "max_input_nesting_level=1024"], "2|o.txt|600|0|1"),
        (&["--ini", "max_input_nesting_level=601"], "2|o.txt|600|0|1"),
        (&["--ini", "max_input_nesting_level=600"], "1|o.txt|-1|0|1"),
        (&[], "1|o.txt|-1|0|1"),
    ];
    for (n, (flags, expected)) in cases.iter().enumerate() {
        let dir = make_test_dir(&format!("web_files_deep_{n}"));
        let tmp = dir.join("spool");
        fs::create_dir_all(&tmp).unwrap();
        let bin = compile_web_with_flags(&dir, src, "app", flags);
        let addr = format!("127.0.0.1:{}", free_port());
        let _server = spawn_server_in_tmp(&bin, &addr, &tmp, &[]);
        let body = post_multipart(
            &addr,
            "/",
            &[
                upload_part(&deep, Some("x.txt"), None, "D"),
                upload_part("ok", Some("o.txt"), None, "D"),
            ],
        );
        assert_eq!(body, *expected, "flags {flags:?}");
    }
}

/// A hostile body is bounded: 20,000 file parts write only the default 20 files, and 50,000
/// empty file inputs register php's 1,020 (1000 + `max_file_uploads`) entries, none written.
#[test]
fn web_files_oversized_requests_are_bounded() {
    let dir = make_test_dir("web_files_bounded");
    let tmp = dir.join("spool");
    fs::create_dir_all(&tmp).unwrap();
    let probe = format!("{}", tmp.display());
    let src = format!(
        "<?php $n = 0; foreach (scandir('{probe}') as $e) {{ if (strncmp($e, 'elephc_up', 9) === 0) {{ $n++; }} }} \
         echo count($_FILES), '|', $n;"
    );
    let bin = compile_web(&dir, &src, "app");
    let addr = format!("127.0.0.1:{}", free_port());
    let _server = spawn_server_in_tmp(&bin, &addr, &tmp, &[]);
    let many: Vec<String> = (0..20_000)
        .map(|i| upload_part(&format!("f{i}"), Some("n.txt"), None, "d"))
        .collect();
    assert_eq!(post_multipart(&addr, "/", &many), "20|20", "20 entries, 20 files on disk");
    assert_eq!(spooled_uploads(&tmp), 0);
    let empty: Vec<String> = (0..50_000)
        .map(|i| upload_part(&format!("f{i}"), Some(""), None, ""))
        .collect();
    assert_eq!(post_multipart(&addr, "/", &empty), "1020|0", "php's part bound, nothing written");
}

/// Every way out of a request removes its upload: normal end, `exit`, an uncaught exception.
/// A file the script renamed away keeps its new place, and the worker stays usable.
#[test]
fn web_uploads_are_removed_when_the_request_ends() {
    for mode in ["worker", "pool", "request"] {
        let dir = make_test_dir(&format!("web_upload_cleanup_{mode}"));
        let tmp = dir.join("spool");
        fs::create_dir_all(&tmp).unwrap();
        let probe = dir.join("probe");
        fs::create_dir_all(&probe).unwrap();
        let src = format!(
            "<?php $t = $_FILES['f']['tmp_name'] ?? ''; \
             file_put_contents('{p}/last.txt', $t); \
             $during = $t === '' ? 'none' : file_get_contents($t); \
             $m = $_GET['m'] ?? ''; \
             if ($m === 'keep') {{ rename($t, '{p}/kept.bin'); }} \
             if ($m === 'exit') {{ echo $during; exit(0); }} \
             if ($m === 'throw') {{ throw new Exception('boom'); }} \
             echo $during;",
            p = probe.display()
        );
        let bin = if mode == "worker" {
            compile_web(&dir, &src, "app")
        } else {
            compile_isolated_web(&dir, &src, "app", mode)
        };
        let addr = format!("127.0.0.1:{}", free_port());
        let _server = spawn_server_in_tmp(&bin, &addr, &tmp, &[]);
        for query in ["/", "/?m=exit", "/?m=throw", "/?m=keep", "/"] {
            let parts = [upload_part("f", Some("a.txt"), None, "PAYLOAD")];
            let body = post_multipart(&addr, query, &parts);
            let seen = fs::read_to_string(probe.join("last.txt")).unwrap();
            assert!(seen.contains("elephc_up"), "{mode} {query}: no spooled path: {seen:?}");
            // `exit()` ends the worker process (or the handler child) before any response is
            // sent, and an uncaught exception answers with its own error page.
            if query == "/" || query == "/?m=keep" {
                assert!(body.starts_with("PAYLOAD"), "{mode} {query}: {body:?}");
            }
            assert!(
                !Path::new(&seen).exists(),
                "{mode} {query}: {seen} outlived its request"
            );
            assert_eq!(spooled_uploads(&tmp), 0, "{mode} {query}: spool not empty");
            // A worker ended by `exit()` is respawned by the master: wait for it.
            let mut served = false;
            for _ in 0..100 {
                if try_http_get(&addr, "/?m=probe").contains("none") {
                    served = true;
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            assert!(served, "{mode} {query}: the server did not recover");
        }
        assert_eq!(fs::read_to_string(probe.join("kept.bin")).unwrap(), "PAYLOAD");
    }
}

/// Verifies a namespaced --web program (classes under a namespace) compiles and
/// serves. The B1 uncaught-exception wrap must not reorder top-level namespace
/// declarations away from the classes they scope (it skips the wrap entirely when
/// namespaces are present). Regression for namespaced web entry points.
#[test]
fn web_namespaced_program_serves() {
    let dir = make_test_dir("web_namespaced");
    let src = "<?php namespace App; \
        class Greeter { public function hi(string $n): string { return 'hi ' . $n; } } \
        $g = new Greeter(); echo $g->hi($_GET['n'] ?? 'world');";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_request(&addr, "GET", "/?n=ada", &[], "");
    let _ = child.kill();
    let _ = child.wait();
    assert!(resp.ends_with("hi ada"), "namespaced --web program: {:?}", resp);
}

/// An uncaught Throwable goes to the handler `set_exception_handler()` registered, as `php -S`
/// does: the response stands (200) with what the handler printed. Without a handler it is
/// still the catch-all's 500, and the worker serves the next request either way. Bodies from
/// php 8.5 `php -S`.
#[test]
fn web_uncaught_exception_reaches_the_registered_exception_handler() {
    let dir = make_test_dir("web_exc_handler");
    let src = "<?php \
        if (($_GET['h'] ?? '') === '1') { set_exception_handler(function ($e) { echo 'handled:', $e->getMessage(); }); } \
        echo 'before;'; \
        if (($_GET['t'] ?? '') === '1') { throw new Exception('boom'); } \
        echo 'ok';";
    let bin = compile_web(&dir, src, "app");
    let addr = format!("127.0.0.1:{}", free_port());
    let mut child = spawn_server(&bin, &addr, "1");
    let handled = http_request(&addr, "GET", "/?t=1&h=1", &[], "");
    let bare = http_request(&addr, "GET", "/?t=1", &[], "");
    let after = http_request(&addr, "GET", "/", &[], "");
    let _ = child.kill();
    let _ = child.wait();
    assert!(handled.starts_with("HTTP/1.1 200"), "a handled exception keeps the status: {handled:?}");
    assert_eq!(raw_response_body(&handled), "before;handled:boom");
    assert!(bare.starts_with("HTTP/1.1 500"), "no handler: {bare:?}");
    assert_eq!(raw_response_body(&after), "before;ok");
}

/// A namespaced program gets the same catch-all, wrapped run by run where the code stands: the
/// worker survives an uncaught Throwable (it used to `exit`, losing the response), the handler
/// receives it, and the statements after the throw, in a later namespace block too, do not
/// run. Bodies from php 8.5 `php -S`.
#[test]
fn web_namespaced_uncaught_exception_keeps_the_worker_and_ends_the_script() {
    let dir = make_test_dir("web_ns_exc");
    let src = "<?php \
        namespace App { \
            class Boom { public static function go(): void { throw new \\LogicException('boom'); } } \
            if (($_GET['h'] ?? '') === '1') { set_exception_handler(function ($e) { echo 'handled:', get_class($e), ':', $e->getMessage(); }); } \
            echo 'a;'; \
            if (($_GET['t'] ?? '') === '1') { Boom::go(); } \
        } \
        namespace Other { echo 'b'; }";
    let bin = compile_web(&dir, src, "app");
    let addr = format!("127.0.0.1:{}", free_port());
    let mut child = spawn_server(&bin, &addr, "1");
    let plain = http_request(&addr, "GET", "/", &[], "");
    let bare = http_request(&addr, "GET", "/?t=1", &[], "");
    let handled = http_request(&addr, "GET", "/?t=1&h=1", &[], "");
    let after = http_request(&addr, "GET", "/", &[], "");
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(raw_response_body(&plain), "a;b");
    assert!(bare.starts_with("HTTP/1.1 500"), "no handler: {bare:?}");
    assert_eq!(raw_response_body(&bare), "a;");
    assert!(handled.starts_with("HTTP/1.1 200"), "a handled exception keeps the status: {handled:?}");
    assert_eq!(raw_response_body(&handled), "a;handled:LogicException:boom");
    assert_eq!(raw_response_body(&after), "a;b", "the worker serves the next request");
}

/// A top-level `return` in a namespaced program still ends the request the way php does: the
/// `register_shutdown_function()` callbacks run and print into the response. The namespaced
/// wrap appended the request end after the runs, so a `return` left the handler before it; the
/// same script without its `namespace` line always printed `hibye`. Body from php 8.5 `php -S`.
#[test]
fn web_namespaced_top_level_return_still_runs_the_request_end() {
    let dir = make_test_dir("web_ns_return");
    let src = "<?php namespace App; \
        \\register_shutdown_function(function () { echo 'bye'; }); \
        echo 'hi'; \
        if (($_GET['r'] ?? '') === '1') { return; } \
        echo ';tail';";
    let bin = compile_web(&dir, src, "app");
    let addr = format!("127.0.0.1:{}", free_port());
    let mut child = spawn_server(&bin, &addr, "1");
    let returned = http_request(&addr, "GET", "/?r=1", &[], "");
    let plain = http_request(&addr, "GET", "/", &[], "");
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(raw_response_body(&returned), "hibye", "a top-level return skipped the request end");
    assert_eq!(raw_response_body(&plain), "hi;tailbye");
}

/// Verifies the OPcache `opcache_get_status()` prelude function under `--web`, where the
/// cache is enabled (`opcache.enable` default). Spot-checks the enabled status array:
/// `opcache_enabled` true; the class-B memory invariant (used + free + wasted ==
/// `opcache.memory_consumption` = 134217728) and the interned-strings invariant
/// (used + free == buffer_size); `opcache_statistics.max_cached_keys` == 16229 (derived
/// from the default `max_accelerated_files`); `opcache_hit_rate` == 0.0; `jit.enabled`
/// false (default `opcache.jit = disable`); the `scripts` key present for the default
/// call but ABSENT for `opcache_get_status(false)`; and `start_time` a live `time()`.
/// The expected string matches reference PHP `opcache_get_status()` run with the cache
/// enabled.
#[test]
fn web_opcache_get_status_reports_enabled_array() {
    let dir = make_test_dir("web_opcache_status");
    let src = "<?php \
$s = opcache_get_status(); \
$ns = opcache_get_status(false); \
echo ($s['opcache_enabled'] ? 'EN1' : 'EN0'), ':'; \
echo (($s['memory_usage']['used_memory'] + $s['memory_usage']['free_memory'] + $s['memory_usage']['wasted_memory']) == 134217728 ? 'MEMOK' : 'MEMBAD'), ':'; \
echo (($s['interned_strings_usage']['used_memory'] + $s['interned_strings_usage']['free_memory']) == $s['interned_strings_usage']['buffer_size'] ? 'INTOK' : 'INTBAD'), ':'; \
echo ($s['opcache_statistics']['max_cached_keys'] == 16229 ? 'MCK1' : 'MCK0'), ':'; \
echo ($s['opcache_statistics']['opcache_hit_rate'] == 0 ? 'HR1' : 'HR0'), ':'; \
echo ($s['jit']['enabled'] ? 'JIT0' : 'JIT1'), ':'; \
echo (isset($s['scripts']) ? 'SCR1' : 'SCR0'), ':'; \
echo (isset($ns['scripts']) ? 'NSCR1' : 'NSCR0'), ':'; \
echo ($s['opcache_statistics']['start_time'] > 1000000000 ? 'ST1' : 'ST0');";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        resp.ends_with("EN1:MEMOK:INTOK:MCK1:HR1:JIT1:SCR1:NSCR0:ST1"),
        "opcache_get_status --web array mismatch: {:?}",
        resp
    );
}

/// Verifies the OPcache surface keeps the SAME SHAPE on every request of a long-lived worker.
///
/// This is the `--web` half of OPcache verification, and it deliberately uses NO reference PHP.
/// FPM would be the only oracle for cross-request behaviour, and it is out of scope on purpose
/// (see `docs/php/opcache.md`): elephc replaces FPM rather than plugging into it, and the
/// cross-request numbers FPM would expose — accumulating `hits`, a growing `scripts` map,
/// `opcache_reset()`'s deferred restart — are class-B synthetic values under AOT, because there
/// is no cache to accumulate into. Comparing them to FPM would measure the fidelity of a number
/// the model deliberately invents.
///
/// What IS a real defect, and what this pins, is the surface changing shape between requests of
/// one worker: a key appearing or vanishing, or iteration order drifting. Nothing in a
/// single-request CLI test can observe that.
///
/// The fingerprint is built with `foreach` and no sorting on purpose — elephc's checker refuses
/// `ksort()`/`sort()` on the `Mixed` arrays these functions return, and comparing raw iteration
/// order across requests is a STRICTER check than comparing sorted sets anyway.
#[test]
fn web_opcache_surface_keeps_one_shape_across_requests() {
    let dir = make_test_dir("web_opcache_shape");
    let src = "<?php \
$s = opcache_get_status(); \
foreach ($s as $k => $v) { echo 'S', $k, '|'; } \
foreach ($s['opcache_statistics'] as $k => $v) { echo 'T', $k, '|'; } \
foreach ($s['scripts'] as $p => $e) { foreach ($e as $k => $v) { echo 'E', $k, '|'; } } \
$c = opcache_get_configuration(); \
foreach ($c['directives'] as $k => $v) { echo 'D', $k, '|'; }";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let first = http_get(&addr, "/");
    let second = http_get(&addr, "/");
    let third = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();

    let body = |r: &str| r.rsplit("\r\n\r\n").next().unwrap_or("").to_string();
    assert!(!body(&first).is_empty(), "the first request produced no body: {first:?}");
    assert_eq!(
        body(&first),
        body(&second),
        "the OPcache surface changed shape between request 1 and 2"
    );
    assert_eq!(
        body(&second),
        body(&third),
        "the OPcache surface changed shape between request 2 and 3"
    );
}

/// Verifies the reporting-only counters stay COHERENT across requests of one worker.
///
/// `start_time` must not move — it identifies the worker's cache generation, and a value that
/// drifted per request would make every rate derived from it meaningless. `num_cached_scripts`
/// must not shrink: the AOT manifest is fixed at link time, so an entry disappearing would mean
/// the model lost track of code that is still in the binary.
///
/// Both are class-B invariants: the NUMBERS are synthetic, their COHERENCE is not.
#[test]
fn web_opcache_counters_stay_coherent_across_requests() {
    let dir = make_test_dir("web_opcache_counters");
    let src = "<?php \
$s = opcache_get_status(); \
echo $s['opcache_statistics']['start_time'], ':', \
     $s['opcache_statistics']['num_cached_scripts'], ':', \
     ($s['opcache_statistics']['opcache_hit_rate'] >= 0 ? 'HR_OK' : 'HR_NEG');";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let first = http_get(&addr, "/");
    let second = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();

    let body = |r: &str| r.rsplit("\r\n\r\n").next().unwrap_or("").to_string();
    let (a, b) = (body(&first), body(&second));
    assert!(a.ends_with("HR_OK"), "hit rate must never be negative: {a:?}");
    assert_eq!(
        a, b,
        "start_time / num_cached_scripts must not drift between requests"
    );
}

/// Verifies `opcache.enable_cli` has NO effect under `--web`, where only `opcache.enable` governs.
///
/// php-src consults `enable_cli` solely on the CLI SAPI; a web request reads `opcache.enable`
/// alone. elephc resolves that gate at COMPILE time from the target SAPI, so a `--web` build with
/// `enable_cli=0` must still report an enabled cache — and a `--web` build with `enable=0` must
/// report it disabled even if `enable_cli=1`. Getting this backwards would produce a binary that
/// contradicts its own `opcache_get_configuration()`.
///
/// This is a class-A contract check and needs no reference process, which is exactly why it
/// belongs here rather than in an FPM comparison.
#[test]
fn web_opcache_gate_ignores_enable_cli() {
    let src = "<?php $s = opcache_get_status(); echo is_array($s) ? 'ON' : 'OFF';";

    for (flags, expected, why) in [
        (
            vec!["--ini", "opcache.enable=1", "--ini", "opcache.enable_cli=0"],
            "ON",
            "enable_cli=0 must not disable a web build",
        ),
        (
            vec!["--ini", "opcache.enable=0", "--ini", "opcache.enable_cli=1"],
            "OFF",
            "enable_cli=1 must not enable a web build whose opcache.enable is 0",
        ),
    ] {
        let dir = make_test_dir("web_opcache_gate");
        let bin = compile_web_with_flags(&dir, src, "app", &flags);
        let port = free_port();
        let addr = format!("127.0.0.1:{}", port);
        let mut child = spawn_server(&bin, &addr, "1");
        let resp = http_get(&addr, "/");
        let _ = child.kill();
        let _ = child.wait();

        assert!(resp.ends_with(expected), "{why}; response was {resp:?}");
    }
}

/// Pins that a `--web` build still destructs an object whose method was reached through the
/// eval bridge, in PHP's order.
///
/// THE BUG THIS PINS. A `--web` build declares an eval context in any function that calls a
/// method on a receiver needing the Mixed fallback (`promote_eval_bridge_method_argument_locals`),
/// and `has_eval_context()` then routes that function's `$this->prop` reads through
/// `__elephc_eval_property_get`. That bridge boxes the statically typed receiver into
/// `EVAL_TEMP_CELL_OFFSET` and owes the box a `__rt_decref_mixed` after the call — but
/// `pop_eval_context_class_scope()` parked the bridge status in that same slot, overwriting the
/// box's only pointer. The pending release then decref'd the status integer (always 0 on the
/// path that reaches it, so never a crash), and the receiver kept a reference forever:
///
/// ```text
/// php -n / plain build : d(a)|d(b)|d(c)|a,b,c
/// --web build (before) : |d(b)||b
/// ```
///
/// Only `b` survives: `a` and `c` are the two whose `set()` routed through `class()`, the method
/// that reads `$this->definition` through the bridge. This is the shape that left Symfony's
/// `secrets.local_vault` unregistered — `ServiceConfigurator::__destruct()` is what calls
/// `setDefinition()`, and it never ran.
///
/// WHY A `--web` TEST. The identical program is correct in a plain CLI build, because nothing
/// there declares the eval context that turns a direct property read into a bridged one. Every
/// CLI-only destructor test stayed green through this bug.
///
/// Reference value captured from `php -n` (PHP 8.5).
#[test]
fn web_bridged_property_read_still_destructs_its_receiver() {
    let src = r#"<?php
class Registry {
    public array $ids = [];
    public function add(?string $id): void { $this->ids[] = $id; echo 'd(' . $id . ')'; }
}
class Definition {
    public ?string $class = null;
    public function setClass(?string $c): static { $this->class = $c; return $this; }
}
class Node {
    private Registry $registry;
    private ?Definition $definition = null;
    private ?string $id = null;
    public function __construct(Registry $registry, Definition $definition, ?string $id) {
        $this->registry = $registry;
        $this->definition = $definition;
        $this->id = $id;
    }
    public function __destruct() { $this->registry->add($this->id); }
    public function class(?string $c): static { $this->definition->setClass($c); return $this; }
}
class Builder {
    private Registry $registry;
    public function __construct(Registry $registry) { $this->registry = $registry; }
    public function set(?string $id, ?string $class = null): Node {
        $node = new Node($this->registry, new Definition(), $id);
        return null !== $class ? $node->class($class) : $node;
    }
}
$registry = new Registry();
$builder = new Builder($registry);
$builder->set('a', 'A');
echo '|';
$builder->set('b');
echo '|';
$builder->set('c', 'C');
echo '|';
echo implode(',', $registry->ids);
"#;
    let dir = make_test_dir("web_bridged_prop_destruct");
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let first = http_get(&addr, "/");
    let second = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();

    let expected = "d(a)|d(b)|d(c)|a,b,c";
    assert!(
        first.ends_with(expected),
        "a bridged property read stranded its receiver's reference, so the destructor never ran; \
         expected a body ending {expected:?}, got {first:?}"
    );
    // A leak that only shows on a later request would still starve a long-running worker.
    assert!(
        second.ends_with(expected),
        "second request diverged from the first; expected a body ending {expected:?}, got {second:?}"
    );
}

/// A ReflectionMethod returned by an eval-backed ReflectionClass remains live while compiled
/// code stores it in nested arrays, destructures it, and checks its abstract reflection parent.
///
/// This must run through `--web`: the worker enables the allocator's double-free guard, whereas
/// the same source in a plain CLI binary can complete before the duplicate release is observed.
#[test]
fn web_eval_reflection_constructor_survives_array_roundtrip() {
    let _eval = crate::with_eval();
    let dir = make_test_dir("web_eval_reflection_constructor");
    fs::write(
        dir.join("runner.php"),
        r#"<?php
class RuntimeConstructorTarget
{
    public function __construct(string $value = 'x') {}
}
function makeRuntimeReflection(): mixed {
    return new ReflectionClass('RuntimeConstructorTarget');
}
"#,
    )
    .unwrap();

    let src = r#"<?php
function getRuntimeConstructor(mixed $reflection): ?ReflectionFunctionAbstract {
    if (!$reflection = $reflection->getConstructor()) {
        return null;
    }
    if (!$reflection->isPublic()) {
        return null;
    }
    return $reflection;
}
function inspectRuntimeConstructor(mixed $reflection): string {
    $reflection->isInternal();
    $reflection->getFileName();
    $calls = [];
    if ($constructor = getRuntimeConstructor($reflection)) {
        $calls[] = [$constructor, []];
    }

    $seen = 'none';
    foreach ($calls as $call) {
        [$method, $arguments] = $call;
        if ($method instanceof ReflectionFunctionAbstract) {
            $seen = $method instanceof ReflectionMethod ? 'method' : 'function';
            $names = [];
            foreach ($method->getParameters() as $parameter) {
                $names[] = $parameter->name;
            }
        }
    }
    return $seen;
}
$runnerFile = 'runner';
if (!function_exists('makeRuntimeReflection')) {
    include __DIR__ . '/' . $runnerFile . '.php';
}
echo inspectRuntimeConstructor(makeRuntimeReflection());
"#;
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let mut child = spawn_server(&bin, &addr, "1");
    let first = http_get(&addr, "/");
    let second = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();

    assert!(
        first.ends_with("method"),
        "the first worker request lost or double-freed the ReflectionMethod: {first:?}"
    );
    assert!(
        second.ends_with("method"),
        "the ReflectionMethod ownership diverged on a later request: {second:?}"
    );
}

/// Verifies `$_GET` and `$_POST` follow php's request-variable grammar, the one `parse_str()`
/// shares: `a[]=1&a[]=2` nests into an array, `+` is a space, and a key's dot or space becomes an
/// underscore. The hand-rolled split kept `c[]` as a literal key, so every array-shaped parameter
/// reached the application as a different request than `php -S` served.
#[test]
fn web_superglobals_nest_bracketed_keys_like_php() {
    let dir = make_test_dir("web_sg_nested");
    let src = "<?php echo json_encode(['get' => $_GET, 'post' => $_POST]);";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_request(
        &addr,
        "POST",
        "/?q[]=1&q[]=2&x+y=a+b&n[k][]=v",
        &[("Content-Type", "application/x-www-form-urlencoded")],
        "a=1&c[]=x&c[]=y&d.e=f",
    );
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        resp.ends_with(
            r#"{"get":{"q":["1","2"],"x_y":"a b","n":{"k":["v"]}},"post":{"a":"1","c":["x","y"],"d_e":"f"}}"#
        ),
        "body: {:?}",
        resp
    );
}

/// Verifies a top-level `define()` is request state in a `--web` worker: every request defines its
/// own value, the compiled program reads that value, and interpreted code sees it too. The
/// "already defined" guard of `define()` was a BSS flag nothing cleared, so request two kept
/// request one's value and never published it to the eval bridge (Laravel's `defined('LARAVEL_START')`
/// timing line vanished from every response after the first).
#[test]
fn web_define_is_per_request_and_visible_to_eval() {
    let _eval = crate::with_eval();
    let dir = make_test_dir("web_define_per_request");
    let src = "<?php define('REQ_STAMP', $_GET['n']); $code = 'echo REQ_STAMP, defined(\"REQ_STAMP\") ? \"y\" : \"n\";'; eval($code); echo '|', REQ_STAMP;";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let first = http_request(&addr, "GET", "/?n=a", &[], "");
    let second = http_request(&addr, "GET", "/?n=b", &[], "");
    let third = http_request(&addr, "GET", "/?n=c", &[], "");
    let _ = child.kill();
    let _ = child.wait();
    assert!(first.ends_with("ay|a"), "first: {:?}", first);
    assert!(second.ends_with("by|b"), "second: {:?}", second);
    assert!(third.ends_with("cy|c"), "third: {:?}", third);
}

/// Verifies a long C-string conversion in one request cannot free a live block of the next.
///
/// `__rt_cstr` keeps the buffer of its last conversion longer than 4 KiB in a static slot so the
/// next long conversion can free it. A `--web` request ends by wiping the heap arena, which left
/// that slot pointing at an address the next request reuses: the next request's own long
/// conversion freed whatever block began there. Here request 1 converts a 5000-byte path (the
/// path argument of `file_exists()`) as the first heap allocation of the request; request 2
/// allocates a 5000-byte string at the same arena address, then converts a second long path,
/// whose stale free released that string for the conversion buffer to overwrite. Laravel's
/// `mb_ucfirst()` title-case regex pattern (6 KiB) hit the same stale free as an intermittent
/// "heap debug detected double free" worker crash.
#[test]
fn web_long_cstr_buffer_does_not_outlive_the_request_arena() {
    let dir = make_test_dir("web_cstr_stale_slot");
    let src = r#"<?php
if (($_GET['r'] ?? '1') === '1') {
    $m = file_exists(str_repeat('a', 5000));
    echo 'first:', var_export($m, true);
} else {
    $s = str_repeat('Z', 5000);
    $m = file_exists(str_repeat('b', 5000));
    echo $s[0], $s[4999], var_export($m, true);
}
"#;
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let first = http_request(&addr, "GET", "/?r=1", &[], "");
    let second = http_request(&addr, "GET", "/?r=2", &[], "");
    let third = http_request(&addr, "GET", "/?r=1", &[], "");
    let fourth = http_request(&addr, "GET", "/?r=2", &[], "");
    let _ = child.kill();
    let _ = child.wait();
    assert!(first.ends_with("first:false"), "first: {:?}", first);
    assert!(second.ends_with("ZZfalse"), "second: {:?}", second);
    assert!(third.ends_with("first:false"), "third: {:?}", third);
    assert!(fourth.ends_with("ZZfalse"), "fourth: {:?}", fourth);
}

/// Issue #887: a client that completes its headers and then STALLS on the declared body is
/// terminated by `--body-read-timeout` in the DEFAULT worker isolation, answering 408.
///
/// The worker configured only a header-read timeout, so the body had no deadline: a size cap
/// bounds the bytes that arrive, never the connection's lifetime, and enough such
/// connections exhaust a worker's descriptors and task slots. The flag that would have set a
/// deadline was itself rejected in this isolation mode.
///
/// THE REQUEST IS DELIBERATELY KEEP-ALIVE. A `Connection: close` in the REQUEST would make
/// the client's own EOF indistinguishable from the server releasing the connection, so the
/// half of the fix that matters for exhaustion — the 408 carrying `Connection: close`
/// instead of leaving a timed-out connection parked in the pool — would go unproven.
#[test]
fn web_worker_body_read_timeout_terminates_a_stalled_body() {
    let dir = make_test_dir("web_body_read_timeout_stall");
    let bin = compile_web(&dir, "<?php echo \"never\";", "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server_with_args(&bin, &addr, "1", &["--body-read-timeout", "1"]);

    // Headers announce a body that never arrives, on a connection the client never offers
    // to close.
    let mut stream = TcpStream::connect(&addr).unwrap();
    // A read deadline well past the server's: without it, a regression that never closes
    // the connection would hang this test instead of failing it.
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    let head = format!(
        "POST / HTTP/1.1\r\nHost: {}\r\nContent-Length: 1024\r\n\r\n",
        addr
    );
    stream.write_all(head.as_bytes()).unwrap();
    stream.flush().unwrap();

    let mut response = String::new();
    let _ = stream.read_to_string(&mut response);
    let _ = child.kill();
    let _ = child.wait();

    assert_body_read_timeout_closed(&response, "a stalled body");
}

/// The same deadline covers a client that sends the body SLOWLY rather than not at all —
/// partial frames keep arriving, so any per-frame idle check would be satisfied while the
/// connection still never completes.
#[test]
fn web_worker_body_read_timeout_terminates_a_slow_trickle() {
    let dir = make_test_dir("web_body_read_timeout_trickle");
    let bin = compile_web(&dir, "<?php echo \"never\";", "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server_with_args(&bin, &addr, "1", &["--body-read-timeout", "1"]);

    let mut stream = TcpStream::connect(&addr).unwrap();
    // Set before the trickle: once the server has closed, the socket no longer accepts the
    // option at all (`EINVAL`), and the deadline is only useful if it is already in place.
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    let head = format!(
        "POST / HTTP/1.1\r\nHost: {}\r\nContent-Length: 4096\r\n\r\n",
        addr
    );
    stream.write_all(head.as_bytes()).unwrap();
    stream.flush().unwrap();
    // Trickle well past the deadline without ever reaching Content-Length.
    for _ in 0..20 {
        if stream.write_all(b"x").is_err() {
            break;
        }
        let _ = stream.flush();
        std::thread::sleep(Duration::from_millis(150));
    }

    let mut response = String::new();
    let _ = stream.read_to_string(&mut response);
    let _ = child.kill();
    let _ = child.wait();

    assert_body_read_timeout_closed(&response, "a trickled body");
}

/// Asserts the 408 a body-read timeout produces, INCLUDING the `Connection: close` that
/// releases the connection.
///
/// Both halves are load-bearing and neither implies the other. The status line is what only
/// the timeout produces — a client-side close cannot fabricate it. The header is the half
/// that answers the exhaustion the issue is about: a 408 on a keep-alive connection that
/// stays parked has freed nothing. `isolated_worker.rs` already did this for pool and
/// request isolation, which is why the assertion is worth pinning rather than assuming.
fn assert_body_read_timeout_closed(response: &str, what: &str) {
    assert!(
        response.starts_with("HTTP/1.1 408"),
        "{what} must be answered with 408; response was {response:?}"
    );
    let headers = response
        .split_once("\r\n\r\n")
        .map(|(head, _)| head)
        .unwrap_or(response)
        .to_ascii_lowercase();
    assert!(
        headers.contains("connection: close"),
        "{what} must be answered with a server-directed close, not left keep-alive; \
         response was {response:?}"
    );
}

/// A body that arrives WITHIN the deadline is unaffected: the timeout must bound the stalled
/// case without truncating a legitimate upload.
#[test]
fn web_worker_body_read_timeout_leaves_a_prompt_body_alone() {
    let dir = make_test_dir("web_body_read_timeout_ok");
    let bin = compile_web(
        &dir,
        "<?php echo strlen(file_get_contents(\"php://input\"));",
        "app",
    );
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server_with_args(&bin, &addr, "1", &["--body-read-timeout", "10"]);

    let mut stream = TcpStream::connect(&addr).unwrap();
    let payload = "y".repeat(64);
    let req = format!(
        "POST / HTTP/1.1\r\nHost: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        addr,
        payload.len(),
        payload
    );
    stream.write_all(req.as_bytes()).unwrap();
    stream.flush().unwrap();

    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let _ = child.kill();
    let _ = child.wait();

    let response = normalize_complete_http_response(response);
    assert!(
        response.starts_with("HTTP/1.1 200") && response.ends_with("64"),
        "a prompt body must be served normally; response was {response:?}"
    );
}

/// Verifies a superglobal that is still aliased by a local survives the mutating builtins.
///
/// Under `--web` the superglobals are concrete hashes behind a global symbol. `ksort()`,
/// `array_pop()`, `asort()` and `krsort()` split a shared hash through a CONSUMING copy-on-write
/// helper, and the global write-back then retired the previous hash a second time, so
/// `$copy = $_GET; ksort($_GET);` left `$copy` pointing at freed memory: its `count()` came
/// back as a garbage integer. Each line below is real PHP output for the same program.
#[test]
fn aliased_superglobal_survives_mutating_builtins() {
    let dir = make_test_dir("web_aliased_superglobal");
    let src = r#"<?php
$copy = $_GET; ksort($_GET);
echo count($copy), "|", count($_GET), "|", implode(",", array_keys($_GET)), "\n";
$c2 = $_GET; $last = array_pop($_GET);
echo count($c2), "|", count($_GET), "|", $last, "\n";
$c5 = $_GET; asort($_GET);
echo count($c5), "|", count($_GET), "\n";
$c6 = $_GET; krsort($_GET);
echo count($c6), "|", implode(",", array_keys($_GET)), "\n";
"#;
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let r1 = http_get(&addr, "/?a=1&b=2&c=3");
    let r2 = http_get(&addr, "/?a=1&b=2&c=3");
    let _ = child.kill();
    let _ = child.wait();
    let expected = "3|3|a,b,c\n3|2|3\n2|2\n2|b,a\n";
    assert!(r1.ends_with(expected), "first response body: {:?}", r1);
    assert!(r2.ends_with(expected), "second response body: {:?}", r2);
}

/// The Mixed-valued hash builtins must keep an aliased superglobal alive.
#[test]
fn aliased_superglobal_survives_new_mixed_hash_builtins() {
    let dir = make_test_dir("web_aliased_superglobal_mixed");
    let src = r#"<?php
$c1 = $_GET; array_shift($_GET);
echo count($c1), "|", count($_GET), "|", implode(",", array_keys($_GET)), "\n";
$c2 = $_GET; array_unshift($_GET, "n0");
echo count($c2), "|", count($_GET), "|", implode(",", array_keys($_GET)), "\n";
$c3 = $_GET; rsort($_GET);
echo count($c3), "|", count($_GET), "|", implode(",", array_keys($_GET)), "\n";
$c4 = $_GET; array_reverse($_GET);
echo count($c4), "|", count($_GET), "\n";
"#;
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let r1 = http_get(&addr, "/?a=1&b=2&c=3");
    let r2 = http_get(&addr, "/?a=1&b=2&c=3");
    let _ = child.kill();
    let _ = child.wait();
    let expected = "3|2|b,c\n2|3|0,b,c\n3|3|0,1,2\n3|3\n";
    assert!(r1.ends_with(expected), "first response body: {:?}", r1);
    assert!(r2.ends_with(expected), "second response body: {:?}", r2);
}

/// A request superglobal passed by reference is written: to a user function (`mixed &$a`,
/// `array &$a`) and to `rsort()`, which a gradual array reaches through the
/// `__elephc_rsort_mixed(mixed &$array)` prelude. The argument used to be a copy of the
/// superglobal's storage, so every write was lost and `rsort($_GET)` left `a,b,c` in place.
/// Body from php 8.5 `php -S`.
#[test]
fn web_superglobal_passed_by_reference_is_written() {
    let dir = make_test_dir("web_superglobal_by_ref");
    let src = r#"<?php
function f(&$a) { $a = ["x" => 9]; }
function g(array &$a) { $a["y"] = 8; }
rsort($_GET); echo implode(",", array_keys($_GET)), "=", implode(",", $_GET), "|";
f($_GET); echo implode(",", array_keys($_GET)), "|";
g($_POST); echo implode(",", array_keys($_POST));
"#;
    let bin = compile_web(&dir, src, "app");
    let addr = format!("127.0.0.1:{}", free_port());
    let mut child = spawn_server(&bin, &addr, "1");
    let first = http_get(&addr, "/?a=1&b=2&c=3");
    let second = http_get(&addr, "/?a=1&b=2&c=3");
    let _ = child.kill();
    let _ = child.wait();
    assert!(first.ends_with("0,1,2=3,2,1|x|y"), "first response: {first:?}");
    assert!(second.ends_with("0,1,2=3,2,1|x|y"), "second response: {second:?}");
}

/// `array_push()` onto a request superglobal publishes the grown or split table without
/// releasing the old one a second time (#1341).
///
/// Under `--web` the request superglobals are associative arrays read with `LoadGlobal`. A push
/// that grows the table, or splits it because `$held` still shares it, must publish the result
/// the way `$_GET[] = $v` does; retiring the old pointer on top of what the insert already
/// released double-freed it, which a later request then trips over.
#[test]
fn web_array_push_onto_a_request_superglobal_keeps_the_worker_alive() {
    let dir = make_test_dir("web_array_push_super");
    let src = "<?php $held = $_GET; for ($i = 0; $i < 40; $i++) { array_push($_GET, $i, 'v' . $i); } echo count($_GET), '/', count($held);";
    let bin = compile_web_with_flags(&dir, src, "app", &["--heap-debug"]);
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let responses: Vec<String> =
        (0..4).map(|_| http_request(&addr, "GET", "/?a=1&b=2", &[], "")).collect();
    let _ = child.kill();
    let _ = child.wait();
    for (index, response) in responses.iter().enumerate() {
        assert!(response.ends_with("82/2"), "response {index}: {response:?}");
    }
}


/// `filter.default` filters `$_GET` while `filter_input()` still returns the raw request value,
/// and `ini_get()` reports the baked directive.
#[test]
fn web_filter_default_filters_superglobals_and_keeps_raw_input() {
    let dir = make_test_dir("web_filter_default");
    let src = r#"<?php echo $_GET["a"], "|", filter_input(INPUT_GET, "a"), "|", filter_input(INPUT_GET, "a", FILTER_SANITIZE_SPECIAL_CHARS), "|", ini_get("filter.default");"#;
    let bin = compile_web_with_flags(&dir, src, "app", &["--ini", "filter.default=special_chars"]);
    let addr = format!("127.0.0.1:{}", free_port());
    let _server = spawn_server(&bin, &addr, "1");
    let response = http_get(&addr, "/?a=%3Cb%3Ex%3C%2Fb%3E");
    assert!(
        response.ends_with("&#60;b&#62;x&#60;/b&#62;|<b>x</b>|&#60;b&#62;x&#60;/b&#62;|special_chars"),
        "response: {response:?}"
    );
}


/// A configured `filter.default` applies even when the program never names a filter function.
#[test]
fn web_filter_default_applies_without_a_filter_call() {
    let dir = make_test_dir("web_filter_default_auto");
    let src = r#"<?php echo $_GET["a"];"#;
    let bin = compile_web_with_flags(&dir, src, "app", &["--ini", "filter.default=special_chars"]);
    let addr = format!("127.0.0.1:{}", free_port());
    let _server = spawn_server(&bin, &addr, "1");
    let response = http_get(&addr, "/?a=%3Cb%3Ex%3C%2Fb%3E");
    assert!(response.ends_with("&#60;b&#62;x&#60;/b&#62;"), "response: {response:?}");
}

/// `filter.default` stores the filter's native result type, not a coerced string.
#[test]
fn web_filter_default_preserves_boolean_result_types() {
    let dir = make_test_dir("web_filter_default_bool");
    let src = r#"<?php var_dump($_GET["yes"], $_GET["no"]);"#;
    let bin = compile_web_with_flags(&dir, src, "app", &["--ini", "filter.default=boolean"]);
    let addr = format!("127.0.0.1:{}", free_port());
    let _server = spawn_server(&bin, &addr, "1");
    let response = http_get(&addr, "/?yes=yes&no=nope");
    assert!(response.contains("bool(true)"), "response: {response:?}");
    assert!(response.contains("bool(false)"), "response: {response:?}");
    assert!(!response.contains("string(1) \"1\""), "response: {response:?}");
}

/// `filter.default` resolves filter names case-insensitively like php-src.
#[test]
fn web_filter_default_name_is_case_insensitive() {
    let dir = make_test_dir("web_filter_default_case");
    let src = r#"<?php var_dump($_GET["a"], $_GET["b"]);"#;
    let bin = compile_web_with_flags(&dir, src, "app", &["--ini", "filter.default=INT"]);
    let addr = format!("127.0.0.1:{}", free_port());
    let _server = spawn_server(&bin, &addr, "1");
    let response = http_get(&addr, "/?a=42&b=x");
    assert!(response.contains("int(42)"), "response: {response:?}");
    assert!(response.contains("bool(false)"), "response: {response:?}");
}

/// `filter.default=string` uses PHP's internal NO_ENCODE_QUOTES default flags.
#[test]
fn web_filter_default_string_keeps_default_no_encode_quotes() {
    let dir = make_test_dir("web_filter_default_string_flags");
    let src = r#"<?php var_dump($_GET["a"]);"#;
    let bin = compile_web_with_flags(&dir, src, "app", &["--ini", "filter.default=string"]);
    let addr = format!("127.0.0.1:{}", free_port());
    let _server = spawn_server(&bin, &addr, "1");
    let response = http_get(&addr, "/?a=%22%3Cb%3E%22");
    assert!(response.contains(r#"string(2) """#), "response: {response:?}");
}

/// `filter_input_array()` defaults `$options` to `FILTER_DEFAULT` like php-src.
#[test]
fn web_filter_input_array_defaults_options() {
    let dir = make_test_dir("web_filter_input_array_default");
    let src = r#"<?php echo json_encode(filter_input_array(INPUT_GET));"#;
    let bin = compile_web(&dir, src, "app");
    let addr = format!("127.0.0.1:{}", free_port());
    let _server = spawn_server(&bin, &addr, "1");
    let response = http_get(&addr, "/?a=1&b=two");
    assert!(
        response.ends_with(r#"{"a":"1","b":"two"}"#),
        "response: {response:?}"
    );
}

/// `filter_input()` reads the original request snapshot, not a later superglobal mutation.
#[test]
fn web_filter_input_uses_raw_request_snapshot() {
    let dir = make_test_dir("web_filter_input_raw");
    let src = r#"<?php $_GET["a"] = "changed"; echo filter_input(INPUT_GET, "a"), "|", $_GET["a"];"#;
    let bin = compile_web(&dir, src, "app");
    let addr = format!("127.0.0.1:{}", free_port());
    let _server = spawn_server(&bin, &addr, "1");
    let response = http_get(&addr, "/?a=original");
    assert!(response.ends_with("original|changed"), "response: {response:?}");
}

/// A persistent worker snapshots fresh raw input for every request.
#[test]
fn web_filter_input_refreshes_raw_snapshot_per_request() {
    let dir = make_test_dir("web_filter_input_refresh");
    let src = r#"<?php echo filter_input(INPUT_GET, "a"), "|", $_GET["a"];"#;
    let bin = compile_web(&dir, src, "app");
    let addr = format!("127.0.0.1:{}", free_port());
    let _server = spawn_server(&bin, &addr, "1");
    for (query, expected) in [("/?a=first", "first|first"), ("/?a=second", "second|second")] {
        let response = http_get(&addr, query);
        assert!(response.ends_with(expected), "response: {response:?}");
    }
}

#[path = "web/memory_metrics.rs"]
mod memory_metrics;

#[path = "web/environment.rs"]
mod environment;

#[path = "web/getopt.rs"]
mod getopt;

/// mbstring request settings and catalog identity across reused prefork workers.
#[path = "web/mbstring.rs"]
mod mbstring;

/// `print_r()` of an array reaches the response: its structure was written straight to the
/// server's stdout, and the client only ever got the word `Array`.
#[test]
fn web_print_r_of_an_array_reaches_the_response() {
    let dir = make_test_dir("web_print_r_response");
    let bin = compile_web(&dir, "<?php print_r(['a' => 1]);", "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(raw_response_body(&resp), "Array\n(\n    [a] => 1\n)\n", "response: {resp:?}");
}

/// php compares `session.cookie_samesite` without case: Symfony's `lax` was refused, so every
/// session cookie went out without its `SameSite` attribute.
#[test]
fn web_session_cookie_samesite_takes_php_spellings() {
    let dir = make_test_dir("web_samesite_case");
    let src = "<?php\n\
        var_dump(ini_set('session.cookie_samesite', 'lax') !== false);\n\
        var_dump(ini_set('session.cookie_samesite', 'bogus'));\n\
        session_start();\n\
        echo ini_get('session.cookie_samesite');\n";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert!(raw_response_body(&resp).ends_with("lax"), "response: {resp:?}");
}

/// `ob_start()` left open at the end of a request is flushed into the response, as php does.
#[test]
fn web_an_open_output_buffer_reaches_the_response() {
    let dir = make_test_dir("web_open_output_buffer");
    let bin = compile_web(&dir, "<?php ob_start(); echo 'kept';", "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(raw_response_body(&resp), "kept", "response: {resp:?}");
}

/// A nested write into a superglobal hands its hash to the parent fetch, which consumes it: the
/// storeback released it again, and Symfony's session died on `$_SESSION[$bag][$key] = $value`.
#[test]
fn web_a_nested_superglobal_write_keeps_the_hash_alive() {
    let dir = make_test_dir("web_nested_superglobal_write");
    let src = "<?php\n\
        $_SESSION = [];\n\
        $_SESSION['bag'] = [];\n\
        $_SESSION['bag']['a'] = 1;\n\
        $bound = &$_SESSION['bag'];\n\
        $bound['b'] = 2;\n\
        $_SESSION['bag']['c'] = 3;\n\
        echo json_encode($_SESSION);\n";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(raw_response_body(&resp), "{\"bag\":{\"a\":1,\"b\":2,\"c\":3}}", "response: {resp:?}");
}

/// `setcookie()` takes php's options array, spells a removal `deleted`, and never sends a negative
/// `Max-Age`. A session cookie replaces the ones sent before it, as php's does.
#[test]
fn web_cookies_follow_php_rules() {
    let dir = make_test_dir("web_cookie_rules");
    let src = "<?php\n\
        setcookie('a', '', ['path' => '/', 'httponly' => true, 'samesite' => 'lax']);\n\
        setcookie('c', 'v', ['path' => '/x']);\n\
        setcookie('e', 'v', 1, '/q');\n\
        setcookie('PHPSESSID', '', 0, '/');\n\
        session_start();\n\
        $l = array_map(fn ($h) => str_starts_with($h, 'Set-Cookie: PHPSESSID=') ? substr($h, 0, 22) . 'ID' . substr($h, -8) : $h, headers_list());\n\
        echo implode(\"\\n\", array_filter($l, fn ($h) => str_starts_with($h, 'Set-Cookie')));\n";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(
        raw_response_body(&resp),
        "Set-Cookie: a=deleted; expires=Thu, 01 Jan 1970 00:00:01 GMT; Max-Age=0; path=/; HttpOnly; SameSite=lax\n\
         Set-Cookie: c=v; path=/x\n\
         Set-Cookie: e=v; expires=Thu, 01 Jan 1970 00:00:01 GMT; Max-Age=0; path=/q\n\
         Set-Cookie: PHPSESSID=ID; path=/",
        "response: {resp:?}"
    );
}

/// Verifies the last diagnostic and the run-time `class_alias()` table do not cross a worker's
/// request boundary. php frees both at request shutdown: request 2 starts with
/// `error_get_last() === null` and may register the same alias again.
#[test]
fn web_last_error_and_class_alias_reset_between_requests() {
    let dir = make_test_dir("web_last_error_alias_reset");
    let src = r#"<?php
class Original {}
$alias = 'Al' . ($_GET['n'] ?? 'x');
if (($_GET['first'] ?? '') === '1') {
    trigger_error('first request notice', E_USER_NOTICE);
}
echo error_get_last() === null ? 'clean' : 'stale', '|';
echo var_export(class_alias('Original', $alias), true), '|';
echo var_export(class_exists($alias), true);
"#;
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let r1 = http_request(&addr, "GET", "/?first=1", &[], "");
    let r2 = http_request(&addr, "GET", "/", &[], "");
    let _ = child.kill();
    let _ = child.wait();
    assert!(r2.ends_with("clean|true|true"), "r2 saw request 1 state: {:?} (r1 {:?})", r2, r1);
}

/// Verifies `--heap-debug` works under `--web`: the flag is set in the master before the workers
/// fork, and each request ends with the allocator summary on the server's stderr (AIC #68).
#[test]
fn web_heap_debug_reports_after_each_request() {
    let dir = make_test_dir("web_heap_debug");
    let bin = compile_web_with_flags(
        &dir,
        "<?php $a = [str_repeat('x', 40), 'y']; echo count($a), ':', strlen($a[0]);",
        "app",
        &["--web-isolation=pool", "--heap-debug"],
    );
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let stderr_path = dir.join("server.stderr");
    let stderr = fs::File::create(&stderr_path).expect("create heap-debug stderr capture");
    let mut child = Command::new(&bin)
        .args(["--listen", &addr, "--workers", "1"])
        .stderr(Stdio::from(stderr))
        .spawn_group()
        .expect("spawn heap-debug server");
    wait_until_ready(&addr);

    let first = http_request(&addr, "GET", "/", &[], "");
    let second = http_request(&addr, "GET", "/", &[], "");
    let pid = child.id();
    let _ = Command::new("kill").args(["-TERM", &pid.to_string()]).status();
    let _ = child.wait();
    let diagnostics = fs::read_to_string(&stderr_path).expect("read heap-debug diagnostics");

    assert!(raw_response_body(&first).contains("2:40"), "first response: {first:?}");
    assert!(raw_response_body(&second).contains("2:40"), "second response: {second:?}");
    assert_eq!(
        diagnostics.matches("HEAP DEBUG: allocs=").count(),
        2,
        "expected one heap-debug report per request: {diagnostics:?}"
    );
    assert!(diagnostics.contains("HEAP DEBUG: leak summary"), "no leak summary: {diagnostics:?}");
}

/// The PHP source that dumps the four request-input superglobals as one JSON document.
const INPUT_DUMP_SRC: &str = "<?php echo json_encode(['GET' => $_GET, 'POST' => $_POST, 'COOKIE' => $_COOKIE, 'REQUEST' => $_REQUEST], JSON_UNESCAPED_SLASHES | JSON_INVALID_UTF8_SUBSTITUTE | JSON_PARTIAL_OUTPUT_ON_ERROR | JSON_PRESERVE_ZERO_FRACTION | JSON_FORCE_OBJECT);";

/// Sends one request and returns the response body without its headers.
fn body_of(addr: &str, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> String {
    let response = http_request(addr, method, path, headers, body);
    response
        .split_once("\r\n\r\n")
        .map(|(_, body)| body.to_string())
        .unwrap_or(response)
}

/// `$_GET`, `$_POST` (urlencoded and multipart), `$_COOKIE` and `$_REQUEST` match, byte for
/// byte, what `php -S` 8.5.10 printed for the same requests: nesting, `[]` append, name
/// mangling, malformed brackets, scalar/array conflicts, numeric keys, cookie syntax with its
/// first-wins rule, and the recursive `$_REQUEST` overlay that leaves cookies out.
#[test]
fn web_request_input_shapes_match_php() {
    let dir = make_test_dir("web_input_shapes");
    let bin = compile_web(&dir, INPUT_DUMP_SRC, "app");
    let addr = format!("127.0.0.1:{}", free_port());
    let _server = spawn_server(&bin, &addr, "1");
    let multipart: &[(&str, &[(&str, &str)], &str)] = &[
        ("MP a[b] twice", &[("a[b]", "1"), ("a[b]", "2")], r##"{"GET":{},"POST":{"a":{"b":"2"}},"COOKIE":{},"REQUEST":{"a":{"b":"2"}}}"##),
        ("MP c[] twice", &[("c[]", "1"), ("c[]", "2")], r##"{"GET":{},"POST":{"c":{"0":"1","1":"2"}},"COOKIE":{},"REQUEST":{"c":{"0":"1","1":"2"}}}"##),
        ("MP a.b twice", &[("a.b", "1"), ("a.b", "2")], r##"{"GET":{},"POST":{"a_b":"2"},"COOKIE":{},"REQUEST":{"a_b":"2"}}"##),
        ("MP a b twice", &[("a b", "1"), ("a b", "2")], r##"{"GET":{},"POST":{"a_b":"2"},"COOKIE":{},"REQUEST":{"a_b":"2"}}"##),
        ("MP a[ twice", &[("a[", "1"), ("a[", "2")], r##"{"GET":{},"POST":{"a_":"2"},"COOKIE":{},"REQUEST":{"a_":"2"}}"##),
        ("MP [a] twice", &[("[a]", "1"), ("[a]", "2")], r##"{"GET":{},"POST":{},"COOKIE":{},"REQUEST":{}}"##),
        ("MP  lead twice", &[(" lead", "1"), (" lead", "2")], r##"{"GET":{},"POST":{"lead":"2"},"COOKIE":{},"REQUEST":{"lead":"2"}}"##),
        ("MP mixed", &[("a", "1"), ("a[b]", "2"), ("c[]", "3"), ("c[]", "4"), ("d[x][y]", "5")], r##"{"GET":{},"POST":{"a":{"b":"2"},"c":{"0":"3","1":"4"},"d":{"x":{"y":"5"}}},"COOKIE":{},"REQUEST":{"a":{"b":"2"},"c":{"0":"3","1":"4"},"d":{"x":{"y":"5"}}}}"##),
    ];
    let cases: &[(&str, &str, &str, &[(&str, &str)], &str, &str)] = &[
        (r##"GET a[b]=1"##, "GET", r##"/?a[b]=1"##, &[], r##""##, r##"{"GET":{"a":{"b":"1"}},"POST":{},"COOKIE":{},"REQUEST":{"a":{"b":"1"}}}"##),
        (r##"GET c[]=2&c[]=3"##, "GET", r##"/?c[]=2&c[]=3"##, &[], r##""##, r##"{"GET":{"c":{"0":"2","1":"3"}},"POST":{},"COOKIE":{},"REQUEST":{"c":{"0":"2","1":"3"}}}"##),
        (r##"GET a[b][c][]=x"##, "GET", r##"/?a[b][c][]=x"##, &[], r##""##, r##"{"GET":{"a":{"b":{"c":{"0":"x"}}}},"POST":{},"COOKIE":{},"REQUEST":{"a":{"b":{"c":{"0":"x"}}}}}"##),
        (r##"GET a=1&a[b]=2"##, "GET", r##"/?a=1&a[b]=2"##, &[], r##""##, r##"{"GET":{"a":{"b":"2"}},"POST":{},"COOKIE":{},"REQUEST":{"a":{"b":"2"}}}"##),
        (r##"GET a[b]=2&a=1"##, "GET", r##"/?a[b]=2&a=1"##, &[], r##""##, r##"{"GET":{"a":"1"},"POST":{},"COOKIE":{},"REQUEST":{"a":"1"}}"##),
        (r##"GET a.b=1"##, "GET", r##"/?a.b=1"##, &[], r##""##, r##"{"GET":{"a_b":"1"},"POST":{},"COOKIE":{},"REQUEST":{"a_b":"1"}}"##),
        (r##"GET a%20b=1"##, "GET", r##"/?a%20b=1"##, &[], r##""##, r##"{"GET":{"a_b":"1"},"POST":{},"COOKIE":{},"REQUEST":{"a_b":"1"}}"##),
        (r##"GET a[=1"##, "GET", r##"/?a[=1"##, &[], r##""##, r##"{"GET":{"a_":"1"},"POST":{},"COOKIE":{},"REQUEST":{"a_":"1"}}"##),
        (r##"GET a]b=1"##, "GET", r##"/?a]b=1"##, &[], r##""##, r##"{"GET":{"a]b":"1"},"POST":{},"COOKIE":{},"REQUEST":{"a]b":"1"}}"##),
        (r##"GET [a]=1"##, "GET", r##"/?[a]=1"##, &[], r##""##, r##"{"GET":{},"POST":{},"COOKIE":{},"REQUEST":{}}"##),
        (r##"GET a[b=1"##, "GET", r##"/?a[b=1"##, &[], r##""##, r##"{"GET":{"a_b":"1"},"POST":{},"COOKIE":{},"REQUEST":{"a_b":"1"}}"##),
        (r##"GET %20%20lead=1"##, "GET", r##"/?%20%20lead=1"##, &[], r##""##, r##"{"GET":{"lead":"1"},"POST":{},"COOKIE":{},"REQUEST":{"lead":"1"}}"##),
        (r##"GET =empty"##, "GET", r##"/?=empty"##, &[], r##""##, r##"{"GET":{},"POST":{},"COOKIE":{},"REQUEST":{}}"##),
        (r##"GET k="##, "GET", r##"/?k="##, &[], r##""##, r##"{"GET":{"k":""},"POST":{},"COOKIE":{},"REQUEST":{"k":""}}"##),
        (r##"GET novalue"##, "GET", r##"/?novalue"##, &[], r##""##, r##"{"GET":{"novalue":""},"POST":{},"COOKIE":{},"REQUEST":{"novalue":""}}"##),
        (r##"GET x=1&&y=2&"##, "GET", r##"/?x=1&&y=2&"##, &[], r##""##, r##"{"GET":{"x":"1","y":"2"},"POST":{},"COOKIE":{},"REQUEST":{"x":"1","y":"2"}}"##),
        (r##"GET +a+=%41+b"##, "GET", r##"/?+a+=%41+b"##, &[], r##""##, r##"{"GET":{"a_":"A b"},"POST":{},"COOKIE":{},"REQUEST":{"a_":"A b"}}"##),
        (r##"GET p%zz=%zz%4"##, "GET", r##"/?p%zz=%zz%4"##, &[], r##""##, r##"{"GET":{"p%zz":"%zz%4"},"POST":{},"COOKIE":{},"REQUEST":{"p%zz":"%zz%4"}}"##),
        (r##"GET dup=1&dup=2"##, "GET", r##"/?dup=1&dup=2"##, &[], r##""##, r##"{"GET":{"dup":"2"},"POST":{},"COOKIE":{},"REQUEST":{"dup":"2"}}"##),
        (r##"GET nul%00x=1"##, "GET", r##"/?nul%00x=1"##, &[], r##""##, r##"{"GET":{"nul":"1"},"POST":{},"COOKIE":{},"REQUEST":{"nul":"1"}}"##),
        (r##"GET nul=a%00b"##, "GET", r##"/?nul=a%00b"##, &[], r##""##, r##"{"GET":{"nul":"a\u0000b"},"POST":{},"COOKIE":{},"REQUEST":{"nul":"a\u0000b"}}"##),
        (r##"GET a[5]=x&a[]=y"##, "GET", r##"/?a[5]=x&a[]=y"##, &[], r##""##, r##"{"GET":{"a":{"5":"x","6":"y"}},"POST":{},"COOKIE":{},"REQUEST":{"a":{"5":"x","6":"y"}}}"##),
        (r##"GET a[-5]=x&a[]=y"##, "GET", r##"/?a[-5]=x&a[]=y"##, &[], r##""##, r##"{"GET":{"a":{"-5":"x","-4":"y"}},"POST":{},"COOKIE":{},"REQUEST":{"a":{"-5":"x","-4":"y"}}}"##),
        (r##"GET a[9223372036854775807]=x&a[]=y"##, "GET", r##"/?a[9223372036854775807]=x&a[]=y"##, &[], r##""##, r##"{"GET":{"a":{"9223372036854775807":"x"}},"POST":{},"COOKIE":{},"REQUEST":{"a":{"9223372036854775807":"x"}}}"##),
        (r##"GET a=1;b=2"##, "GET", r##"/?a=1;b=2"##, &[], r##""##, r##"{"GET":{"a":"1;b=2"},"POST":{},"COOKIE":{},"REQUEST":{"a":"1;b=2"}}"##),
        (r##"GET a[b]c=1"##, "GET", r##"/?a[b]c=1"##, &[], r##""##, r##"{"GET":{"a":{"b":"1"}},"POST":{},"COOKIE":{},"REQUEST":{"a":{"b":"1"}}}"##),
        (r##"GET a[b][=1"##, "GET", r##"/?a[b][=1"##, &[], r##""##, r##"{"GET":{"a":{"b":"1"}},"POST":{},"COOKIE":{},"REQUEST":{"a":{"b":"1"}}}"##),
        (r##"GET a[%20b]=1"##, "GET", r##"/?a[%20b]=1"##, &[], r##""##, r##"{"GET":{"a":{" b":"1"}},"POST":{},"COOKIE":{},"REQUEST":{"a":{" b":"1"}}}"##),
        (r##"GET a[b.c]=1"##, "GET", r##"/?a[b.c]=1"##, &[], r##""##, r##"{"GET":{"a":{"b.c":"1"}},"POST":{},"COOKIE":{},"REQUEST":{"a":{"b.c":"1"}}}"##),
        (r##"GET a.b[c.d]=1"##, "GET", r##"/?a.b[c.d]=1"##, &[], r##""##, r##"{"GET":{"a_b":{"c.d":"1"}},"POST":{},"COOKIE":{},"REQUEST":{"a_b":{"c.d":"1"}}}"##),
        (r##"GET a%20b[c%20d]=1"##, "GET", r##"/?a%20b[c%20d]=1"##, &[], r##""##, r##"{"GET":{"a_b":{"c d":"1"}},"POST":{},"COOKIE":{},"REQUEST":{"a_b":{"c d":"1"}}}"##),
        (r##"GET a[][b]=1&a[][b]=2"##, "GET", r##"/?a[][b]=1&a[][b]=2"##, &[], r##""##, r##"{"GET":{"a":{"0":{"b":"1"},"1":{"b":"2"}}},"POST":{},"COOKIE":{},"REQUEST":{"a":{"0":{"b":"1"},"1":{"b":"2"}}}}"##),
        (r##"GET a[b]=1&a[b][c]=2"##, "GET", r##"/?a[b]=1&a[b][c]=2"##, &[], r##""##, r##"{"GET":{"a":{"b":{"c":"2"}}},"POST":{},"COOKIE":{},"REQUEST":{"a":{"b":{"c":"2"}}}}"##),
        (r##"GET a[b][c]=2&a[b]=1"##, "GET", r##"/?a[b][c]=2&a[b]=1"##, &[], r##""##, r##"{"GET":{"a":{"b":"1"}},"POST":{},"COOKIE":{},"REQUEST":{"a":{"b":"1"}}}"##),
        (r##"GET a[]=1&a=2"##, "GET", r##"/?a[]=1&a=2"##, &[], r##""##, r##"{"GET":{"a":"2"},"POST":{},"COOKIE":{},"REQUEST":{"a":"2"}}"##),
        (r##"GET 0=x&1=y"##, "GET", r##"/?0=x&1=y"##, &[], r##""##, r##"{"GET":{"0":"x","1":"y"},"POST":{},"COOKIE":{},"REQUEST":{"0":"x","1":"y"}}"##),
        (r##"GET 01=x&-1=y&1.5=z"##, "GET", r##"/?01=x&-1=y&1.5=z"##, &[], r##""##, r##"{"GET":{"01":"x","-1":"y","1_5":"z"},"POST":{},"COOKIE":{},"REQUEST":{"01":"x","-1":"y","1_5":"z"}}"##),
        (r##"GET a[__Host-y]=1"##, "GET", r##"/?a[__Host-y]=1"##, &[], r##""##, r##"{"GET":{"a":{}},"POST":{},"COOKIE":{},"REQUEST":{"a":{}}}"##),
        (r##"GET a[b]]=1"##, "GET", r##"/?a[b]]=1"##, &[], r##""##, r##"{"GET":{"a":{"b":"1"}},"POST":{},"COOKIE":{},"REQUEST":{"a":{"b":"1"}}}"##),
        (r##"GET a[[b]=1"##, "GET", r##"/?a[[b]=1"##, &[], r##""##, r##"{"GET":{"a":{"[b":"1"}},"POST":{},"COOKIE":{},"REQUEST":{"a":{"[b":"1"}}}"##),
        (r##"GET []=1"##, "GET", r##"/?[]=1"##, &[], r##""##, r##"{"GET":{},"POST":{},"COOKIE":{},"REQUEST":{}}"##),
        (r##"GET a%5Bb%5D=1"##, "GET", r##"/?a%5Bb%5D=1"##, &[], r##""##, r##"{"GET":{"a":{"b":"1"}},"POST":{},"COOKIE":{},"REQUEST":{"a":{"b":"1"}}}"##),
        (r##"GET a%00b[c]=1"##, "GET", r##"/?a%00b[c]=1"##, &[], r##""##, r##"{"GET":{"a":"1"},"POST":{},"COOKIE":{},"REQUEST":{"a":"1"}}"##),
        (r##"GET a[]=1&a[5]=2&a[]=3"##, "GET", r##"/?a[]=1&a[5]=2&a[]=3"##, &[], r##""##, r##"{"GET":{"a":{"0":"1","5":"2","6":"3"}},"POST":{},"COOKIE":{},"REQUEST":{"a":{"0":"1","5":"2","6":"3"}}}"##),
        (r##"POST a[b]=1"##, "POST", r##"/"##, &[("Content-Type", r##"application/x-www-form-urlencoded"##)], r##"a[b]=1"##, r##"{"GET":{},"POST":{"a":{"b":"1"}},"COOKIE":{},"REQUEST":{"a":{"b":"1"}}}"##),
        (r##"POST c[]=2&c[]=3"##, "POST", r##"/"##, &[("Content-Type", r##"application/x-www-form-urlencoded"##)], r##"c[]=2&c[]=3"##, r##"{"GET":{},"POST":{"c":{"0":"2","1":"3"}},"COOKIE":{},"REQUEST":{"c":{"0":"2","1":"3"}}}"##),
        (r##"POST a=1&a[b]=2"##, "POST", r##"/"##, &[("Content-Type", r##"application/x-www-form-urlencoded"##)], r##"a=1&a[b]=2"##, r##"{"GET":{},"POST":{"a":{"b":"2"}},"COOKIE":{},"REQUEST":{"a":{"b":"2"}}}"##),
        (r##"POST a.b=1&a%20b=2"##, "POST", r##"/"##, &[("Content-Type", r##"application/x-www-form-urlencoded"##)], r##"a.b=1&a%20b=2"##, r##"{"GET":{},"POST":{"a_b":"2"},"COOKIE":{},"REQUEST":{"a_b":"2"}}"##),
        (r##"POST x=1&&y=2&"##, "POST", r##"/"##, &[("Content-Type", r##"application/x-www-form-urlencoded"##)], r##"x=1&&y=2&"##, r##"{"GET":{},"POST":{"x":"1","y":"2"},"COOKIE":{},"REQUEST":{"x":"1","y":"2"}}"##),
        (r##"POST nul%00x=1&k=a%00b"##, "POST", r##"/"##, &[("Content-Type", r##"application/x-www-form-urlencoded"##)], r##"nul%00x=1&k=a%00b"##, r##"{"GET":{},"POST":{"nul":"1","k":"a\u0000b"},"COOKIE":{},"REQUEST":{"nul":"1","k":"a\u0000b"}}"##),
        (r##"POST a[b][c][]=x&a[b][c][]=y"##, "POST", r##"/"##, &[("Content-Type", r##"application/x-www-form-urlencoded"##)], r##"a[b][c][]=x&a[b][c][]=y"##, r##"{"GET":{},"POST":{"a":{"b":{"c":{"0":"x","1":"y"}}}},"COOKIE":{},"REQUEST":{"a":{"b":{"c":{"0":"x","1":"y"}}}}}"##),
        (r##"POST k=%zz&j=%"##, "POST", r##"/"##, &[("Content-Type", r##"application/x-www-form-urlencoded"##)], r##"k=%zz&j=%"##, r##"{"GET":{},"POST":{"k":"%zz","j":"%"},"COOKIE":{},"REQUEST":{"k":"%zz","j":"%"}}"##),
        (r##"COOKIE a=1; b=2"##, "GET", r##"/"##, &[("Cookie", r##"a=1; b=2"##)], r##""##, r##"{"GET":{},"POST":{},"COOKIE":{"a":"1","b":"2"},"REQUEST":{}}"##),
        (r##"COOKIE a=1; a=2; a=3"##, "GET", r##"/"##, &[("Cookie", r##"a=1; a=2; a=3"##)], r##""##, r##"{"GET":{},"POST":{},"COOKIE":{"a":"1"},"REQUEST":{}}"##),
        (r##"COOKIE a[b]=1"##, "GET", r##"/"##, &[("Cookie", r##"a[b]=1"##)], r##""##, r##"{"GET":{},"POST":{},"COOKIE":{"a":{"b":"1"}},"REQUEST":{}}"##),
        (r##"COOKIE a[]=1; a[]=2"##, "GET", r##"/"##, &[("Cookie", r##"a[]=1; a[]=2"##)], r##""##, r##"{"GET":{},"POST":{},"COOKIE":{"a":{"0":"1","1":"2"}},"REQUEST":{}}"##),
        (r##"COOKIE a.b=1"##, "GET", r##"/"##, &[("Cookie", r##"a.b=1"##)], r##""##, r##"{"GET":{},"POST":{},"COOKIE":{"a_b":"1"},"REQUEST":{}}"##),
        (r##"COOKIE a b=1"##, "GET", r##"/"##, &[("Cookie", r##"a b=1"##)], r##""##, r##"{"GET":{},"POST":{},"COOKIE":{"a_b":"1"},"REQUEST":{}}"##),
        (r##"COOKIE  a=1"##, "GET", r##"/"##, &[("Cookie", r##" a=1"##)], r##""##, r##"{"GET":{},"POST":{},"COOKIE":{"a":"1"},"REQUEST":{}}"##),
        (r##"COOKIE a=%41+b"##, "GET", r##"/"##, &[("Cookie", r##"a=%41+b"##)], r##""##, r##"{"GET":{},"POST":{},"COOKIE":{"a":"A+b"},"REQUEST":{}}"##),
        (r##"COOKIE a=1&b=2"##, "GET", r##"/"##, &[("Cookie", r##"a=1&b=2"##)], r##""##, r##"{"GET":{},"POST":{},"COOKIE":{"a":"1&b=2"},"REQUEST":{}}"##),
        (r##"COOKIE novalue"##, "GET", r##"/"##, &[("Cookie", r##"novalue"##)], r##""##, r##"{"GET":{},"POST":{},"COOKIE":{"novalue":""},"REQUEST":{}}"##),
        (r##"COOKIE =x"##, "GET", r##"/"##, &[("Cookie", r##"=x"##)], r##""##, r##"{"GET":{},"POST":{},"COOKIE":{},"REQUEST":{}}"##),
        (r##"COOKIE a=; b=3"##, "GET", r##"/"##, &[("Cookie", r##"a=; b=3"##)], r##""##, r##"{"GET":{},"POST":{},"COOKIE":{"a":"","b":"3"},"REQUEST":{}}"##),
        (r##"COOKIE a b=1; a_b=2"##, "GET", r##"/"##, &[("Cookie", r##"a b=1; a_b=2"##)], r##""##, r##"{"GET":{},"POST":{},"COOKIE":{"a_b":"1"},"REQUEST":{}}"##),
        (r##"COOKIE a_b=2; a b=1"##, "GET", r##"/"##, &[("Cookie", r##"a_b=2; a b=1"##)], r##""##, r##"{"GET":{},"POST":{},"COOKIE":{"a_b":"2"},"REQUEST":{}}"##),
        (r##"COOKIE a[b]=1; a[b]=2"##, "GET", r##"/"##, &[("Cookie", r##"a[b]=1; a[b]=2"##)], r##""##, r##"{"GET":{},"POST":{},"COOKIE":{"a":{"b":"2"}},"REQUEST":{}}"##),
        (r##"COOKIE a[b]=1; a[c]=2"##, "GET", r##"/"##, &[("Cookie", r##"a[b]=1; a[c]=2"##)], r##""##, r##"{"GET":{},"POST":{},"COOKIE":{"a":{"b":"1","c":"2"}},"REQUEST":{}}"##),
        (r##"COOKIE a=b=c"##, "GET", r##"/"##, &[("Cookie", r##"a=b=c"##)], r##""##, r##"{"GET":{},"POST":{},"COOKIE":{"a":"b=c"},"REQUEST":{}}"##),
        (r##"COOKIE a%20b=1"##, "GET", r##"/"##, &[("Cookie", r##"a%20b=1"##)], r##""##, r##"{"GET":{},"POST":{},"COOKIE":{"a%20b":"1"},"REQUEST":{}}"##),
        (r##"COOKIE a+b=1"##, "GET", r##"/"##, &[("Cookie", r##"a+b=1"##)], r##""##, r##"{"GET":{},"POST":{},"COOKIE":{"a+b":"1"},"REQUEST":{}}"##),
        (r##"COOKIE a=%zz"##, "GET", r##"/"##, &[("Cookie", r##"a=%zz"##)], r##""##, r##"{"GET":{},"POST":{},"COOKIE":{"a":"%zz"},"REQUEST":{}}"##),
        (r##"COOKIE a=1; a[b]=2"##, "GET", r##"/"##, &[("Cookie", r##"a=1; a[b]=2"##)], r##""##, r##"{"GET":{},"POST":{},"COOKIE":{"a":{"b":"2"}},"REQUEST":{}}"##),
        (r##"COOKIE a[b]=2; a=1"##, "GET", r##"/"##, &[("Cookie", r##"a[b]=2; a=1"##)], r##""##, r##"{"GET":{},"POST":{},"COOKIE":{"a":{"b":"2"}},"REQUEST":{}}"##),
        (r##"COOKIE a=1; a[]=2; a[]=3"##, "GET", r##"/"##, &[("Cookie", r##"a=1; a[]=2; a[]=3"##)], r##""##, r##"{"GET":{},"POST":{},"COOKIE":{"a":{"0":"2","1":"3"}},"REQUEST":{}}"##),
        (r##"COOKIE a[]=1; a=2; a[]=3"##, "GET", r##"/"##, &[("Cookie", r##"a[]=1; a=2; a[]=3"##)], r##""##, r##"{"GET":{},"POST":{},"COOKIE":{"a":{"0":"1","1":"3"}},"REQUEST":{}}"##),
        (r##"COOKIE a[=1; a[=2"##, "GET", r##"/"##, &[("Cookie", r##"a[=1; a[=2"##)], r##""##, r##"{"GET":{},"POST":{},"COOKIE":{"a_":"1"},"REQUEST":{}}"##),
        (r##"COOKIE a = 1; b =2"##, "GET", r##"/"##, &[("Cookie", r##"a = 1; b =2"##)], r##""##, r##"{"GET":{},"POST":{},"COOKIE":{"a_":" 1","b_":"2"},"REQUEST":{}}"##),
        (r##"COOKIE a=%00b"##, "GET", r##"/"##, &[("Cookie", r##"a=%00b"##)], r##""##, r##"{"GET":{},"POST":{},"COOKIE":{"a":"\u0000b"},"REQUEST":{}}"##),
        (r##"COOKIE %00a=1"##, "GET", r##"/"##, &[("Cookie", r##"%00a=1"##)], r##""##, r##"{"GET":{},"POST":{},"COOKIE":{"%00a":"1"},"REQUEST":{}}"##),
        (r##"COOKIE a=1; a.b=2; a_b=3"##, "GET", r##"/"##, &[("Cookie", r##"a=1; a.b=2; a_b=3"##)], r##""##, r##"{"GET":{},"POST":{},"COOKIE":{"a":"1","a_b":"2"},"REQUEST":{}}"##),
        (r##"COOKIE a; a=2"##, "GET", r##"/"##, &[("Cookie", r##"a; a=2"##)], r##""##, r##"{"GET":{},"POST":{},"COOKIE":{"a":""},"REQUEST":{}}"##),
        (r##"COOKIE a=1,b=2"##, "GET", r##"/"##, &[("Cookie", r##"a=1,b=2"##)], r##""##, r##"{"GET":{},"POST":{},"COOKIE":{"a":"1,b=2"},"REQUEST":{}}"##),
        (r##"COOKIE  a=1;  b=2 ;c=3"##, "GET", r##"/"##, &[("Cookie", r##" a=1;  b=2 ;c=3"##)], r##""##, r##"{"GET":{},"POST":{},"COOKIE":{"a":"1","b":"2 ","c":"3"},"REQUEST":{}}"##),
        (r##"COOKIE __Host-a=1; __Secure-x=2"##, "GET", r##"/"##, &[("Cookie", r##"__Host-a=1; __Secure-x=2"##)], r##""##, r##"{"GET":{},"POST":{},"COOKIE":{"__Host-a":"1","__Secure-x":"2"},"REQUEST":{}}"##),
        (r##"COOKIE a=1;;b=2;"##, "GET", r##"/"##, &[("Cookie", r##"a=1;;b=2;"##)], r##""##, r##"{"GET":{},"POST":{},"COOKIE":{"a":"1","b":"2"},"REQUEST":{}}"##),
        (r##"merge nested"##, "POST", r##"/?a[b]=1&a[c]=2&s=x"##, &[("Content-Type", r##"application/x-www-form-urlencoded"##)], r##"a[b]=3&a[d]=4&s[y]=1"##, r##"{"GET":{"a":{"b":"1","c":"2"},"s":"x"},"POST":{"a":{"b":"3","d":"4"},"s":{"y":"1"}},"COOKIE":{},"REQUEST":{"a":{"b":"3","c":"2","d":"4"},"s":{"y":"1"}}}"##),
        (r##"merge scalar then array"##, "POST", r##"/?a=1"##, &[("Content-Type", r##"application/x-www-form-urlencoded"##)], r##"a[b]=2"##, r##"{"GET":{"a":"1"},"POST":{"a":{"b":"2"}},"COOKIE":{},"REQUEST":{"a":{"b":"2"}}}"##),
        (r##"merge array then scalar"##, "POST", r##"/?a[b]=1"##, &[("Content-Type", r##"application/x-www-form-urlencoded"##)], r##"a=2"##, r##"{"GET":{"a":{"b":"1"}},"POST":{"a":"2"},"COOKIE":{},"REQUEST":{"a":"2"}}"##),
        (r##"merge lists"##, "POST", r##"/?a[]=1&a[]=2"##, &[("Content-Type", r##"application/x-www-form-urlencoded"##)], r##"a[]=3"##, r##"{"GET":{"a":{"0":"1","1":"2"}},"POST":{"a":{"0":"3"}},"COOKIE":{},"REQUEST":{"a":{"0":"3","1":"2"}}}"##),
        (r##"merge deep"##, "POST", r##"/?a[x][y]=1&a[x][z]=2"##, &[("Content-Type", r##"application/x-www-form-urlencoded"##)], r##"a[x][y]=9&a[w]=8"##, r##"{"GET":{"a":{"x":{"y":"1","z":"2"}}},"POST":{"a":{"x":{"y":"9"},"w":"8"}},"COOKIE":{},"REQUEST":{"a":{"x":{"y":"9","z":"2"},"w":"8"}}}"##),
        (r##"merge ints"##, "POST", r##"/?3=a&b=1"##, &[("Content-Type", r##"application/x-www-form-urlencoded"##)], r##"3=b&4=c"##, r##"{"GET":{"3":"a","b":"1"},"POST":{"3":"b","4":"c"},"COOKIE":{},"REQUEST":{"3":"b","b":"1","4":"c"}}"##),
        (r##"request ignores cookies"##, "POST", r##"/?a=g&b=g&c[x]=g"##, &[("Content-Type", r##"application/x-www-form-urlencoded"##), ("Cookie", r##"a=c; d=c; c[y]=c"##)], r##"a=p&e=p&c[z]=p"##, r##"{"GET":{"a":"g","b":"g","c":{"x":"g"}},"POST":{"a":"p","e":"p","c":{"z":"p"}},"COOKIE":{"a":"c","d":"c","c":{"y":"c"}},"REQUEST":{"a":"p","b":"g","c":{"x":"g","z":"p"},"e":"p"}}"##),
    ];
    let mut failures = Vec::new();
    for (label, method, path, headers, body, expected) in cases {
        let got = body_of(&addr, method, path, headers, body);
        if got != *expected {
            failures.push(format!("{label}\n  php:    {expected}\n  elephc: {got}"));
        }
    }
    for (label, fields, expected) in multipart {
        let parts: Vec<String> = fields.iter().map(|(n, v)| upload_part(n, None, None, v)).collect();
        let got = post_multipart(&addr, "/", &parts);
        if got != *expected {
            failures.push(format!("{label}\n  php:    {expected}\n  elephc: {got}"));
        }
    }
    assert!(failures.is_empty(), "{} case(s) differ from php:\n{}", failures.len(), failures.join("\n"));
}

/// Compiles a dump app that prints how many variables each superglobal kept, plus its pid.
fn input_count_app(dir: &Path, flags: &[&str]) -> PathBuf {
    let src = "<?php echo count($_GET), ',', count($_POST), ',', count($_COOKIE), ',', count($_REQUEST), ',', getmypid(), ',', json_encode(array_key_last($_GET)), ',', json_encode(array_key_last($_POST)), ',', json_encode(array_key_last($_COOKIE));";
    compile_web_with_flags(dir, src, "app", flags)
}

/// Builds `n` fields `k0=0&k1=1…` with an optional name wrapper (`a[k%]`).
fn numbered_fields(n: usize, name: &str) -> String {
    (0..n)
        .map(|i| format!("{}=1", name.replace('%', &i.to_string())))
        .collect::<Vec<_>>()
        .join("&")
}

/// Splits the count app's answer into (get, post, cookie, request, pid, last get, last post, last cookie).
fn counts(body: &str) -> Vec<String> {
    body.split(',').map(str::to_string).collect()
}

/// `max_input_vars` bounds each superglobal separately, the way `php -S` 8.5.10 does: 1000
/// fields are read, the 1001st ends the scan, repeated and empty names count, and a request
/// over the limit is still answered by the same worker.
#[test]
fn web_max_input_vars_bounds_every_superglobal_like_php() {
    let dir = make_test_dir("web_input_limit");
    let bin = input_count_app(&dir, &[]);
    let addr = format!("127.0.0.1:{}", free_port());
    let _server = spawn_server(&bin, &addr, "1");
    let urlenc = [("Content-Type", "application/x-www-form-urlencoded")];
    let first_pid = counts(&body_of(&addr, "GET", "/", &[], ""))[4].clone();
    let get = |q: &str| counts(&body_of(&addr, "GET", &format!("/?{q}"), &[], ""));
    // php: 1000 kept, last k999, for 1000, 1001 and 1005 fields alike.
    assert_eq!(get(&numbered_fields(1000, "k%"))[0], "1000");
    let over = get(&numbered_fields(1005, "k%"));
    assert_eq!((over[0].as_str(), over[5].as_str()), ("1000", "\"k999\""));
    // php: 2000 copies of one name read 1000 fields and keep one variable.
    assert_eq!(get(&vec!["a=1"; 2000].join("&"))[0], "1");
    // php: empty names count; 999 of them leave room for z, 1000 do not.
    assert_eq!(get(&format!("{}&z=1", vec!["=x"; 999].join("&")))[0], "1");
    assert_eq!(get(&format!("{}&z=1", vec!["=x"; 1000].join("&")))[0], "0");
    // php: nested names count one field each, and all their leaves land in one array.
    let nested = get(&numbered_fields(1001, "a[k%]"));
    assert_eq!((nested[0].as_str(), nested[3].as_str()), ("1", "1"));
    // Cookies: 1000 kept for 1000, 1001 and 1002 cookies.
    let cookie = |n: usize| {
        let header = (0..n).map(|i| format!("c{i}=1")).collect::<Vec<_>>().join("; ");
        counts(&body_of(&addr, "GET", "/", &[("Cookie", &header)], ""))
    };
    assert_eq!(cookie(1000)[2], "1000");
    assert_eq!(cookie(1002)[2], "1000");
    assert_eq!(cookie(1002)[7], "\"c999\"");
    // Multipart text fields: 1000 kept for 1001 and 1020 fields.
    let multipart = |n: usize| {
        let parts: Vec<String> = (0..n).map(|i| upload_part(&format!("f{i}"), None, None, "v")).collect();
        counts(&post_multipart(&addr, "/", &parts))
    };
    assert_eq!(multipart(1000)[1], "1000");
    assert_eq!(multipart(1001)[1], "1000");
    assert_eq!(multipart(1100)[1], "1000");
    // A urlencoded body keeps at least the first 1000 (php keeps 1001, one more: documented).
    let post = counts(&body_of(&addr, "POST", "/", &urlenc, &numbered_fields(5000, "k%")));
    assert!(post[1] == "1000" || post[1] == "1001", "post kept {}", post[1]);
    assert_eq!(post[4], first_pid, "the worker must survive an oversized request");
}

/// `max_input_nesting_level` is 64 bracket pairs: 64 are kept, 65 drop the variable (and an
/// earlier value of the same name from the same source) in `$_GET`, `$_POST`, `$_COOKIE` and
/// multipart fields, like `php -S` 8.5.10.
#[test]
fn web_max_input_nesting_level_drops_deep_names_like_php() {
    let dir = make_test_dir("web_input_nesting");
    let src = "<?php function depth($v) { return is_array($v) ? 1 + depth(reset($v)) : 0; } foreach (['GET' => $_GET, 'POST' => $_POST, 'COOKIE' => $_COOKIE] as $k => $a) { echo $k, ':', json_encode(array_keys($a)), ':', isset($a['a']) ? depth($a['a']) : '-', ' '; }";
    let bin = compile_web(&dir, src, "app");
    let addr = format!("127.0.0.1:{}", free_port());
    let _server = spawn_server(&bin, &addr, "1");
    let urlenc = [("Content-Type", "application/x-www-form-urlencoded")];
    let name = |pairs: usize| format!("a{}", "[x]".repeat(pairs));
    let get = |q: String| body_of(&addr, "GET", &format!("/?{q}"), &[], "");
    // 64 pairs: kept, 65 levels deep in all (the root array plus 64).
    assert_eq!(get(format!("{}=1", name(64))), "GET:[\"a\"]:64 POST:[]:- COOKIE:[]:- ");
    assert_eq!(get(format!("{}=1", name(65))), "GET:[]:- POST:[]:- COOKIE:[]:- ");
    // 65 pairs also removes the value the same source stored under that root before.
    assert_eq!(get(format!("a=0&b=2&{}=1", name(65))), "GET:[\"b\"]:- POST:[]:- COOKIE:[]:- ");
    assert_eq!(get(format!("a{}=1", "[]".repeat(65))), "GET:[]:- POST:[]:- COOKIE:[]:- ");
    assert_eq!(get(format!("a{}=1", "[]".repeat(64))), "GET:[\"a\"]:64 POST:[]:- COOKIE:[]:- ");
    let post = |n: usize| body_of(&addr, "POST", "/", &urlenc, &format!("{}=1", name(n)));
    assert_eq!(post(64), "GET:[]:- POST:[\"a\"]:64 COOKIE:[]:- ");
    assert_eq!(post(65), "GET:[]:- POST:[]:- COOKIE:[]:- ");
    let cookie = |n: usize| body_of(&addr, "GET", "/", &[("Cookie", &format!("{}=1", name(n)))], "");
    assert_eq!(cookie(64), "GET:[]:- POST:[]:- COOKIE:[\"a\"]:64 ");
    assert_eq!(cookie(65), "GET:[]:- POST:[]:- COOKIE:[]:- ");
    let multipart = |n: usize| post_multipart(&addr, "/", &[upload_part(&name(n), None, None, "1")]);
    assert_eq!(multipart(64), "GET:[]:- POST:[\"a\"]:64 COOKIE:[]:- ");
    assert_eq!(multipart(65), "GET:[]:- POST:[]:- COOKIE:[]:- ");
}

/// The parsing cost is linear and the answers stay right on the shapes that make a naive
/// parser quadratic: 1000 keys nested 64 deep, 1000 keys collapsing into one array, one 8 MiB
/// value, and a 700,000-key body that used to exhaust the heap and kill the worker. The same
/// worker (same pid) answers every request.
#[test]
fn web_hostile_input_shapes_are_cheap_and_leave_the_worker_alive() {
    let dir = make_test_dir("web_input_hostile");
    let src = "<?php function leaves($v) { $n = 0; foreach ($v as $x) { $n += is_array($x) ? leaves($x) : 1; } return $n; } echo count($_POST), ',', leaves($_POST), ',', getmypid(), ',', isset($_POST['v']) ? strlen($_POST['v']) : 0;";
    let bin = compile_web(&dir, src, "app");
    let addr = format!("127.0.0.1:{}", free_port());
    let _server = spawn_server(&bin, &addr, "1");
    let urlenc = [("Content-Type", "application/x-www-form-urlencoded")];
    let post = |body: &str| counts(&body_of(&addr, "POST", "/", &urlenc, body));
    let deep: String = (0..1000).map(|i| format!("k{i}{}={i}", "[x]".repeat(64))).collect::<Vec<_>>().join("&");
    let deep = post(&deep);
    assert_eq!((deep[0].as_str(), deep[1].as_str()), ("1000", "1000"));
    let pid = deep[2].clone();
    let collide = post(&numbered_fields(1000, "a[k%]"));
    assert_eq!((collide[0].as_str(), collide[1].as_str(), collide[2].as_str()), ("1", "1000", pid.as_str()));
    let append = post(&vec!["a[]=1"; 1000].join("&"));
    assert_eq!((append[0].as_str(), append[1].as_str()), ("1", "1000"));
    let big = post(&format!("v={}", "a".repeat(8 * 1024 * 1024 - 64)));
    assert_eq!((big[0].as_str(), big[3].as_str()), ("1", "8388544"));
    let huge = post(&numbered_fields(700_000, "k%"));
    assert_eq!((huge[0].as_str(), huge[1].as_str(), huge[2].as_str()), ("1000", "1000", pid.as_str()));
}

/// Nothing a request put in `$_GET`, `$_POST`, `$_COOKIE` or `$_REQUEST` is visible to the
/// next request served by the same worker, nested arrays and list counters included.
#[test]
fn web_request_input_does_not_leak_into_the_next_request() {
    let dir = make_test_dir("web_input_isolation");
    let bin = compile_web(&dir, INPUT_DUMP_SRC, "app");
    let addr = format!("127.0.0.1:{}", free_port());
    let _server = spawn_server(&bin, &addr, "1");
    let urlenc = [("Content-Type", "application/x-www-form-urlencoded"), ("Cookie", "k[n]=c; plain=1")];
    let first = body_of(&addr, "POST", "/?g[a][b]=1&l[]=1&l[]=2", &urlenc, "p[x][y]=2&l[]=3");
    assert!(first.contains(r#""g":{"a":{"b":"1"}}"#) && first.contains(r#""k":{"n":"c"}"#), "{first}");
    let empty = r#"{"GET":{},"POST":{},"COOKIE":{},"REQUEST":{}}"#;
    assert_eq!(body_of(&addr, "GET", "/", &[], ""), empty);
    // A list counter does not continue from the earlier request, and a name seen before is new.
    let second = body_of(&addr, "GET", "/?l[]=9&g[c]=2", &[], "");
    assert_eq!(
        second,
        r#"{"GET":{"l":{"0":"9"},"g":{"c":"2"}},"POST":{},"COOKIE":{},"REQUEST":{"l":{"0":"9"},"g":{"c":"2"}}}"#
    );
    assert_eq!(body_of(&addr, "POST", "/", &urlenc[..1], ""), empty);
}

/// The limits follow the build's ini: `--ini max_input_vars=5` bounds every source at 5 and
/// logs php's startup warning once per source, `--ini max_input_nesting_level=2` keeps two
/// bracket pairs, and `5K`-style quantities read like php.
#[test]
fn web_input_limits_follow_the_build_ini() {
    let dir = make_test_dir("web_input_ini");
    let bin = input_count_app(&dir, &["--ini", "max_input_vars=5", "--ini", "max_input_nesting_level=2"]);
    let addr = format!("127.0.0.1:{}", free_port());
    let stderr_path = dir.join("server.stderr");
    let stderr = fs::File::create(&stderr_path).expect("create stderr capture");
    let mut server = Command::new(&bin)
        .args(["--listen", &addr, "--workers", "1"])
        .stderr(Stdio::from(stderr))
        .spawn_group()
        .expect("spawn server");
    wait_until_ready(&addr);
    let urlenc = [("Content-Type", "application/x-www-form-urlencoded"), ("Cookie", "c0=1; c1=1; c2=1; c3=1; c4=1; c5=1; c6=1")];
    let answer = counts(&body_of(&addr, "POST", "/?k0=1&k1=1&k2=1&k3=1&k4=1&k5=1&k6=1", &urlenc, "p0=1&p1=1&p2=1&p3=1&p4=1&p5=1&p6=1"));
    assert_eq!(&answer[..3], ["5", "5", "5"], "{answer:?}");
    let nested = body_of(&addr, "GET", "/?a[x][y]=1&b[x][y][z]=1", &[], "");
    assert_eq!(counts(&nested)[0], "1", "the 3-deep name is dropped, the 2-deep one kept");
    let pid = server.id();
    let _ = Command::new("kill").args(["-TERM", &pid.to_string()]).status();
    let _ = server.wait();
    let log = fs::read_to_string(&stderr_path).expect("read stderr");
    let warning = "PHP Warning:  PHP Request Startup: Input variables exceeded 5. To increase the limit change max_input_vars in php.ini. in Unknown on line 0";
    assert_eq!(log.matches(warning).count(), 3, "one warning per source: {log:?}");
}

/// A class the build without the interpreter compiles only because it is a project class (nothing but
/// `Compiler::class` names it, and no include reaches its file) is not declared in a `--web`
/// request: `class_exists(..., false)` answers false, with no warning, as `php -n` does. The
/// literal `new App\Compiler` that follows (a real reference, spliced ahead of the request
/// handler) raises the cell at its first use, not before, so the answer turns true afterwards.
#[test]
fn web_root_only_class_is_not_declared_until_its_file_is_included() {
    let dir = make_test_dir("web_root_only_class");
    fs::write(dir.join("composer.json"), r#"{"autoload":{"psr-4":{"App\\":"src/"}}}"#).unwrap();
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(
        dir.join("src/Compiler.php"),
        "<?php\nnamespace App;\nclass Compiler { public static function compile(Route $r): string { return 'compiled ' . $r->path; } }\n",
    )
    .unwrap();
    fs::write(
        dir.join("src/Route.php"),
        "<?php\nnamespace App;\nclass Route {\n    private array $options;\n    public function __construct(public string $path, array $options = []) { $this->options = array_merge(['compiler_class' => Compiler::class], $options); }\n    public function compile(): string { $class = $this->options['compiler_class']; return $class::compile($this); }\n}\n",
    )
    .unwrap();
    let source = "<?php\nspl_autoload_register(function (string $c): void { $f = __DIR__ . '/src/' . substr($c, 4) . '.php'; if (is_file($f)) { require $f; } });\nvar_dump(class_exists('App\\\\Compiler', false));\necho (new App\\Route('/blog'))->compile(), \"\\n\";\necho get_class(new App\\Compiler), \"\\n\";\nvar_dump(class_exists('App\\\\Compiler', false));\n";
    let php = dir.join("app.php");
    fs::write(&php, source).unwrap();
    let mut cmd = Command::new(elephc_bin());
    cmd.arg("build");
    cmd.env("XDG_CACHE_HOME", dir.join("cache-root"));
    cmd.env("ELEPHC_RUNTIME_CACHE_DIR", crate::shared_runtime_cache_dir());
    cmd.env("ELEPHC_NEVER_LINK_INTERPRETER", "1");
    cmd.current_dir(&dir);
    cmd.arg("--web").arg(&php);
    let output = crate::output_with_requested_eval(&mut cmd).expect("failed to spawn elephc");
    assert!(output.status.success(), "elephc build --web failed:\n{}", String::from_utf8_lossy(&output.stderr));
    let bin = dir.join("app");
    let addr = format!("127.0.0.1:{}", free_port());
    let _server = spawn_server(&bin, &addr, "1");
    let response = http_get(&addr, "/");
    assert_eq!(raw_response_body(&response), "bool(false)\ncompiled /blog\nApp\\Compiler\nbool(true)\n", "{response}");
}

/// Binds a class whose parent class, interface chain and trait are separate autoloaded files:
/// loading the subclass through the autoloader makes its whole inheritance chain visible to
/// `class_exists`/`interface_exists`/`trait_exists` with `autoload=false`, as php's binding of
/// the declaration does. Before the closure was raised with the subclass's activation cell,
/// only the subclass answered true.
#[test]
fn web_autoloading_subclass_activates_parent_interface_and_trait() {
    let dir = make_test_dir("web_subclass_activation_closure");
    fs::write(dir.join("composer.json"), r#"{"autoload":{"psr-4":{"App\\":"src/"}}}"#).unwrap();
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(dir.join("src/MarkerInterface.php"), "<?php\nnamespace App;\ninterface MarkerInterface {}\n").unwrap();
    fs::write(dir.join("src/DerivedMarker.php"), "<?php\nnamespace App;\ninterface DerivedMarker extends MarkerInterface {}\n").unwrap();
    fs::write(dir.join("src/UsesTrait.php"), "<?php\nnamespace App;\ntrait UsesTrait {}\n").unwrap();
    fs::write(dir.join("src/ParentClass.php"), "<?php\nnamespace App;\nclass ParentClass {}\n").unwrap();
    fs::write(
        dir.join("src/ChildClass.php"),
        "<?php\nnamespace App;\nclass ChildClass extends ParentClass implements DerivedMarker { use UsesTrait; }\n",
    ).unwrap();
    let source = "<?php\n\
        spl_autoload_register(function (string $c): void { $f = __DIR__ . '/src/' . substr($c, 4) . '.php'; if (is_file($f)) { require $f; } });\n\
        echo (int) class_exists('App\\\\ParentClass', false), ':', (int) interface_exists('App\\\\MarkerInterface', false), ':', (int) trait_exists('App\\\\UsesTrait', false), \"\\n\";\n\
        $child = new App\\ChildClass();\n\
        echo (int) class_exists('App\\\\ChildClass', false), ':', (int) class_exists('App\\\\ParentClass', false), ':', (int) interface_exists('App\\\\DerivedMarker', false), ':', (int) interface_exists('App\\\\MarkerInterface', false), ':', (int) trait_exists('App\\\\UsesTrait', false), \"\\n\";\n";
    let php = dir.join("app.php");
    fs::write(&php, source).unwrap();
    let mut cmd = Command::new(elephc_bin());
    cmd.arg("build");
    cmd.env("XDG_CACHE_HOME", dir.join("cache-root"));
    cmd.env("ELEPHC_RUNTIME_CACHE_DIR", crate::shared_runtime_cache_dir());
    cmd.env("ELEPHC_NEVER_LINK_INTERPRETER", "1");
    cmd.current_dir(&dir);
    cmd.arg("--web").arg(&php);
    let output = crate::output_with_requested_eval(&mut cmd).expect("failed to spawn elephc");
    assert!(output.status.success(), "elephc build --web failed:\n{}", String::from_utf8_lossy(&output.stderr));
    let bin = dir.join("app");
    let addr = format!("127.0.0.1:{}", free_port());
    let _server = spawn_server(&bin, &addr, "1");
    let response = http_get(&addr, "/");
    assert_eq!(raw_response_body(&response), "0:0:0\n1:1:1:1:1\n", "{response}");
}
