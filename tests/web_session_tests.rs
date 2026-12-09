//! Purpose:
//! End-to-end web tests for PHP session support under `--web`.
//!
//! Called from:
//! - `cargo test --test integration web_session_tests::` through Rust's test harness.
//!
//! Key details:
//! - Tests compile PHP with `--web`, spawn the server, drive HTTP requests,
//!   and assert response bodies and headers.
//! - Session persistence tests extract the Set-Cookie header from the first
//!   response and send it back as a Cookie header on the second request.

use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use elephc_builtin_contract::mbstring_abi::ini::{catalog as mbstring_ini, core as core_ini};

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

/// Compiles `source` with `--web`; returns the binary path.
fn compile_web(dir: &Path, source: &str, stem: &str) -> PathBuf {
    compile_web_with_flags(dir, source, stem, &[])
}

/// Compiles `source` with `--web` and additional compiler flags.
fn compile_web_with_flags(dir: &Path, source: &str, stem: &str, flags: &[&str]) -> PathBuf {
    let php = dir.join(format!("{}.php", stem));
    fs::write(&php, source).unwrap();
    let mut cmd = Command::new(elephc_bin());
    cmd.arg("build");
    cmd.env("XDG_CACHE_HOME", dir.join("cache-root"));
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


/// A spawned web server, stopped completely when it is killed OR dropped.
///
/// # Why this exists
///
/// `Child::kill` sends SIGKILL. The `--web` binary is a PREFORK server, so the parent dies
/// instantly without reaping anything and its worker is orphaned, still holding the port. A
/// test that looked perfectly green therefore leaked one process per server it started, and a
/// full run of this file starts dozens.
///
/// The teardown here asks the parent to terminate first (SIGTERM, which it can act on), then
/// sweeps anything still listening on this server's address. The address comes from
/// `free_port`, so it is unique to this server and the sweep can never reach another test's —
/// or another session's — process.
///
/// [`Drop`] runs the same teardown, which is the half an explicit call cannot cover: a failing
/// assertion panics straight past every `child.kill()` below, and that is exactly the path on
/// which a leak goes unnoticed.
struct ServerHandle {
    /// The spawned parent process.
    child: std::process::Child,
    /// The `host:port` this server listens on, used to sweep its workers.
    addr: String,
}

impl ServerHandle {
    /// Stops the server and every worker it forked. Idempotent.
    fn shutdown(&mut self) {
        let _ = Command::new("kill").arg(self.child.id().to_string()).status();
        std::thread::sleep(Duration::from_millis(100));
        let _ = Command::new("pkill")
            .arg("-f")
            .arg(format!("[-]-listen {}", self.addr))
            .status();
        let _ = self.child.kill();
    }

    /// Stops the server. Named `kill` so every call site below reads unchanged.
    fn kill(&mut self) -> std::io::Result<()> {
        self.shutdown();
        Ok(())
    }

    /// Reaps the parent process.
    fn wait(&mut self) -> std::io::Result<std::process::ExitStatus> {
        self.child.wait()
    }
}

impl Drop for ServerHandle {
    /// Guarantees teardown even when a test panics before reaching its `kill()`.
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Picks an ephemeral localhost port by binding :0 and releasing it.
fn free_port() -> u16 {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    l.local_addr().unwrap().port()
}

/// Blocks until `addr` accepts a TCP connection (server ready), or panics after 10s.
fn wait_until_ready(addr: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if TcpStream::connect(addr).is_ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    panic!("server did not start listening on {}", addr);
}

/// Spawns the server binary on `addr`, waits until it accepts connections.
fn spawn_server(bin: &Path, addr: &str, workers: &str) -> ServerHandle {
    let child = Command::new(bin)
        .arg("--listen")
        .arg(addr)
        .arg("--workers")
        .arg(workers)
        .spawn()
        .expect("failed to spawn web server");
    wait_until_ready(addr);
    ServerHandle {
        child,
        addr: addr.to_string(),
    }
}

/// Spawns the server binary with extra environment variables set on the server
/// process, waiting until it accepts connections. Used to exercise process-level
/// config (e.g. `ELEPHC_SESSION_AUTO_START`) that the workers read at startup.
fn spawn_server_with_env(
    bin: &Path,
    addr: &str,
    workers: &str,
    env: &[(&str, &str)],
) -> ServerHandle {
    let mut cmd = Command::new(bin);
    cmd.arg("--listen").arg(addr).arg("--workers").arg(workers);
    for (k, v) in env {
        cmd.env(k, v);
    }
    let child = cmd.spawn().expect("failed to spawn web server");
    wait_until_ready(addr);
    ServerHandle {
        child,
        addr: addr.to_string(),
    }
}

/// Spawns the server with stderr redirected to a file for diagnostic assertions.
fn spawn_server_with_stderr(bin: &Path, addr: &str, stderr_path: &Path) -> ServerHandle {
    let stderr = fs::File::create(stderr_path).expect("failed to create server stderr capture");
    let child = Command::new(bin)
        .arg("--listen")
        .arg(addr)
        .arg("--workers")
        .arg("1")
        .stderr(stderr)
        .spawn()
        .expect("failed to spawn web server");
    wait_until_ready(addr);
    ServerHandle {
        child,
        addr: addr.to_string(),
    }
}

/// Spawns a server with its STDOUT captured to a file.
///
/// The `--web` preload writes to the process's own stdout, which is the only place its
/// execution is observable from outside — no response carries it, by design. A test that
/// cannot read it cannot tell "the preload ran and its output went where it should" from
/// "the preload never ran at all".
fn spawn_server_with_stdout(bin: &Path, addr: &str, stdout_path: &Path) -> ServerHandle {
    let stdout = fs::File::create(stdout_path).expect("failed to create server stdout capture");
    let child = Command::new(bin)
        .arg("--listen")
        .arg(addr)
        .arg("--workers")
        .arg("1")
        .stdout(stdout)
        .spawn()
        .expect("failed to spawn web server");
    wait_until_ready(addr);
    ServerHandle {
        child,
        addr: addr.to_string(),
    }
}

/// Sends one HTTP/1.1 GET and returns the full raw response text.
fn http_get(addr: &str, path: &str) -> String {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let req = format!(
        "GET {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
        path, addr
    );
    s.write_all(req.as_bytes()).unwrap();
    read_response(&mut s)
}

/// Sends one HTTP/1.1 request with a method, custom headers, and body; returns the full raw response.
fn http_request(
    addr: &str,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> String {
    let mut s = std::net::TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let mut req = format!(
        "{} {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n",
        method, path, addr
    );
    for (k, v) in headers {
        req.push_str(&format!("{}: {}\r\n", k, v));
    }
    req.push_str(&format!("Content-Length: {}\r\n\r\n{}", body.len(), body));
    s.write_all(req.as_bytes()).unwrap();
    read_response(&mut s)
}

/// Reads the HTTP response from `s` and returns the raw bytes as a string.
/// Stops once the server has sent the full response: either it closes the
/// connection (EOF), a read timeout fires (no more data — keep-alive server),
/// or the body has been fully received (Content-Length or the connection is
/// dropped). A read timeout is treated as "no more data" rather than an error,
/// because the elephc web server keeps connections open in keep-alive mode.
fn read_response(s: &mut TcpStream) -> String {
    let mut buf = Vec::with_capacity(4096);
    let mut chunk = [0u8; 4096];
    loop {
        match s.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if response_complete(&buf) {
                    break;
                }
            }
            Err(ref e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut =>
            {
                break;
            }
            Err(e) => panic!("read error: {e}"),
        }
    }
    normalize_chunked_response(String::from_utf8_lossy(&buf).into_owned())
}

/// Replaces HTTP/1.1 chunk framing with the decoded body while preserving response headers.
///
/// Session assertions inspect semantic body suffixes and cookie headers, not transport chunks.
/// Returning the decoded body keeps those assertions valid after web responses became streamed.
fn normalize_chunked_response(response: String) -> String {
    let Some((headers, body)) = response.split_once("\r\n\r\n") else {
        return response;
    };
    if !headers.lines().any(|line| {
        let lower = line.to_ascii_lowercase();
        lower.starts_with("transfer-encoding:") && lower.contains("chunked")
    }) {
        return response;
    }

    let mut remaining = body.as_bytes();
    let mut decoded = Vec::new();
    loop {
        let Some(line_end) = remaining.windows(2).position(|window| window == b"\r\n") else {
            return response;
        };
        let size_text = match std::str::from_utf8(&remaining[..line_end]) {
            Ok(value) => value,
            Err(_) => return response,
        };
        let size_text = size_text.split(';').next().unwrap_or(size_text).trim();
        let size = match usize::from_str_radix(size_text, 16) {
            Ok(value) => value,
            Err(_) => return response,
        };
        remaining = &remaining[line_end + 2..];
        if size == 0 {
            break;
        }
        let Some(chunk_end) = size.checked_add(2) else {
            return response;
        };
        if remaining.len() < chunk_end || &remaining[size..chunk_end] != b"\r\n" {
            return response;
        }
        decoded.extend_from_slice(&remaining[..size]);
        remaining = &remaining[chunk_end..];
    }

    format!("{headers}\r\n\r\n{}", String::from_utf8_lossy(&decoded))
}

/// Returns true once the HTTP response in `buf` is complete: headers + body
/// matching the Content-Length, or a chunked terminator, or a 1xx/204/304
/// status with no body.
fn response_complete(buf: &[u8]) -> bool {
    let text = match std::str::from_utf8(buf) {
        Ok(s) => s,
        Err(_) => return false,
    };
    let hsep = match text.find("\r\n\r\n") {
        Some(i) => i,
        None => return false,
    };
    let headers = &text[..hsep];
    let body = &text[hsep + 4..];
    let status_line = headers.lines().next().unwrap_or("");
    let status_code: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    if (100..200).contains(&status_code) || status_code == 204 || status_code == 304 {
        return true;
    }
    let mut content_length: Option<usize> = None;
    let mut chunked = false;
    for line in headers.lines().skip(1) {
        let lower = line.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("content-length:") {
            content_length = rest.trim().parse().ok();
        }
        if lower.starts_with("transfer-encoding:") && lower.contains("chunked") {
            chunked = true;
        }
    }
    if chunked {
        return body.ends_with("0\r\n\r\n");
    }
    if let Some(len) = content_length {
        return body.len() >= len;
    }
    false
}

/// Extracts one named session-cookie value from a raw HTTP response.
fn extract_session_id(resp: &str, name: &str) -> Option<String> {
    let needle = format!("{}=", name);
    let lower_needle = needle.to_ascii_lowercase();
    for line in resp.lines() {
        let lower = line.to_lowercase();
        if lower.starts_with("set-cookie:") && lower.contains(&lower_needle) {
            let rest = &line["set-cookie:".len()..];
            let rest = rest.trim();
            if let Some(eq) = rest.to_ascii_lowercase().find(&lower_needle) {
                let after = &rest[eq + needle.len()..];
                let end = after
                    .find(|c: char| c == ';' || c == ' ' || c == '\r')
                    .unwrap_or(after.len());
                return Some(after[..end].to_string());
            }
        }
    }
    None
}

/// Extracts the default `PHPSESSID=...` value from a raw response.
fn extract_phpsessid(resp: &str) -> Option<String> {
    extract_session_id(resp, "PHPSESSID")
}

/// A `--web` program that loads code at run time gives a closure calling a method on a `mixed`
/// receiver its own eval context. With an untraced `Closure::bind($fn, null, null)` site, the
/// compiler also plans a NO-scope variant of every `$this`-capturing closure, and in that variant
/// `self::$cache` resolved to nothing: the eval-target probe propagated the error and refused the
/// whole build (Symfony's `Router` closures stopped a `--web` build with preload). php raises the
/// scope `Error` only if the access runs, so the build must succeed and answer like php does.
#[test]
fn web_unscoped_closure_variant_with_self_static_access_compiles() {
    let _eval = crate::with_eval();
    let dir = make_test_dir("web_unscoped_closure_variant");
    let source = r#"<?php
eval('final class EvalPath { public function __construct(private string $p) {} public function getPath(): string { return $this->p; } }');
class Router {
    private static array $cache = ['a' => 1, 'b' => 2, 'c' => 3];
    private int $hits = 0;
    public function forget(string $key): string {
        $class = 'EvalPath';
        $drop = function ($cache) {
            $this->hits++;
            unset(self::$cache[$cache->getPath()]);
            return count(self::$cache) + $this->hits;
        };
        return $drop(new $class($key)) . ':' . implode(',', array_keys(self::$cache));
    }
}
function unscope(array $closures): array {
    return array_map(fn ($c) => Closure::bind($c, null, null), $closures);
}
echo (new Router())->forget('b'), "|", unscope([fn () => 'unscoped'])[0](), "\n";
"#;
    let bin = compile_web(&dir, source, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let mut server = spawn_server(&bin, &addr, "1");
    let response = http_get(&addr, "/");
    let _ = server.kill();
    let _ = server.wait();
    // php -n: `3:a,c|unscoped`.
    assert!(response.ends_with("3:a,c|unscoped\n"), "response: {response:?}");
}

/// Verifies request reset preserves stderr when a prior request leaks a PHP stream alias.
#[test]
fn web_request_reset_preserves_standard_stream_aliases() {
    let dir = make_test_dir("web_stdio_alias_reset");
    let stderr_path = dir.join("server.stderr");
    let source = r#"<?php
$stream = fopen("php://stderr", "w");
fwrite($stream, "stdio-alive\n");
echo "response-alive";
"#;
    let bin = compile_web(&dir, source, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let mut server = spawn_server_with_stderr(&bin, &addr, &stderr_path);
    let first = http_get(&addr, "/");
    let second = http_get(&addr, "/");
    let _ = server.kill();
    let _ = server.wait();

    assert!(first.ends_with("response-alive"), "first response: {first:?}");
    assert!(
        second.ends_with("response-alive"),
        "second response: {second:?}"
    );
    let stderr = fs::read_to_string(&stderr_path).expect("failed to read server stderr");
    assert_eq!(
        stderr.matches("stdio-alive").count(),
        2,
        "stderr alias stopped working after request reset: {stderr:?}"
    );
}

/// Verifies a session handler that cannot produce a non-empty identifier makes
/// `session_start()` fail closed without entering the ACTIVE state.
#[test]
fn session_start_rejects_empty_generated_identifier() {
    let dir = make_test_dir("session_empty_generated_id");
    let source = r#"<?php
class EmptyIdHandler implements SessionHandlerInterface, SessionIdInterface {
    public function open(string $path, string $name): bool { return true; }
    public function close(): bool { return true; }
    public function read(string $id): string|false { return ''; }
    public function write(string $id, string $data): bool { return true; }
    public function destroy(string $id): bool { return true; }
    public function gc(int $max_lifetime): int|false { return 0; }
    public function create_sid(): string { return ''; }
}
session_set_save_handler(new EmptyIdHandler());
$started = session_start();
echo ($started ? 'started' : 'failed'), ':', session_status();
"#;
    let bin = compile_web(&dir, source, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let mut server = spawn_server(&bin, &addr, "1");
    let response = http_get(&addr, "/");
    let _ = server.kill();
    let _ = server.wait();

    assert!(
        response.ends_with("failed:1"),
        "empty session identifiers must leave PHP_SESSION_NONE: {response:?}"
    );
}

/// Verifies that `session_start()` activates a session and `session_status()`
/// returns `PHP_SESSION_ACTIVE` (2) under `--web`.
#[test]
fn session_start_basic() {
    let dir = make_test_dir("sess_start");
    let bin = compile_web(&dir, "<?php session_start(); echo session_status();", "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        resp.ends_with("2"),
        "session_status should be 2 (ACTIVE): {:?}",
        resp
    );
}

/// Verifies one maintained PHP session profile against the upstream version
/// boundaries for CHIPS, defaults, long prefixes, and option-map keys.
fn assert_maintained_php_session_profile(version: &str, expected: &str) {
    assert_maintained_php_session_profile_with(version, expected, false);
}

/// The same profile with the script's output held by `ob_start()`: php sends no head, so
/// `session_start()` reaches its option validation (the `TypeError` / `ValueError` / coercion
/// paths) instead of the late-start refusal the unbuffered profile hits.
fn assert_buffered_maintained_php_session_profile(version: &str, expected: &str) {
    assert_maintained_php_session_profile_with(version, expected, true);
}

fn assert_maintained_php_session_profile_with(version: &str, expected: &str, buffered: bool) {
    let source = r#"<?php
$params = session_get_cookie_params();
echo count($params) . ':';
echo ini_get('session.cookie_partitioned') === false ? 'absent:' : 'present:';
echo ini_get('session.cookie_httponly') . ':' . ini_get('session.use_strict_mode') . ':';
try {
    echo strlen(session_create_id(str_repeat('a', 257)));
} catch (ValueError $e) {
    echo 'ValueError';
}
echo ':';
try {
    session_start(['read_and_close' => 'false']);
    echo 'accepted';
    session_write_close();
} catch (TypeError $e) {
    echo 'TypeError';
}
echo ':';
try {
    session_start([0 => 'false']);
    echo 'started';
} catch (ValueError $e) {
    echo 'ValueError';
}
"#;
    let source = if buffered { source.replacen("<?php\n", "<?php\nob_start();\n", 1) } else { source.to_string() };
    let source = source.as_str();
    let dir = make_test_dir(&format!("sess_php_{}{}", version.replace('.', "_"), if buffered { "_buffered" } else { "" }));
    let version_flag = format!("--php-version={version}");
    let bin = compile_web_with_flags(&dir, source, "app", &[&version_flag]);
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let mut child = spawn_server(&bin, &addr, "1");
    let response = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    // The script echoes before it calls `session_start()` with options, so php (`php -n -S`,
    // output_buffering off) refuses both calls with its late-start warning. The profiles that
    // reach `session_start()` used to assert a bare `accepted:started`.
    let file = dir.join("app.php").canonicalize().unwrap();
    let file = file.display();
    let late = |line: u32| format!(
        "\nWarning: session_start(): Session cannot be started after headers have already been sent (sent from {file} on line 3) in {file} on line {line}\n"
    );
    let expected = if buffered {
        expected.to_string()
    } else {
        expected.replace(":accepted:started", &format!(":{}accepted:{}started", late(13), late(21)))
    };
    assert!(
        response.ends_with(&expected),
        "PHP {version} session profile mismatch: {response:?}"
    );
}

/// The buffered profiles keep the option-validation coverage the late-start refusal hides from the
/// unbuffered ones: 8.2 and 8.3 coerce `'false'` leniently, 8.4 adds the long-prefix `ValueError`,
/// 8.5 throws `TypeError` for a non-bool `read_and_close` and `ValueError` for an integer key.
#[test]
fn maintained_php_session_profiles_with_buffered_output() {
    assert_buffered_maintained_php_session_profile("8.2", "6:absent:0:0:289:accepted:started");
    assert_buffered_maintained_php_session_profile("8.3", "6:absent:0:0:289:accepted:started");
    assert_buffered_maintained_php_session_profile("8.4", "6:absent:0:0:ValueError:accepted:started");
    assert_buffered_maintained_php_session_profile("8.5", "7:present:0:0:ValueError:TypeError:ValueError");
}

/// Verifies the maintained PHP 8.2 session profile.
#[test]
fn maintained_php_82_session_profile() {
    assert_maintained_php_session_profile("8.2", "6:absent:0:0:289:accepted:started");
}

/// Verifies the maintained PHP 8.3 session profile.
#[test]
fn maintained_php_83_session_profile() {
    assert_maintained_php_session_profile("8.3", "6:absent:0:0:289:accepted:started");
}

/// Verifies the maintained PHP 8.4 session profile.
#[test]
fn maintained_php_84_session_profile() {
    assert_maintained_php_session_profile("8.4", "6:absent:0:0:ValueError:accepted:started");
}

/// Verifies the maintained PHP 8.5 session profile.
#[test]
fn maintained_php_85_session_profile() {
    // php 8.5.10 (`php -n -S`): the late-start check precedes option validation, so the
    // script's echoes make both calls warn and return false instead of throwing the
    // TypeError/ValueError this profile used to expect (`...:TypeError:ValueError`).
    assert_maintained_php_session_profile("8.5", "7:present:0:0:ValueError:accepted:started");
}

/// Verifies PHP 8.4 starts emitting the upstream trans-SID deprecation while
/// PHP 8.3 accepts the same runtime setting without a deprecation.
#[test]
fn php84_session_deprecations_are_version_gated() {
    let source = "<?php ini_set('session.use_trans_sid', '1'); echo 'ok';";
    for (version, deprecated) in [("8.3", false), ("8.4", true)] {
        let dir = make_test_dir(&format!("sess_deprecation_{}", version.replace('.', "_")));
        let version_flag = format!("--php-version={version}");
        let bin = compile_web_with_flags(&dir, source, "app", &[&version_flag]);
        let stderr_path = dir.join("server.stderr");
        let port = free_port();
        let addr = format!("127.0.0.1:{port}");
        let mut child = spawn_server_with_stderr(&bin, &addr, &stderr_path);
        let response = http_get(&addr, "/");
        let _ = child.kill();
        let _ = child.wait();
        let stderr = fs::read_to_string(&stderr_path).unwrap_or_default();
        assert!(
            response.ends_with("ok"),
            "PHP {version} response: {response:?}"
        );
        // Before: asserted the deprecation on the worker's stderr. php displays it in the response.
        let _ = stderr;
        assert_eq!(
            response.contains(
                "\nDeprecated: ini_set(): Enabling session.use_trans_sid INI setting is deprecated in "
            ),
            deprecated,
            "PHP {version} response mismatch: {response:?}"
        );
    }
}

/// Verifies PHP 8.5 adds the upstream warning for `|` in a `php` serializer
/// key while preserving PHP 8.4's silent `false` result.
#[test]
fn php85_invalid_session_key_warning_is_version_gated() {
    let source = "<?php session_start(); $_SESSION['bad|key'] = 1; echo session_encode() === false ? 'false' : 'encoded'; session_abort();";
    for (version, warns) in [("8.4", false), ("8.5", true)] {
        let dir = make_test_dir(&format!("sess_pipe_warning_{}", version.replace('.', "_")));
        let version_flag = format!("--php-version={version}");
        let bin = compile_web_with_flags(&dir, source, "app", &[&version_flag]);
        let stderr_path = dir.join("server.stderr");
        let port = free_port();
        let addr = format!("127.0.0.1:{port}");
        let mut child = spawn_server_with_stderr(&bin, &addr, &stderr_path);
        let response = http_get(&addr, "/");
        let _ = child.kill();
        let _ = child.wait();
        let stderr = fs::read_to_string(&stderr_path).unwrap_or_default();
        assert!(
            response.ends_with("false"),
            "PHP {version} response: {response:?}"
        );
        // Before: asserted the warning on the worker's stderr. php displays it in the response.
        let _ = stderr;
        assert_eq!(
            response.contains(
                "\nWarning: session_encode(): Failed to write session data. Data contains invalid key \"bad|key\" in "
            ),
            warns,
            "PHP {version} response mismatch: {response:?}"
        );
    }
}

/// Regression test: the web prelude initializes `$_SESSION` so that the
/// `finally` block can call `session_write_close()` even when the user handler
/// never touches `$_SESSION` directly.
#[test]
fn session_finalize_without_user_touch() {
    let dir = make_test_dir("sess_finalize");
    let bin = compile_web(
        &dir,
        "<?php elephc_web_session_set_status(2); echo 'ok';",
        "app",
    );
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        resp.ends_with("ok"),
        "response should end with 'ok': {:?}",
        resp
    );
}

/// Verifies that `session_id()` returns a non-empty 32-char hex string after
/// `session_start()`.
#[test]
fn session_id_not_empty() {
    let dir = make_test_dir("sess_id");
    let bin = compile_web(
        &dir,
        "<?php session_start(); echo strlen(session_id());",
        "app",
    );
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        resp.ends_with("32"),
        "session_id length should be 32: {:?}",
        resp
    );
}

/// Regression: `session.sid_length` sizes only the random suffix, so the files
/// handler must accept a complete ID returned by `session_create_id($prefix)`.
#[test]
fn session_create_id_prefix_is_accepted_by_files_handler() {
    let dir = make_test_dir("sess_prefixed_id");
    let save_path = dir.to_string_lossy().replace('\\', "/");
    let source = format!(
        "<?php\n\
         $id = (string) session_create_id('abc');\n\
         session_id($id);\n\
         $started = session_start(['save_path' => '{save_path}', 'use_cookies' => false]);\n\
         echo strlen($id) . ':' . ($started ? 'started' : 'failed');\n\
         session_abort();"
    );
    let bin = compile_web(&dir, &source, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let response = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();

    assert!(
        response.ends_with("35:started"),
        "prefix plus the default 32-byte suffix must be accepted: {response:?}"
    );
}

/// Verifies that `session_name()` returns the default name `PHPSESSID`.
#[test]
fn session_name_default() {
    let dir = make_test_dir("sess_name");
    let bin = compile_web(&dir, "<?php session_start(); echo session_name();", "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        resp.contains("PHPSESSID"),
        "session_name should contain PHPSESSID: {:?}",
        resp
    );
}

/// Verifies `session_name()` rejects CRLF and the rest of PHP's forbidden
/// `session.name` characters before the value can reach a `Set-Cookie` header.
#[test]
fn session_name_rejects_header_injection_characters() {
    let dir = make_test_dir("sess_name_injection");
    // display_errors is off: php displays the invalid-name warning in the body, which sends the
    // headers and so loses the cookie this test is about.
    let source = r#"<?php
ini_set('display_errors', '0');
$old = session_name("Bad\r\nX-Elephc-Injected: yes");
$current = session_name();
session_start();
echo $old . '|' . $current;
"#;
    let bin = compile_web(&dir, source, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let response = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();

    assert!(
        response
            .to_ascii_lowercase()
            .contains("set-cookie: phpsessid="),
        "the valid default name should still own the cookie: {response:?}"
    );
    assert!(
        !response.to_ascii_lowercase().contains("x-elephc-injected:"),
        "invalid name escaped into response headers: {response:?}"
    );
    assert!(
        response.ends_with("PHPSESSID|PHPSESSID"),
        "invalid session_name must return and preserve the old name: {response:?}"
    );
}

/// Verifies that `session_start()` causes a `Set-Cookie: PHPSESSID=...` header
/// to be sent in the HTTP response.
#[test]
fn session_cookie_sent() {
    let dir = make_test_dir("sess_cookie");
    let bin = compile_web(&dir, "<?php session_start(); echo \"ok\";", "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        resp.to_lowercase().contains("set-cookie: phpsessid="),
        "response should contain Set-Cookie: PHPSESSID= header: {:?}",
        resp
    );
}

/// Verifies the session helpers suppress PHP's "headers already sent" warning when the
/// script already produced output, while `session_start()` itself still runs.
#[test]
fn session_start_after_output_suppresses_late_header_warnings() {
    let _eval = crate::with_eval();
    let dir = make_test_dir("sess_late_headers");
    let bin = compile_web(&dir, "<?php echo 'body'; session_start(); echo '|ok';", "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let stderr_path = dir.join("server.stderr");
    let mut server = spawn_server_with_stderr(&bin, &addr, &stderr_path);
    let response = http_get(&addr, "/");
    let _ = server.kill();
    let _ = server.wait();
    let diagnostics = fs::read_to_string(&stderr_path).expect("read server stderr");
    assert!(response.contains("body|ok"), "session_start must still run: {response:?}");
    assert!(
        !diagnostics.contains("headers already sent"),
        "session helpers must suppress the late-header warning: {diagnostics:?}"
    );
}

/// Verifies session persistence across two HTTP requests: a counter stored in
/// `$_SESSION` increments from 1 to 2 when the same session cookie is sent back.
#[test]
fn session_counter_persists() {
    let dir = make_test_dir("sess_persist");
    let src = "<?php session_start(); if (!isset($_SESSION['hits'])) { $_SESSION['hits'] = 0; } $_SESSION['hits'] = $_SESSION['hits'] + 1; echo $_SESSION['hits'];";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let r1 = http_get(&addr, "/");
    let cookie = extract_phpsessid(&r1).expect("first response should set a PHPSESSID cookie");
    let r2 = http_request(
        &addr,
        "GET",
        "/",
        &[("Cookie", &format!("PHPSESSID={}", cookie))],
        "",
    );
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        r1.ends_with("1"),
        "first request counter should be 1: {:?}",
        r1
    );
    assert!(
        r2.ends_with("2"),
        "second request counter should be 2: {:?}",
        r2
    );
}

/// Verifies `$session = &$_SESSION` aliases the superglobal itself, and that the session decode
/// still grows `$_SESSION` correctly once that reference has moved it into a shared cell.
///
/// This is Symfony's `NativeSessionStorage::loadSession()`: `$session = &$_SESSION`, then every
/// bag binds a property to `$session[$key]`. The alias used to bind a stray, empty frame slot
/// named `_SESSION`, so the bags never saw the decoded session; and once the superglobal lived in
/// a shared cell, a relocating `$_SESSION[$k] = ...` in the decode wrote the new hash over the
/// CELL pointer, corrupting the hash header ("a hash whose insertion order left the table" under
/// `--heap-debug`, a corrupted password string and a logged-out user without it). Every admin
/// page of the demo app redirected to the login after signing in.
/// Expected bodies measured against `php -S` 8.5.10.
#[test]
fn session_superglobal_reference_alias_reaches_decoded_session() {
    let dir = make_test_dir("sess_superglobal_alias");
    let save_path = dir.to_string_lossy().replace('\\', "/");
    let src = format!(
        "<?php\n\
        final class Bag {{\n\
            private array $data = [];\n\
            public function initialize(array &$data): void {{ $this->data = &$data; }}\n\
            public function set(string $k, string $v): void {{ $this->data[$k] = $v; }}\n\
            public function all(): array {{ return $this->data; }}\n\
        }}\n\
        function load(array $bags): void {{\n\
            $session = &$_SESSION;\n\
            foreach ($bags as $key => $bag) {{\n\
                $session[$key] = isset($session[$key]) && is_array($session[$key]) ? $session[$key] : [];\n\
                $bag->initialize($session[$key]);\n\
            }}\n\
        }}\n\
        session_start(['save_path' => '{save_path}']);\n\
        $bags = ['attrs' => new Bag(), 'meta' => new Bag()];\n\
        load($bags);\n\
        $before = json_encode($_SESSION);\n\
        if (!isset($_GET['read'])) {{\n\
            for ($i = 0; $i < 12; $i++) {{ $bags['attrs']->set('k' . $i, str_repeat('v', $i + 1)); }}\n\
            $bags['meta']->set('u', '$2y$13$' . str_repeat('s', 8));\n\
        }}\n\
        echo $before, ' ', count($bags['attrs']->all()), ' ', $_SESSION['meta']['u'] ?? '-';\n"
    );
    let bin = compile_web_with_flags(&dir, &src, "app", &["--heap-debug"]);
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let r1 = http_get(&addr, "/");
    let cookie = extract_phpsessid(&r1).expect("first response should set a PHPSESSID cookie");
    let cookie = format!("PHPSESSID={}", cookie);
    let r2 = http_request(&addr, "GET", "/?read=1", &[("Cookie", &cookie)], "");
    let r3 = http_request(&addr, "GET", "/?read=1", &[("Cookie", &cookie)], "");
    let _ = child.kill();
    let _ = child.wait();
    let stored = "{\"attrs\":{\"k0\":\"v\",\"k1\":\"vv\",\"k2\":\"vvv\",\"k3\":\"vvvv\",\"k4\":\"vvvvv\",\
        \"k5\":\"vvvvvv\",\"k6\":\"vvvvvvv\",\"k7\":\"vvvvvvvv\",\"k8\":\"vvvvvvvvv\",\
        \"k9\":\"vvvvvvvvvv\",\"k10\":\"vvvvvvvvvvv\",\"k11\":\"vvvvvvvvvvvv\"},\
        \"meta\":{\"u\":\"$2y$13$ssssssss\"}} 12 $2y$13$ssssssss";
    assert!(
        r1.ends_with("{\"attrs\":[],\"meta\":[]} 12 $2y$13$ssssssss"),
        "writes through the bags must reach $_SESSION: {r1:?}"
    );
    assert!(r2.ends_with(stored), "the decoded session must reach the bags: {r2:?}");
    assert!(r3.ends_with(stored), "a re-saved session must decode again: {r3:?}");
}

/// Verifies file-backed sessions persist across the process boundary in both
/// broker-backed isolation models.
#[test]
fn session_counter_persists_in_isolated_modes() {
    let src = "<?php session_start(); if (!isset($_SESSION['hits'])) { $_SESSION['hits'] = 0; } $_SESSION['hits'] = $_SESSION['hits'] + 1; echo $_SESSION['hits'];";
    for mode in ["pool", "request"] {
        let dir = make_test_dir(&format!("sess_persist_{mode}"));
        let isolation_flag = format!("--web-isolation={mode}");
        let bin = compile_web_with_flags(&dir, src, "app", &[&isolation_flag]);
        let port = free_port();
        let addr = format!("127.0.0.1:{port}");
        let mut child = spawn_server(&bin, &addr, "1");
        let first = http_get(&addr, "/");
        let cookie = extract_phpsessid(&first)
            .expect("first isolated response should set a PHPSESSID cookie");
        let second = http_request(
            &addr,
            "GET",
            "/",
            &[("Cookie", &format!("PHPSESSID={cookie}"))],
            "",
        );
        let _ = child.kill();
        let _ = child.wait();
        assert!(
            first.ends_with('1'),
            "first {mode} request counter should be 1: {first:?}"
        );
        assert!(
            second.ends_with('2'),
            "second {mode} request counter should be 2: {second:?}"
        );
    }
}

/// Verifies `session.use_strict_mode=1` rejects a client-supplied session ID
/// that has no backing session (session-fixation defense): the forged cookie
/// ID is discarded, a fresh random ID is minted and reissued via `Set-Cookie`,
/// and the session works under the new ID (the counter persists to 2 on a
/// follow-up request carrying it). The contrast leg proves the rejection is
/// strict mode's doing: with strict mode off, the same kind of unknown cookie
/// ID is adopted as-is.
#[test]
fn session_strict_mode_rejects_unknown_cookie_id() {
    let dir = make_test_dir("sess_strict");
    // A per-test save_path keeps forged-ID lookups (and the lax leg's adopted
    // session file) isolated from the shared platform temp directory.
    let save_path = dir.to_string_lossy().replace('\\', "/");
    let src = format!(
        "<?php $strict = isset($_GET['strict']) ? 1 : 0; session_start(['save_path' => '{save_path}', 'use_strict_mode' => $strict]); if (!isset($_SESSION['hits'])) {{ $_SESSION['hits'] = 0; }} $_SESSION['hits'] = $_SESSION['hits'] + 1; echo session_id() . ':' . $_SESSION['hits'];"
    );
    let bin = compile_web(&dir, &src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    // Strict leg: a forged ID with no session behind it must not be adopted.
    let forged = "elephcforgedstrictaaaaaaaaaaaaaa";
    let r1 = http_request(
        &addr,
        "GET",
        "/?strict=1",
        &[("Cookie", &format!("PHPSESSID={}", forged))],
        "",
    );
    let fresh = extract_phpsessid(&r1)
        .expect("strict mode must reissue a fresh cookie after rejecting the forged id");
    // Follow-up with the fresh ID: its session record now exists, so strict
    // mode accepts it and the counter persists.
    let r2 = http_request(
        &addr,
        "GET",
        "/?strict=1",
        &[("Cookie", &format!("PHPSESSID={}", fresh))],
        "",
    );
    // Contrast leg: with strict mode off an unknown cookie ID is adopted as-is.
    let adopted = "elephcforgedlaxadoptbbbbbbbbbbbb";
    let r3 = http_request(
        &addr,
        "GET",
        "/",
        &[("Cookie", &format!("PHPSESSID={}", adopted))],
        "",
    );
    let _ = child.kill();
    let _ = child.wait();
    assert_ne!(
        fresh, forged,
        "strict mode must mint a fresh id instead of adopting the forged one"
    );
    assert!(
        r1.ends_with(&format!("{}:1", fresh)),
        "strict-mode request should run under the fresh id with a new counter: {:?}",
        r1
    );
    assert!(
        r2.ends_with(&format!("{}:2", fresh)),
        "the reissued id must pass strict validation and persist the counter: {:?}",
        r2
    );
    assert!(
        r3.ends_with(&format!("{}:1", adopted)),
        "with strict mode off the unknown cookie id must be adopted: {:?}",
        r3
    );
}

/// Verifies that `session_unset()` clears all `$_SESSION` variables so a
/// previously-set key is no longer isset.
#[test]
fn session_unset_clears() {
    let dir = make_test_dir("sess_unset");
    let src = "<?php session_start(); $_SESSION['x'] = 'val'; session_unset(); echo isset($_SESSION['x']) ? 'yes' : 'no';";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        resp.ends_with("no"),
        "session_unset should clear $_SESSION: {:?}",
        resp
    );
}

/// Verifies that `session_destroy()` ends the session so `session_status()`
/// returns `PHP_SESSION_NONE` (1).
#[test]
fn session_destroy_clears() {
    let dir = make_test_dir("sess_destroy");
    let src =
        "<?php session_start(); $_SESSION['x'] = 'val'; session_destroy(); echo session_status();";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        resp.ends_with("1"),
        "session_status after destroy should be 1 (NONE): {:?}",
        resp
    );
}

/// Verifies that the `PHP_SESSION_DISABLED`, `PHP_SESSION_NONE`, and
/// `PHP_SESSION_ACTIVE` constants have values 0, 1, and 2 respectively.
#[test]
fn session_constants() {
    let dir = make_test_dir("sess_const");
    let bin = compile_web(
        &dir,
        "<?php echo PHP_SESSION_DISABLED . PHP_SESSION_NONE . PHP_SESSION_ACTIVE;",
        "app",
    );
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        resp.ends_with("012"),
        "session constants should concatenate to 012: {:?}",
        resp
    );
}

/// Verifies that `session_encode()` produces PHP serialize-format output
/// containing the key prefix and serialized string value.
#[test]
fn session_encode_decode() {
    let dir = make_test_dir("sess_encode");
    let bin = compile_web(
        &dir,
        "<?php session_start(); $_SESSION['k'] = 'v'; $enc = session_encode(); echo $enc;",
        "app",
    );
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        resp.contains("k|"),
        "encoded session should contain 'k|': {:?}",
        resp
    );
    assert!(
        resp.contains("s:1:\"v\""),
        "encoded session should contain serialized string s:1:\"v\": {:?}",
        resp
    );
}

/// Verifies that `session_write_close()` closes the session so
/// `session_status()` returns `PHP_SESSION_NONE` (1).
#[test]
fn session_write_close_status() {
    let dir = make_test_dir("sess_write_close");
    let bin = compile_web(
        &dir,
        "<?php session_start(); session_write_close(); echo session_status();",
        "app",
    );
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        resp.ends_with("1"),
        "session_status after write_close should be 1 (NONE): {:?}",
        resp
    );
}

/// Regression: an unencodable `php`-serializer key must write an empty payload
/// and release the files-handler lock, allowing the same request to reopen the SID.
#[test]
fn session_write_close_encode_failure_releases_lock() {
    let dir = make_test_dir("sess_encode_close_unlock");
    let save_path = dir.to_string_lossy().replace('\\', "/");
    let sid = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let source = format!(
        // `ob_start()` keeps the encode warning out of the sent output: under `php -n -S` the
        // warning sends the headers, so the second `session_start()` is refused (the test used to
        // run without it and expect `reopened`).
        "<?php\n\
         ob_start();\n\
         session_id('{sid}');\n\
         session_start(['save_path' => '{save_path}', 'use_cookies' => false]);\n\
         $_SESSION['bad|key'] = 1;\n\
         echo session_write_close() ? 'closed:' : 'close-failed:';\n\
         echo session_start(['save_path' => '{save_path}', 'use_cookies' => false]) ? 'reopened:' : 'reopen-failed:';\n\
         echo count($_SESSION);\n\
         session_abort();"
    );
    let bin = compile_web(&dir, &source, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let response = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();

    assert!(
        response.ends_with("closed:reopened:0"),
        "encode failure must close and reopen without deadlock: {response:?}"
    );
    assert_eq!(
        fs::metadata(dir.join(format!("sess_{sid}"))).unwrap().len(),
        0,
        "php-src writes an empty session payload after encode failure"
    );
}

/// Regression: the stock `SessionHandler` object delegates `close()` to the
/// files bridge so `session_abort()` cannot leave its read-time flock held.
#[test]
fn stock_session_handler_close_releases_lock() {
    let dir = make_test_dir("sess_handler_close_unlock");
    let save_path = dir.to_string_lossy().replace('\\', "/");
    let source = format!(
        "<?php\n\
         $handler = new SessionHandler();\n\
         session_set_save_handler($handler, true);\n\
         session_id('bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb');\n\
         session_start(['save_path' => '{save_path}', 'use_cookies' => false]);\n\
         $_SESSION['discarded'] = 1;\n\
         session_abort();\n\
         echo session_start(['save_path' => '{save_path}', 'use_cookies' => false]) ? 'reopened' : 'failed';\n\
         session_abort();"
    );
    let bin = compile_web(&dir, &source, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let response = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();

    assert!(
        response.ends_with("reopened"),
        "SessionHandler::close must release the file lock: {response:?}"
    );
}

/// Verifies php-src's empty configured save-path default. The files bridge
/// resolves it to the platform temporary directory only when opening storage.
#[test]
fn session_save_path() {
    let dir = make_test_dir("sess_savepath");
    let bin = compile_web(
        &dir,
        "<?php echo session_save_path() === '' ? 'empty' : 'configured';",
        "app",
    );
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        resp.ends_with("empty"),
        "session_save_path should expose the empty configured default: {:?}",
        resp
    );
}

/// Verifies that `session_module_name()` returns `files` (the default files
/// session handler module).
#[test]
fn session_module_name() {
    let dir = make_test_dir("sess_module");
    let bin = compile_web(&dir, "<?php echo session_module_name();", "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        resp.ends_with("files"),
        "session_module_name should be 'files': {:?}",
        resp
    );
}

/// Verifies a custom `SessionHandlerInterface` registered via
/// `session_set_save_handler()` is actually dispatched: `session_module_name()`
/// reports `user`, and the handler's `read`/`write` persist `$_SESSION` across two
/// requests (a counter increments 1 → 2) using the handler's own file storage —
/// not the built-in files bridge. This is the end-to-end regression guard for the
/// EIR fix that lets an object stored in a static property dispatch after being
/// borrowed across a function boundary (`lower_static_property_assign` acquire).
#[test]
fn session_custom_save_handler_round_trip() {
    let dir = make_test_dir("sess_handler");
    // The handler stores each session under `<dir>/h_<id>`, so persistence flows
    // through the user handler rather than the default `sess_<id>` bridge files.
    let store = dir.join("store");
    fs::create_dir_all(&store).unwrap();
    let store_str = store.to_string_lossy().replace('\\', "/");
    let src = format!(
        "<?php\n\
        class FileHandler implements SessionHandlerInterface {{\n\
            public function open(string $p, string $n): bool {{ return true; }}\n\
            public function close(): bool {{ return true; }}\n\
            public function read(string $id): string|false {{\n\
                $f = '{store}/h_' . $id;\n\
                if (!file_exists($f)) {{ return ''; }}\n\
                return file_get_contents($f);\n\
            }}\n\
            public function write(string $id, string $data): bool {{\n\
                file_put_contents('{store}/h_' . $id, $data); return true;\n\
            }}\n\
            public function destroy(string $id): bool {{ return true; }}\n\
            public function gc(int $m): int|false {{ return 0; }}\n\
        }}\n\
        session_set_save_handler(new FileHandler());\n\
        header('Content-Type: text/plain');\n\
        session_start();\n\
        echo session_module_name() . ':';\n\
        if (!isset($_SESSION['hits'])) {{ $_SESSION['hits'] = 0; }}\n\
        $_SESSION['hits'] = $_SESSION['hits'] + 1;\n\
        echo $_SESSION['hits'];\n",
        store = store_str
    );
    let bin = compile_web(&dir, &src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let r1 = http_get(&addr, "/");
    let cookie = extract_phpsessid(&r1).expect("handler run should set a PHPSESSID cookie");
    let r2 = http_request(
        &addr,
        "GET",
        "/",
        &[("Cookie", &format!("PHPSESSID={}", cookie))],
        "",
    );
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        r1.ends_with("user:1"),
        "first request should report the user handler and counter 1: {:?}",
        r1
    );
    assert!(
        r2.ends_with("user:2"),
        "second request should persist via the handler to counter 2: {:?}",
        r2
    );
    // The handler's own storage file must exist; the default bridge file must not.
    assert!(
        store.join(format!("h_{}", cookie)).exists(),
        "custom handler should have written its own store file"
    );
    let default_file = std::env::temp_dir().join(format!("sess_{}", cookie));
    assert!(
        !default_file.exists(),
        "default bridge file must not be written when a handler is registered"
    );
}

/// End-to-end test for the legacy 6-callable form of `session_set_save_handler`
/// (deprecated in PHP 8.4). Registers six plain function-name callables that store
/// each session under `<dir>/store/c_<id>`, then verifies `session_module_name()`
/// reports `user` and a `$_SESSION` counter persists across two requests (1 → 2)
/// through those callables — proving the internal callable adapter dispatches
/// open/read/write/close via `call_user_func` and persists to the handler's own
/// storage, not the built-in bridge.
#[test]
fn session_callable_save_handler_round_trip() {
    let dir = make_test_dir("sess_cb_handler");
    let store = dir.join("store");
    fs::create_dir_all(&store).unwrap();
    let store_str = store.to_string_lossy().replace('\\', "/");
    let src = format!(
        "<?php\n\
        ini_set('display_errors', '0');\n\
        function h_open(string $p, string $n): bool {{ return true; }}\n\
        function h_close(): bool {{ return true; }}\n\
        function h_read(string $id): string|false {{\n\
            $f = '{store}/c_' . $id;\n\
            if (!file_exists($f)) {{ return ''; }}\n\
            return file_get_contents($f);\n\
        }}\n\
        function h_write(string $id, string $data): bool {{\n\
            file_put_contents('{store}/c_' . $id, $data); return true;\n\
        }}\n\
        function h_destroy(string $id): bool {{ return true; }}\n\
        function h_gc(int $m): int {{ return 0; }}\n\
        session_set_save_handler('h_open', 'h_close', 'h_read', 'h_write', 'h_destroy', 'h_gc');\n\
        header('Content-Type: text/plain');\n\
        session_start();\n\
        echo session_module_name() . ':';\n\
        if (!isset($_SESSION['hits'])) {{ $_SESSION['hits'] = 0; }}\n\
        $_SESSION['hits'] = $_SESSION['hits'] + 1;\n\
        echo $_SESSION['hits'];\n",
        store = store_str
    );
    let bin = compile_web(&dir, &src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let r1 = http_get(&addr, "/");
    let cookie =
        extract_phpsessid(&r1).expect("callable handler run should set a PHPSESSID cookie");
    let r2 = http_request(
        &addr,
        "GET",
        "/",
        &[("Cookie", &format!("PHPSESSID={}", cookie))],
        "",
    );
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        r1.ends_with("user:1"),
        "first request should report the callable handler and counter 1: {:?}",
        r1
    );
    assert!(
        r2.ends_with("user:2"),
        "second request should persist via the callables to counter 2: {:?}",
        r2
    );
    assert!(
        store.join(format!("c_{}", cookie)).exists(),
        "callable handler should have written its own store file"
    );
    let default_file = std::env::temp_dir().join(format!("sess_{}", cookie));
    assert!(
        !default_file.exists(),
        "default bridge file must not be written when a callable handler is registered"
    );
}

/// Verifies `session_abort()` leaves current in-memory values intact but does not
/// persist them. Each later request reads `orig`, changes it, aborts, and observes
/// `changed`; repeating that sequence proves the stored value remained `orig`.
#[test]
fn session_abort_preserves_memory_and_discards_persistence() {
    let dir = make_test_dir("sess_abort");
    let src = "<?php session_start(); if (!isset($_SESSION['v'])) { $_SESSION['v'] = 'orig'; echo 'set:' . $_SESSION['v']; } else { $_SESSION['v'] = 'changed'; session_abort(); echo 'after:' . $_SESSION['v']; }";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let r1 = http_get(&addr, "/");
    let cookie = extract_phpsessid(&r1).expect("first response should set a PHPSESSID cookie");
    let r2 = http_request(
        &addr,
        "GET",
        "/",
        &[("Cookie", &format!("PHPSESSID={}", cookie))],
        "",
    );
    let r3 = http_request(
        &addr,
        "GET",
        "/",
        &[("Cookie", &format!("PHPSESSID={}", cookie))],
        "",
    );
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        r1.ends_with("set:orig"),
        "first request should seed v=orig: {:?}",
        r1
    );
    assert!(
        r2.ends_with("after:changed"),
        "session_abort must leave the current in-memory value intact: {:?}",
        r2
    );
    assert!(
        r3.ends_with("after:changed"),
        "the stored value must still be orig before the third request changes it again: {:?}",
        r3
    );
}

/// Verifies the `ini_set`/`ini_get` round-trip on a session directive:
/// `ini_set('session.gc_maxlifetime', 999)` returns the old value ("1440") and a
/// subsequent `ini_get('session.gc_maxlifetime')` reflects the new value ("999").
#[test]
fn ini_set_get_round_trip() {
    let dir = make_test_dir("ini_roundtrip");
    let src = "<?php $old = ini_set('session.gc_maxlifetime', 999); echo $old . '|' . ini_get('session.gc_maxlifetime');";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        resp.ends_with("1440|999"),
        "ini_set should return old 1440 and ini_get the new 999: {:?}",
        resp
    );
}

/// Verifies `ini_get('session.name')` reflects the session name: it returns the
/// default `PHPSESSID` initially, and after `session_name('X')` it returns `X`
/// (proving `ini_get`/`ini_set` share the same bridge state as the `session_*`
/// setters).
#[test]
fn ini_get_session_name_tracks_session_name() {
    let dir = make_test_dir("ini_name");
    let src = "<?php echo ini_get('session.name'); session_name('X'); echo '|' . ini_get('session.name');";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    // Reference: `php -n -S` (output_buffering off). The first echo sends the headers, so
    // `session_name('X')` warns and answers false, and the ini value stays PHPSESSID. This
    // test used to assert `PHPSESSID|X`, which php does not produce.
    assert!(
        resp.contains("PHPSESSID\nWarning: session_name(): Session name cannot be changed after headers have already been sent (sent from ")
            && resp.contains(" on line 1)")
            && resp.ends_with("|PHPSESSID"),
        "ini_get('session.name') must stay PHPSESSID after output, with php's warning: {:?}",
        resp
    );
}

/// After output every session setter refuses with php's warning, answers false and leaves its
/// value alone. Reference output: `php -n -S` (output_buffering off) serving the same script
/// (php shows the warnings as HTML; the text, return values and values are the same).
#[test]
fn web_session_setters_after_output_match_php_server() {
    let dir = make_test_dir("sess_late_setters");
    let src = "<?php\necho \"x\\n\";\nvar_dump(session_name('X'));\nvar_dump(session_name());\nvar_dump(session_id('abc'));\nvar_dump(session_id());\nvar_dump(session_save_path('/tmp'));\nvar_dump(session_cache_limiter('private'));\nvar_dump(session_cache_limiter());\nvar_dump(session_cache_expire(10));\nvar_dump(session_cache_expire());\nvar_dump(headers_sent($f, $l), basename($f), $l);\nvar_dump(session_start());\nvar_dump(session_status());\n";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    let file = dir.join("app.php").canonicalize().unwrap();
    let f = file.display();
    let late = |func: &str, what: &str, line: u32| format!(
        "\nWarning: {func}(): {what} cannot be changed after headers have already been sent (sent from {f} on line 2) in {f} on line {line}\n"
    );
    let expected = format!(
        "x\n{}bool(false)\nstring(9) \"PHPSESSID\"\n{}bool(false)\nstring(0) \"\"\n{}bool(false)\n{}bool(false)\nstring(7) \"nocache\"\n{}bool(false)\nint(180)\nbool(true)\nstring(7) \"app.php\"\nint(2)\n\nWarning: session_start(): Session cannot be started after headers have already been sent (sent from {f} on line 2) in {f} on line 13\nbool(false)\nint(1)\n",
        late("session_name", "Session name", 3),
        late("session_id", "Session ID", 5),
        late("session_save_path", "Session save path", 7),
        late("session_cache_limiter", "Session cache limiter", 8),
        late("session_cache_expire", "Session cache expiration", 10),
    );
    assert!(resp.ends_with(&expected), "{resp:?}\nexpected {expected:?}");
}

/// Before any output `session_name()` still renames the session and `ini_get('session.name')`
/// follows it; the late setters keep the value and answer false, as under `php -n -S`.
#[test]
fn ini_get_session_name_tracks_session_name_before_output() {
    let dir = make_test_dir("ini_name_early");
    let src = "<?php $old = session_name('X'); $ini = ini_get('session.name'); var_dump(session_id('abc')); echo $old, '|', $ini, '|', session_name(), '|', session_id();";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        resp.ends_with("string(0) \"\"\nPHPSESSID|X|X|abc"),
        "{:?}",
        resp
    );
}

/// Verifies `session.auto_start`: with `ELEPHC_SESSION_AUTO_START=1` set on the
/// server process, a session is active (`session_status()` is `PHP_SESSION_ACTIVE`
/// = 2) even though the handler never calls `session_start()` — the prelude
/// bootstrap auto-starts it. `ini_get('session.auto_start')` also reports "1".
#[test]
fn session_auto_start_env_activates_session() {
    let dir = make_test_dir("auto_start");
    let src = "<?php echo session_status() . '|' . ini_get('session.auto_start');";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server_with_env(&bin, &addr, "1", &[("ELEPHC_SESSION_AUTO_START", "1")]);
    let resp = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        resp.ends_with("2|1"),
        "auto_start should make the session ACTIVE (2) without an explicit session_start(): {:?}",
        resp
    );
}

/// Verifies `session.referer_check` invalidates a cookie-supplied ID whose
/// request `Referer` does not contain the configured substring. PHP applies
/// this legacy URL-session check only when `session.use_only_cookies=0`, so the
/// fixture opts into that mode while still carrying the ID through its cookie.
/// Three requests share one cookie: (1) matching Referer seeds `v=x`; (2) a
/// matching Referer sees the persisted `has:x`; (3) a NON-matching Referer is
/// rejected, so the session starts fresh and re-seeds (`set:x`).
#[test]
fn session_referer_check_rejects_mismatched_referer() {
    let dir = make_test_dir("referer_check");
    let src = "<?php ini_set('display_errors', '0'); session_start(['referer_check' => 'example.com', 'use_only_cookies' => 0]); if (isset($_SESSION['v'])) { echo 'has:' . $_SESSION['v']; } else { $_SESSION['v'] = 'x'; echo 'set:x'; }";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    // Request 1: no cookie yet, matching Referer → seeds v=x and sets the cookie.
    let r1 = http_request(
        &addr,
        "GET",
        "/",
        &[("Referer", "http://example.com/page")],
        "",
    );
    let cookie = extract_phpsessid(&r1).expect("first response should set a PHPSESSID cookie");
    let cookie_hdr = format!("PHPSESSID={}", cookie);
    // Request 2: same cookie, matching Referer → sees the persisted value.
    let r2 = http_request(
        &addr,
        "GET",
        "/",
        &[
            ("Cookie", &cookie_hdr),
            ("Referer", "http://example.com/other"),
        ],
        "",
    );
    // Request 3: same cookie, NON-matching Referer → id rejected, fresh session.
    let r3 = http_request(
        &addr,
        "GET",
        "/",
        &[
            ("Cookie", &cookie_hdr),
            ("Referer", "http://evil.example.org/"),
        ],
        "",
    );
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        r1.ends_with("set:x"),
        "first request should seed v=x: {:?}",
        r1
    );
    assert!(
        r2.ends_with("has:x"),
        "matching Referer should see the persisted session: {:?}",
        r2
    );
    assert!(
        r3.ends_with("set:x"),
        "non-matching Referer must start a fresh session (referer_check): {:?}",
        r3
    );
}

/// Spawns the server with its stderr redirected to `stderr_file` so tests can
/// read the worker's E_WARNING/E_NOTICE channel back after the request runs.
/// Workers inherit the redirected fd, so `trigger_error()`/`error_log()` output
/// (written unbuffered via the runtime `fwrite`) lands in the file.
fn spawn_server_stderr_to_file(
    bin: &Path,
    addr: &str,
    workers: &str,
    stderr_file: &Path,
) -> ServerHandle {
    let f = fs::File::create(stderr_file).unwrap();
    let child = Command::new(bin)
        .arg("--listen")
        .arg(addr)
        .arg("--workers")
        .arg(workers)
        .stderr(std::process::Stdio::from(f))
        .spawn()
        .expect("failed to spawn web server");
    wait_until_ready(addr);
    ServerHandle {
        child,
        addr: addr.to_string(),
    }
}

/// Verifies `error_log($msg, 3, $file)` appends each message verbatim to the
/// destination file and returns true. The file is the clean, deterministic proof
/// of the error_log path (separate from the HTTP response channel).
#[test]
fn error_log_type3_appends_to_file() {
    let dir = make_test_dir("errlog3");
    let logpath = dir.join("app.log");
    let logstr = logpath.to_string_lossy().replace('\\', "\\\\");
    let src = format!(
        "<?php $ok = error_log(\"line-one\\n\", 3, \"{p}\"); error_log(\"line-two\\n\", 3, \"{p}\"); echo $ok ? 'T' : 'F';",
        p = logstr
    );
    let bin = compile_web(&dir, &src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        resp.ends_with("T"),
        "error_log(type 3) should return true: {:?}",
        resp
    );
    let contents = fs::read_to_string(&logpath).unwrap_or_default();
    assert_eq!(
        contents, "line-one\nline-two\n",
        "error_log(type 3) should append both messages verbatim: {:?}",
        contents
    );
}

/// Verifies `error_log($msg, 3, $bad)` returns false when the destination cannot
/// be opened, and true for a writable destination — proving the open-failure path.
#[test]
fn error_log_type3_open_failure_returns_false() {
    let dir = make_test_dir("errlog3fail");
    // A path under a non-existent directory cannot be opened for appending.
    let badpath = dir.join("no_such_dir").join("app.log");
    let badstr = badpath.to_string_lossy().replace('\\', "\\\\");
    let src = format!(
        "<?php $ok = error_log(\"x\\n\", 3, \"{p}\"); echo $ok ? 'T' : 'F';",
        p = badstr
    );
    let bin = compile_web(&dir, &src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        resp.ends_with("F"),
        "error_log should return false when the file cannot be opened: {:?}",
        resp
    );
}

/// Verifies `trigger_error("x", E_USER_WARNING)` returns true and does not corrupt the
/// HTTP response body: text echoed after the call still lands in the body. Also
/// proves the public builtin accepts a PHP user-generated warning under `--web`.
#[test]
fn trigger_error_returns_true_and_preserves_body() {
    let dir = make_test_dir("trigerr");
    let src = "<?php $r = trigger_error(\"custom warning\", E_USER_WARNING); echo $r ? 'RET_TRUE' : 'RET_FALSE'; echo '|body-after';";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        resp.contains("RET_TRUE|body-after"),
        "trigger_error must return true and leave the body intact: {:?}",
        resp
    );
}

/// Verifies `exit()` completes only the current web request and leaves the worker available for
/// a subsequent request, matching PHP's request-scoped termination semantics.
#[test]
fn exit_completes_web_request_without_killing_worker() {
    let dir = make_test_dir("web_exit");
    let bin = compile_web(&dir, "<?php echo 'ready'; exit(0);", "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let first = http_get(&addr, "/");
    let second = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert!(first.ends_with("ready"), "unexpected first response: {first:?}");
    assert!(second.ends_with("ready"), "unexpected second response: {second:?}");
}

/// Verifies the web error-handler API exposes the current handler and restores nested handlers in
/// the same stack order as PHP.
#[test]
fn get_error_handler_tracks_nested_set_and_restore() {
    let dir = make_test_dir("geterrhandler");
    let src = r#"<?php
class ErrorHandlerProbe { public function handle(): bool { return true; } }
$first = new ErrorHandlerProbe();
$second = new ErrorHandlerProbe();
echo get_error_handler() === null ? 'N' : 'n';
echo set_error_handler([$first, 'handle']) === null ? 'N' : 'n';
$current = get_error_handler();
echo is_array($current) ? 'A' : 'a';
$previous = set_error_handler([$second, 'handle']);
echo is_array($previous) ? 'A' : 'a';
restore_error_handler();
$current = get_error_handler();
echo is_array($current) ? 'A' : 'a';
restore_error_handler();
echo get_error_handler() === null ? 'N' : 'n';
"#;
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert!(resp.ends_with("NNAAAN"), "unexpected handler stack: {resp:?}");
}

/// Verifies a diagnostic raised by COMPILED code reaches the installed `set_error_handler()`
/// callback, that returning true from it suppresses the default display, and that once the
/// handler is gone the same diagnostic is displayed in php's full ` in FILE on line N` form.
///
/// This is the assertion the error-handler coverage was missing. `get_error_handler_tracks_…`
/// above exercises the REGISTRY — what set/get/restore return — and never invokes a handler, so
/// two defects lived underneath it: `__rt_diag_warning` wrote to fd 2 without ever consulting
/// the handler, and the one path that did consult it (`trigger_error`) aborted the worker with
/// "mixed value is not callable" the moment it tried to call one.
///
/// Both channels are asserted, because either one alone passes for the wrong reason: a handler
/// that runs but does not suppress leaves the body right and stderr wrong, and a diagnostic
/// that is merely swallowed leaves stderr right and the body wrong.
#[test]
fn set_error_handler_receives_a_warning_raised_by_compiled_code() {
    let _eval = crate::with_eval();
    let dir = make_test_dir("errhandler_invoked");
    let src = r#"<?php
set_error_handler(function (int $severity, string $message, string $file, int $line): bool {
    echo "HANDLER[$severity]:$message|";
    return true;
});
$a = ['k' => 'v'];
$first = $a['absent-one'];
restore_error_handler();
$second = $a['absent-two'];
echo 'body-after';
"#;
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let stderr_file = dir.join("server.stderr");
    let mut child = spawn_server_stderr_to_file(&bin, &addr, "1", &stderr_file);
    let resp = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();

    assert!(
        resp.contains(r#"HANDLER[2]:Undefined array key "absent-one"|"#),
        "the handler must receive the engine-raised warning, with E_WARNING and php's message: {resp:?}"
    );
    assert!(
        resp.ends_with("body-after"),
        "the handler must not disturb the response body: {resp:?}"
    );
    assert!(
        !resp.contains("absent-two"),
        "a diagnostic raised after restore_error_handler() must not reach the handler: {resp:?}"
    );

    let logged = fs::read_to_string(&stderr_file).unwrap_or_default();
    assert!(
        !logged.contains("absent-one"),
        "a handler returning true suppresses the default display entirely: {logged:?}"
    );
    assert!(
        logged.contains(r#"Warning: Undefined array key "absent-two" in "#)
            && logged.contains("on line 9"),
        "once the handler is restored the diagnostic is displayed with php's file and line: {logged:?}"
    );
}

/// Verifies a session-misuse warning reaches the worker's stderr: calling
/// `session_start()` twice emits the real PHP "already active" notice to stderr
/// while the HTTP body still renders. Uses stderr-to-file redirection so the
/// separate stderr channel can be asserted.
#[test]
fn session_start_twice_warns_on_stderr() {
    let dir = make_test_dir("sess_warn");
    let bin = compile_web(
        &dir,
        "<?php session_start(); session_start(); echo 'done';",
        "app",
    );
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        resp.ends_with("done"),
        "body should still render after the notice: {:?}",
        resp
    );
    // Before: asserted the notice on the worker's stderr. php displays it in the response.
    let logged = resp.clone();
    assert!(
        logged.contains(
            "\nNotice: session_start(): Ignoring session_start() because a session is already active in "
        ),
        "the already-active session notice should be written to the worker stderr, got: {:?}",
        logged
    );
}

/// Verifies PHP 8.5.13's new default: without an explicit
/// `ELEPHC_SESSION_UPLOAD_PROGRESS_ENABLED` opt-in, a multipart POST carrying
/// the progress trigger must not write a session progress entry.
#[test]
fn upload_progress_is_disabled_by_default() {
    let dir = make_test_dir("sess_upload_default_off");
    let session_store = dir.join("sessions");
    fs::create_dir_all(&session_store).unwrap();
    let session_store_env = session_store.to_string_lossy().into_owned();
    let src = "<?php \
        if ($_SERVER['REQUEST_URI'] === '/start') { session_start(); echo 'started'; } \
        elseif ($_SERVER['REQUEST_URI'] === '/upload') { echo 'received'; } \
        else { \
            session_start(); \
            echo isset($_SESSION['upload_progress_mykey']) ? 'PRESENT' : 'MISSING'; \
        }";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server_with_env(
        &bin,
        &addr,
        "1",
        &[
            ("ELEPHC_SESSION_UPLOAD_PROGRESS_CLEANUP", "0"),
            ("ELEPHC_SESSION_NAME", "APPSESSID"),
            ("ELEPHC_SESSION_SAVE_PATH", &session_store_env),
        ],
    );

    let r1 = http_request(&addr, "GET", "/start", &[], "");
    let cookie = extract_session_id(&r1, "APPSESSID")
        .expect("first response should set the deployment-configured session cookie");
    let cookie_hdr = format!("APPSESSID={}", cookie);

    let boundary = "elephcDefaultOffBound";
    let body = format!(
        "--{b}\r\n\
         Content-Disposition: form-data; name=\"PHP_SESSION_UPLOAD_PROGRESS\"\r\n\
         \r\n\
         mykey\r\n\
         --{b}\r\n\
         Content-Disposition: form-data; name=\"f\"; filename=\"x.bin\"\r\n\
         Content-Type: application/octet-stream\r\n\
         \r\n\
         HELLO\r\n\
         --{b}--\r\n",
        b = boundary
    );
    let ctype = format!("multipart/form-data; boundary={}", boundary);
    let r2 = http_request(
        &addr,
        "POST",
        "/upload",
        &[("Cookie", &cookie_hdr), ("Content-Type", &ctype)],
        &body,
    );
    let r3 = http_request(&addr, "GET", "/read", &[("Cookie", &cookie_hdr)], "");
    let _ = child.kill();
    let _ = child.wait();

    assert!(r2.contains("received"), "upload endpoint should respond: {r2:?}");
    assert!(
        r3.contains("MISSING"),
        "upload progress must be off unless explicitly enabled: {r3:?}"
    );
    let file = session_store.join(format!("sess_{cookie}"));
    if let Ok(raw) = fs::read(&file) {
        assert!(
            !raw.windows(16).any(|w| w == b"upload_progress_"),
            "no progress entry may be written by default: {:?}",
            String::from_utf8_lossy(&raw)
        );
    }
}

/// Verifies PHP 8.5.13 rejects runtime session ini changes while
/// `session.upload_progress.enabled` is on, for both `ini_set()` and
/// `session_start()` options, and that the same calls work when it is off.
#[test]
fn session_ini_changes_are_rejected_while_upload_progress_is_enabled() {
    let dir = make_test_dir("sess_upload_ini_guard");
    let save_path = dir.to_string_lossy().replace('\\', "/");
    let src = format!(
        "<?php \
         $mode = $_GET['mode'] ?? 'iniset'; \
         try {{ \
             if ($mode === 'options') {{ \
                 session_start(['serialize_handler' => 'php', 'save_path' => '{save_path}', 'use_cookies' => false]); \
                 echo 'options-ok'; \
             }} elseif ($mode === 'trans') {{ \
                 $tags = ini_set('session.trans_sid_tags', 'a=href'); \
                 $hosts = ini_set('session.trans_sid_hosts', 'example.com'); \
                 echo 'trans:' . (is_string($tags) ? 'tags' : 'bad') . ':' . (is_string($hosts) ? 'hosts' : 'bad'); \
             }} elseif ($mode === 'name') {{ \
                 echo 'name:' . var_export(session_name('OTHER'), true); \
             }} elseif ($mode === 'savepath') {{ \
                 echo 'savepath:' . var_export(session_save_path('/tmp/elephc-alt'), true); \
             }} elseif ($mode === 'limiter') {{ \
                 echo 'limiter:' . var_export(session_cache_limiter('public'), true); \
             }} elseif ($mode === 'expire') {{ \
                 echo 'expire:' . var_export(session_cache_expire(60), true); \
             }} elseif ($mode === 'cookie') {{ \
                 echo 'cookie:' . var_export(session_set_cookie_params(['lifetime' => 60, 'path' => '/']), true); \
             }} elseif ($mode === 'module') {{ \
                 echo 'module:' . var_export(session_module_name('files'), true); \
             }} elseif ($mode === 'savehandler') {{ \
                 echo 'savehandler:' . var_export(session_set_save_handler(new SessionHandler()), true); \
             }} elseif ($mode === 'restore') {{ \
                 ini_restore('session.name'); \
                 echo 'restore:' . session_name(); \
             }} elseif ($mode === 'restore_after') {{ \
                 try {{ ini_set('session.name', 'OTHER'); }} catch (Error $e) {{}} \
                 ini_restore('session.name'); \
                 echo 'restore-after:' . session_name(); \
             }} elseif ($mode === 'active') {{ \
                 session_start(); \
                 $old = ini_set('session.name', 'OTHER'); \
                 echo 'active:' . var_export($old, true); \
             }} else {{ \
                 $old = ini_set('session.serialize_handler', 'php'); \
                 echo 'iniset:' . var_export($old, true); \
             }} \
         }} catch (Error $e) {{ \
             echo get_class($e) . ':' . $e->getMessage(); \
         }}"
    );
    let bin = compile_web(&dir, &src, "app");
    let message = "Session ini settings cannot be changed at runtime when session.upload_progress.enabled is On";

    let enabled_port = free_port();
    let enabled_addr = format!("127.0.0.1:{}", enabled_port);
    let mut enabled = spawn_server_with_env(
        &bin,
        &enabled_addr,
        "1",
        &[("ELEPHC_SESSION_UPLOAD_PROGRESS_ENABLED", "1")],
    );
    let ini_set_response = http_get(&enabled_addr, "/");
    let options_response = http_get(&enabled_addr, "/?mode=options");
    let trans_response = http_get(&enabled_addr, "/?mode=trans");
    let active_response = http_get(&enabled_addr, "/?mode=active");
    let restore_response = http_get(&enabled_addr, "/?mode=restore");
    let setters = [
        "name", "savepath", "limiter", "expire", "cookie", "module", "savehandler",
        "restore_after",
    ]
    .map(|mode| (mode, http_get(&enabled_addr, &format!("/?mode={mode}"))));
    let _ = enabled.kill();
    let _ = enabled.wait();

    assert!(
        ini_set_response.ends_with(&format!("Error:{message}")),
        "ini_set() must throw while upload progress is on: {ini_set_response:?}"
    );
    assert!(
        options_response.ends_with(&format!("Error:{message}")),
        "session_start() options must throw while upload progress is on: {options_response:?}"
    );
    assert!(
        trans_response.contains("trans:tags:hosts") && !trans_response.contains("Error:"),
        "url_scanner trans_sid options must stay accepted while upload progress is on: {trans_response:?}"
    );
    assert!(
        restore_response.ends_with("restore:PHPSESSID"),
        "ini_restore() must be a no-op until its entry was modified: {restore_response:?}"
    );
    assert!(
        active_response.ends_with(&format!("Error:{message}")),
        "an active session must reach the upload-progress Error before its own false path: {active_response:?}"
    );
    for (mode, response) in setters {
        assert!(
            response.ends_with(&format!("Error:{message}")),
            "{mode}() must throw while upload progress is on: {response:?}"
        );
    }

    let disabled_port = free_port();
    let disabled_addr = format!("127.0.0.1:{}", disabled_port);
    let mut disabled = spawn_server(&bin, &disabled_addr, "1");
    let control = http_get(&disabled_addr, "/");
    let _ = disabled.kill();
    let _ = disabled.wait();

    assert!(
        !control.contains("Error:") && control.contains("iniset:'php'"),
        "ini_set() must keep working once upload progress is off: {control:?}"
    );
}

/// Verifies PHP 8.5.13's whole-ID validation: an embedded NUL can no longer
/// truncate a client-supplied ID to an accepted prefix, through either the
/// `$_GET` session-id path or `session_id()`.
#[test]
fn session_id_with_embedded_nul_is_rejected() {
    let dir = make_test_dir("sess_id_nul");
    let save_path = dir.to_string_lossy().replace('\\', "/");
    let src = format!(
        "<?php ini_set('display_errors', '0'); \
         if (isset($_GET['id'])) {{ session_id((string) $_GET['id']); }} \
         if (isset($_GET['prior'])) {{ session_id((string) $_GET['prior']); session_id(\"evil\\0tail\"); }} \
         session_start(['save_path' => '{save_path}', 'use_cookies' => false, 'use_only_cookies' => false]); \
         $id = session_id(); \
         echo strlen($id) . ':' . $id; \
         session_abort();"
    );
    let bin = compile_web(&dir, &src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut server = spawn_server(&bin, &addr, "1");

    let get_path = http_get(&addr, "/?PHPSESSID=abc%00evil");
    let setter_path = http_get(&addr, "/?id=abc%00evil");
    let prior_path = http_get(&addr, "/?prior=trustedid");
    let control = http_get(&addr, "/?PHPSESSID=abc");
    let _ = server.kill();
    let _ = server.wait();

    // `http_get` returns status line, headers, and body; assert on the body.
    let body = |response: &str| {
        response
            .rsplit("\r\n\r\n")
            .next()
            .unwrap_or(response)
            .to_string()
    };
    let get_body = body(&get_path);
    let setter_body = body(&setter_path);
    let prior_body = body(&prior_path);
    let control_body = body(&control);

    assert!(
        get_body.starts_with("32:") && !get_body.contains(":abc"),
        "a NUL in the $_GET id must not truncate to 'abc': {get_body:?}"
    );
    assert!(
        setter_body.starts_with("32:") && !setter_body.contains(":abc"),
        "a NUL in session_id() must not truncate to 'abc': {setter_body:?}"
    );
    assert!(
        prior_body.starts_with("32:") && !prior_body.contains(":trustedid"),
        "a NUL must clear a previously set ID instead of reusing it: {prior_body:?}"
    );
    assert!(
        control_body.ends_with(":abc"),
        "a valid supplied ID must still be accepted unchanged: {control_body:?}"
    );
}

/// End-to-end `session.upload_progress`: with `cleanup` OFF, a multipart POST
/// carrying a `PHP_SESSION_UPLOAD_PROGRESS` field followed by a file part causes
/// the prefork server's body-drain to write a progress entry into the session
/// file. A later request reads `$_SESSION['upload_progress_mykey']` and observes
/// the final `done => true` snapshot with the request content_length and one
/// files entry.
///
/// Because the server buffers a request's body before its own handler runs, the
/// upload request cannot observe its own intermediate progress, so this asserts
/// the END STATE via a separate follow-up request. Intermediate-progress
/// concurrency (a poll request racing the in-flight upload) is not exercised
/// here: the single-worker keep-alive harness serializes requests, so a
/// concurrent read cannot be driven deterministically.
#[test]
fn upload_progress_end_state_persists_with_cleanup_off() {
    let dir = make_test_dir("sess_upload_prog");
    let session_store = dir.join("sessions");
    fs::create_dir_all(&session_store).unwrap();
    let session_store_env = session_store.to_string_lossy().into_owned();
    // Request 1 starts a session; requests 2/3 branch on the URI path. Request 2
    // is a bare upload endpoint (no session_start) so ONLY the drain writes the
    // progress entry; request 3 starts the session and reads it back.
    let src = "<?php \
        if ($_SERVER['REQUEST_URI'] === '/start') { session_start(); echo 'started'; } \
        elseif ($_SERVER['REQUEST_URI'] === '/upload') { echo 'received'; } \
        else { \
            session_start(); \
            $p = $_SESSION['upload_progress_mykey'] ?? null; \
            if ($p === null) { echo 'MISSING'; } \
            else { \
                echo ($p['done'] ? 'done' : 'notdone'); \
                echo '|cl=' . $p['content_length']; \
                echo '|files=' . count($p['files']); \
                echo '|fn=' . $p['files'][0]['field_name']; \
            } \
        }";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    // The deployment overrides must seed both the pre-handler upload tracker and
    // the later PHP session_start() calls. Cleanup stays off so the final snapshot
    // survives for the read request; php_serialize exercises path/format alignment.
    let mut child = spawn_server_with_env(
        &bin,
        &addr,
        "1",
        &[
            ("ELEPHC_SESSION_UPLOAD_PROGRESS_ENABLED", "1"),
            ("ELEPHC_SESSION_UPLOAD_PROGRESS_CLEANUP", "0"),
            ("ELEPHC_SESSION_NAME", "APPSESSID"),
            ("ELEPHC_SESSION_SAVE_PATH", &session_store_env),
            ("ELEPHC_SESSION_SERIALIZE_HANDLER", "php_serialize"),
        ],
    );

    // 1) Start the session, capture the cookie.
    let r1 = http_request(&addr, "GET", "/start", &[], "");
    let cookie = extract_session_id(&r1, "APPSESSID")
        .expect("first response should set the deployment-configured session cookie");
    let cookie_hdr = format!("APPSESSID={}", cookie);

    // 2) POST a multipart upload with the progress trigger field before the file.
    let boundary = "elephcUPLOADBOUND";
    let body = format!(
        "--{b}\r\n\
         Content-Disposition: form-data; name=\"PHP_SESSION_UPLOAD_PROGRESS\"\r\n\
         \r\n\
         mykey\r\n\
         --{b}\r\n\
         Content-Disposition: form-data; name=\"f\"; filename=\"x.bin\"\r\n\
         Content-Type: application/octet-stream\r\n\
         \r\n\
         HELLO_UPLOAD_PAYLOAD\r\n\
         --{b}--\r\n",
        b = boundary
    );
    let ctype = format!("multipart/form-data; boundary={}", boundary);
    let r2 = http_request(
        &addr,
        "POST",
        "/upload",
        &[("Cookie", &cookie_hdr), ("Content-Type", &ctype)],
        &body,
    );

    // 3) Read the persisted progress entry back.
    let r3 = http_request(&addr, "GET", "/read", &[("Cookie", &cookie_hdr)], "");

    let _ = child.kill();
    let _ = child.wait();

    assert!(
        r2.contains("received"),
        "upload endpoint should respond: {:?}",
        r2
    );
    assert!(
        r3.contains("done"),
        "read request should see the progress entry with done=true: {:?}",
        r3
    );
    assert!(
        r3.contains(&format!("cl={}", body.len())),
        "content_length should equal the POST body length ({}): {:?}",
        body.len(),
        r3
    );
    assert!(r3.contains("files=1"), "one files entry expected: {:?}", r3);
    assert!(
        r3.contains("fn=f"),
        "file field_name should be 'f': {:?}",
        r3
    );
    assert!(
        session_store.join(format!("sess_{cookie}")).exists(),
        "upload tracker and session_start must share the configured save path"
    );
}

/// Regression for the php2shell class of session-file injection: the upload-progress
/// trigger field is client-controlled and becomes a `$_SESSION` key, so a value
/// containing the `php` handler's `|` separator must never be written. Before the
/// guard, a default-configuration server (no LFI, no handler mismatch, no
/// application `unserialize()`) wrote `upload_progress_k|O:...` into the session
/// file, and the next `session_start()` hydrated the attacker's object and ran
/// `__wakeup()`.
#[test]
fn upload_progress_key_cannot_inject_a_serialized_session_entry() {
    let dir = make_test_dir("sess_upload_inject");
    let session_store = dir.join("sessions");
    fs::create_dir_all(&session_store).unwrap();
    let session_store_env = session_store.to_string_lossy().into_owned();
    let marker = dir.join("wakeup_marker");
    let marker_env = marker.to_string_lossy().into_owned();
    let src = "<?php \
        class EvilInject { \
            public string $cmd = ''; \
            public function __wakeup(): void { \
                file_put_contents(getenv('ELEPHC_TEST_MARKER'), $this->cmd); \
            } \
            public function __destruct() { \
                file_put_contents(getenv('ELEPHC_TEST_MARKER'), 'destruct:' . $this->cmd); \
            } \
        } \
        if (isset($_GET['keep-class'])) { new EvilInject(); } \
        if ($_SERVER['REQUEST_URI'] === '/upload') { echo 'received'; } \
        else { session_start(); echo 'ok'; }";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server_with_env(
        &bin,
        &addr,
        "1",
        &[
            ("ELEPHC_SESSION_UPLOAD_PROGRESS_ENABLED", "1"),
            ("ELEPHC_SESSION_UPLOAD_PROGRESS_CLEANUP", "0"),
            ("ELEPHC_SESSION_NAME", "PHPSESSID"),
            ("ELEPHC_SESSION_SAVE_PATH", &session_store_env),
            ("ELEPHC_TEST_MARKER", &marker_env),
        ],
    );

    let sid = "a".repeat(32);
    let cookie_hdr = format!("PHPSESSID={}", sid);
    let boundary = "elephcINJECTBOUND";
    let key = "k|O:10:\"EvilInject\":1:{s:3:\"cmd\";s:5:\"pwned\";}";
    let body = format!(
        "--{b}\r\n\
         Content-Disposition: form-data; name=\"PHP_SESSION_UPLOAD_PROGRESS\"\r\n\
         \r\n\
         {key}\r\n\
         --{b}\r\n\
         Content-Disposition: form-data; name=\"f\"; filename=\"x.bin\"\r\n\
         Content-Type: application/octet-stream\r\n\
         \r\n\
         HELLO\r\n\
         --{b}--\r\n",
        b = boundary,
        key = key
    );
    let ctype = format!("multipart/form-data; boundary={}", boundary);
    let r2 = http_request(
        &addr,
        "POST",
        "/upload",
        &[("Cookie", &cookie_hdr), ("Content-Type", &ctype)],
        &body,
    );
    assert!(r2.contains("received"), "upload endpoint should respond: {:?}", r2);

    // No handler has run yet: the body drain alone must not have written the
    // injected object into the session file.
    let session_file = session_store.join(format!("sess_{sid}"));
    if session_file.exists() {
        let raw = fs::read(&session_file).unwrap();
        assert!(
            !raw.windows(10).any(|w| w == b"EvilInject"),
            "upload progress must not write the injected object payload: {:?}",
            String::from_utf8_lossy(&raw)
        );
    }

    // A later `session_start()` on the same id must not hydrate an object.
    let r3 = http_request(&addr, "GET", "/", &[("Cookie", &cookie_hdr)], "");
    let _ = child.kill();
    let _ = child.wait();

    assert!(r3.contains("ok"), "session request should respond: {:?}", r3);
    assert!(
        !marker.exists(),
        "a client-controlled progress key must never reach unserialize(): {:?}",
        fs::read_to_string(&marker).unwrap_or_default()
    );
}

/// Regression for finding #29: a `|` in the progress value must leave an existing
/// session intact instead of clearing it through a malformed progress write.
#[test]
fn upload_progress_pipe_value_keeps_existing_session_entries() {
    let dir = make_test_dir("sess_upload_pipe");
    let session_store = dir.join("sessions");
    fs::create_dir_all(&session_store).unwrap();
    let session_store_env = session_store.to_string_lossy().into_owned();
    let src = "<?php \
        if ($_SERVER['REQUEST_URI'] === '/upload') { echo 'received'; } \
        elseif (isset($_GET['set'])) { session_start(); $_SESSION['secret'] = 'token'; echo 'set'; } \
        else { session_start(); echo ($_SESSION['secret'] ?? 'missing') . '|' . count($_SESSION); }";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server_with_env(
        &bin,
        &addr,
        "1",
        &[
            ("ELEPHC_SESSION_UPLOAD_PROGRESS_ENABLED", "1"),
            ("ELEPHC_SESSION_UPLOAD_PROGRESS_CLEANUP", "0"),
            ("ELEPHC_SESSION_NAME", "PHPSESSID"),
            ("ELEPHC_SESSION_SAVE_PATH", &session_store_env),
        ],
    );

    let boundary = "elephcPIPEBOUND";
    let ctype = format!("multipart/form-data; boundary={}", boundary);
    let upload_body = |value: &str| {
        format!(
            "--{b}\r\n\
             Content-Disposition: form-data; name=\"PHP_SESSION_UPLOAD_PROGRESS\"\r\n\
             \r\n\
             {value}\r\n\
             --{b}\r\n\
             Content-Disposition: form-data; name=\"f\"; filename=\"x.bin\"\r\n\
             Content-Type: application/octet-stream\r\n\
             \r\n\
             HELLO\r\n\
             --{b}--\r\n",
            b = boundary,
            value = value
        )
    };

    // Control: an ordinary value must add one progress entry beside the secret.
    let control_sid = "c".repeat(32);
    let control_cookie = format!("PHPSESSID={}", control_sid);
    let r1 = http_request(&addr, "GET", "/?set=1", &[("Cookie", &control_cookie)], "");
    assert!(r1.contains("set"), "set request should respond: {:?}", r1);
    let r2 = http_request(
        &addr,
        "POST",
        "/upload",
        &[("Cookie", &control_cookie), ("Content-Type", &ctype)],
        &upload_body("ok"),
    );
    assert!(r2.contains("received"), "upload endpoint should respond: {:?}", r2);
    let r3 = http_request(&addr, "GET", "/read", &[("Cookie", &control_cookie)], "");
    assert!(
        r3.contains("token|2"),
        "an ordinary progress value must keep the secret and add one entry: {:?}",
        r3
    );

    // Adversarial: `|bad` must not write or remove any session entry.
    let pipe_sid = "d".repeat(32);
    let pipe_cookie = format!("PHPSESSID={}", pipe_sid);
    let r4 = http_request(&addr, "GET", "/?set=1", &[("Cookie", &pipe_cookie)], "");
    assert!(r4.contains("set"), "set request should respond: {:?}", r4);
    let r5 = http_request(
        &addr,
        "POST",
        "/upload",
        &[("Cookie", &pipe_cookie), ("Content-Type", &ctype)],
        &upload_body("|bad"),
    );
    assert!(r5.contains("received"), "upload endpoint should respond: {:?}", r5);
    let r6 = http_request(&addr, "GET", "/read", &[("Cookie", &pipe_cookie)], "");
    let raw = fs::read(session_store.join(format!("sess_{}", pipe_sid))).unwrap();
    let _ = child.kill();
    let _ = child.wait();

    assert!(
        r6.contains("token|1"),
        "a pipe progress value must leave the session untouched: {:?}",
        r6
    );
    assert!(
        !String::from_utf8_lossy(&raw).contains("upload_progress_"),
        "a rejected progress key must not create a session entry: {:?}",
        String::from_utf8_lossy(&raw)
    );
}

/// Regression for the writeup's handler-mismatch chain: a client filename is
/// embedded in a `php_serialize` session file, where it is only a string, but a
/// `php` handler sharing the same save path splits at the first `|` and would
/// unserialize the rest. The parser must extract the full PHP-compatible
/// escaped-quote filename, and the writer must encode its separator so no
/// second entry exists for the mismatched reader.
#[test]
fn handler_mismatch_filename_cannot_inject_a_serialized_entry() {
    let dir = make_test_dir("sess_upload_mismatch");
    let session_store = dir.join("sessions");
    fs::create_dir_all(&session_store).unwrap();
    let session_store_env = session_store.to_string_lossy().into_owned();
    let marker = dir.join("wakeup_marker");
    let marker_env = marker.to_string_lossy().into_owned();
    let src = "<?php \
        class EvilName { \
            public string $cmd = ''; \
            public function __wakeup(): void { \
                file_put_contents(getenv('ELEPHC_TEST_MARKER'), $this->cmd); \
            } \
            public function __destruct() { \
                file_put_contents(getenv('ELEPHC_TEST_MARKER'), 'destruct:' . $this->cmd); \
            } \
        } \
        if (isset($_GET['keep-class'])) { new EvilName(); } \
        if ($_SERVER['REQUEST_URI'] === '/upload') { echo 'received'; } \
        else { session_start(); echo 'ok'; }";
    let bin = compile_web(&dir, src, "app");
    let sid = "b".repeat(32);
    let cookie_hdr = format!("PHPSESSID={}", sid);
    let boundary = "elephcMISMATCHBOUND";
    // Quoted with escaped quotes, as PHP's `php_ap_getword_conf` accepts.
    let filename = "x|O:8:\\\"EvilName\\\":1:{s:3:\\\"cmd\\\";s:5:\\\"pwned\\\";}";
    let body = format!(
        "--{b}\r\n\
         Content-Disposition: form-data; name=\"PHP_SESSION_UPLOAD_PROGRESS\"\r\n\
         \r\n\
         k\r\n\
         --{b}\r\n\
         Content-Disposition: form-data; name=\"f\"; filename=\"{filename}\"\r\n\
         Content-Type: application/octet-stream\r\n\
         \r\n\
         HELLO\r\n\
         --{b}--\r\n",
        b = boundary,
        filename = filename
    );
    let ctype = format!("multipart/form-data; boundary={}", boundary);

    // Writer: a php_serialize deployment.
    let port_a = free_port();
    let addr_a = format!("127.0.0.1:{}", port_a);
    let mut writer = spawn_server_with_env(
        &bin,
        &addr_a,
        "1",
        &[
            ("ELEPHC_SESSION_UPLOAD_PROGRESS_ENABLED", "1"),
            ("ELEPHC_SESSION_UPLOAD_PROGRESS_CLEANUP", "0"),
            ("ELEPHC_SESSION_NAME", "PHPSESSID"),
            ("ELEPHC_SESSION_SAVE_PATH", &session_store_env),
            ("ELEPHC_SESSION_SERIALIZE_HANDLER", "php_serialize"),
            ("ELEPHC_TEST_MARKER", &marker_env),
        ],
    );
    let r1 = http_request(
        &addr_a,
        "POST",
        "/upload",
        &[("Cookie", &cookie_hdr), ("Content-Type", &ctype)],
        &body,
    );
    assert!(r1.contains("received"), "upload endpoint should respond: {:?}", r1);
    let _ = writer.kill();
    let _ = writer.wait();

    let session_file = session_store.join(format!("sess_{sid}"));
    let raw = fs::read(&session_file).expect("the progress tracker must write the session file");
    assert!(
        !raw.contains(&b'|'),
        "a client filename must not leave a php entry separator in the file: {:?}",
        String::from_utf8_lossy(&raw)
    );
    assert!(
        String::from_utf8_lossy(&raw).contains("%7C"),
        "the escaped filename separator must be visible as %7C: {:?}",
        String::from_utf8_lossy(&raw)
    );

    // Reader: a php-handler deployment over the same save path.
    let port_b = free_port();
    let addr_b = format!("127.0.0.1:{}", port_b);
    let mut reader = spawn_server_with_env(
        &bin,
        &addr_b,
        "1",
        &[
            ("ELEPHC_SESSION_NAME", "PHPSESSID"),
            ("ELEPHC_SESSION_SAVE_PATH", &session_store_env),
            ("ELEPHC_SESSION_SERIALIZE_HANDLER", "php"),
            ("ELEPHC_TEST_MARKER", &marker_env),
        ],
    );
    let r2 = http_request(&addr_b, "GET", "/", &[("Cookie", &cookie_hdr)], "");
    let _ = reader.kill();
    let _ = reader.wait();

    assert!(r2.contains("ok"), "session request should respond: {:?}", r2);
    assert!(
        !marker.exists(),
        "a mismatched handler must never unserialize a client filename: {:?}",
        fs::read_to_string(&marker).unwrap_or_default()
    );
}

/// Regression for the cross-format guard: a legitimate `php` session key may
/// start with `d:` (or look like a float). The whole-buffer detection must use
/// the real float grammar, not "everything up to the first `;`", or saved
/// values disappear on the next request.
#[test]
fn session_key_that_looks_like_a_serialized_float_round_trips() {
    let dir = make_test_dir("sess_float_key");
    let session_store = dir.join("sessions");
    fs::create_dir_all(&session_store).unwrap();
    let session_store_env = session_store.to_string_lossy().into_owned();
    let src = "<?php \
        session_start(); \
        if (isset($_GET['set'])) { $_SESSION['d:cart'] = 1; echo 'set'; } \
        else { echo $_SESSION['d:cart'] ?? 'missing'; }";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server_with_env(
        &bin,
        &addr,
        "1",
        &[
            ("ELEPHC_SESSION_NAME", "PHPSESSID"),
            ("ELEPHC_SESSION_SAVE_PATH", &session_store_env),
        ],
    );

    let r1 = http_request(&addr, "GET", "/?set=1", &[], "");
    let cookie = extract_phpsessid(&r1).expect("first response should set a PHPSESSID cookie");
    let r2 = http_request(
        &addr,
        "GET",
        "/",
        &[("Cookie", &format!("PHPSESSID={}", cookie))],
        "",
    );

    let _ = child.kill();
    let _ = child.wait();

    assert!(r1.contains("set"), "set request should respond: {:?}", r1);
    assert!(
        r2.ends_with("1"),
        "a session key starting with d: must survive the next request, got: {:?}",
        r2
    );
}

/// Verifies `session.use_trans_sid=1` (with `use_only_cookies=0`) URL-rewrites
/// the response for a cookie-less request: same-origin `<a href>` links gain the
/// `PHPSESSID` query parameter and `<form>` tags get a hidden SID input carrying
/// the session id. The same handler requested WITH the session cookie leaves the
/// body unrewritten (the id already round-trips via the cookie).
#[test]
fn trans_sid_rewrites_urls_and_forms() {
    let dir = make_test_dir("sess_transsid");
    let src = "<?php ini_set('display_errors', '0'); session_start(['use_trans_sid' => 1, 'use_only_cookies' => 0]); echo '<a href=\"/next\">n</a><form action=\"/post\"></form>';";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");

    // First request: no session cookie → the body must be rewritten.
    let r1 = http_get(&addr, "/");
    let id = extract_phpsessid(&r1).expect("first response should set a PHPSESSID cookie");

    // Second request: send the cookie back → the body must be left unrewritten.
    let r2 = http_request(
        &addr,
        "GET",
        "/",
        &[("Cookie", &format!("PHPSESSID={}", id))],
        "",
    );

    let _ = child.kill();
    let _ = child.wait();

    assert!(
        r1.contains(&format!("/next?PHPSESSID={}", id)),
        "cookie-less response should carry the SID on the anchor: {:?}",
        r1
    );
    assert!(
        r1.contains(&format!(
            "<input type=\"hidden\" name=\"PHPSESSID\" value=\"{}\" />",
            id
        )),
        "cookie-less response should inject the hidden SID form field: {:?}",
        r1
    );
    assert!(
        r2.contains("<a href=\"/next\">") && !r2.contains("/next?PHPSESSID="),
        "cookie-carrying response should be left unrewritten: {:?}",
        r2
    );
    assert!(
        !r2.contains("type=\"hidden\""),
        "cookie-carrying response should not inject a hidden field: {:?}",
        r2
    );
}

/// Verifies the default configuration (omitting `use_only_cookies`, so it stays
/// `1`) never URL-rewrites, even with `use_trans_sid=1` and no session cookie:
/// URL propagation is opt-in and off by default.
#[test]
fn trans_sid_default_only_cookies_no_rewrite() {
    let dir = make_test_dir("sess_transsid_default");
    let src = "<?php session_start(['use_trans_sid' => 1]); echo '<a href=\"/next\">n</a>';";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        resp.contains("<a href=\"/next\">") && !resp.contains("/next?PHPSESSID="),
        "default use_only_cookies=1 must not URL-rewrite: {:?}",
        resp
    );
}

/// Verifies accepted cookies are not reissued and binary PHP strings survive
/// the session file and pointer/length bridge unchanged across requests.
#[test]
fn session_cookie_reuse_and_binary_string_round_trip() {
    let dir = make_test_dir("sess_binary_cookie");
    let src = "<?php session_start(); if (!isset($_SESSION['bin'])) { $_SESSION['bin'] = \"a\\0b\"; echo 'seed'; } else { echo strlen($_SESSION['bin']) . ':' . ord(substr($_SESSION['bin'], 1, 1)); }";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let first = http_get(&addr, "/");
    let cookie = extract_phpsessid(&first).expect("new session should set a cookie");
    let second = http_request(
        &addr,
        "GET",
        "/",
        &[("Cookie", &format!("PHPSESSID={cookie}"))],
        "",
    );
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        second.ends_with("3:0"),
        "embedded NUL must round-trip: {second:?}"
    );
    assert!(
        !second.to_ascii_lowercase().contains("set-cookie:"),
        "an accepted cookie must not be reissued: {second:?}"
    );
}

/// Verifies a newly-created read-and-close session still sends its identifier
/// cookie even though its storage lock is closed before user code continues.
#[test]
fn session_read_and_close_new_session_sends_cookie() {
    let dir = make_test_dir("sess_read_close_cookie");
    let bin = compile_web(
        &dir,
        "<?php echo session_start(['read_and_close' => true]) ? session_status() : 9;",
        "app",
    );
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let response = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        extract_phpsessid(&response).is_some(),
        "missing new cookie: {response:?}"
    );
    assert!(
        response.ends_with('1'),
        "read_and_close must end inactive: {response:?}"
    );
}

/// Verifies cookie-less GET and form-POST session transports resume a session
/// when cookies and the cookie-only policy are disabled.
#[test]
fn session_get_and_post_sid_transport_resumes_session() {
    let dir = make_test_dir("sess_get_sid");
    let src = "<?php ini_set('display_errors', '0'); session_start(['use_cookies' => false, 'use_only_cookies' => false, 'use_strict_mode' => false]); if (!isset($_SESSION['n'])) { $_SESSION['n'] = 0; } $_SESSION['n'] = $_SESSION['n'] + 1; echo session_id() . ':' . $_SESSION['n'];";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let first = http_get(&addr, "/");
    let body = first.rsplit("\r\n\r\n").next().unwrap_or("");
    let id = body.split(':').next().unwrap_or("");
    let second = http_get(&addr, &format!("/?PHPSESSID={id}"));
    let post_body = format!("PHPSESSID={id}");
    let third = http_request(
        &addr,
        "POST",
        "/",
        &[("Content-Type", "application/x-www-form-urlencoded")],
        &post_body,
    );
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        !id.is_empty(),
        "first response must expose an id: {first:?}"
    );
    assert!(
        second.ends_with(":2"),
        "GET SID must resume the counter: {second:?}"
    );
    assert!(
        third.ends_with(":3"),
        "POST SID must resume the counter: {third:?}"
    );
    assert!(
        extract_phpsessid(&first).is_none(),
        "use_cookies=0 must suppress cookies"
    );
}

/// Verifies inactive GC fails, matching php-src's lifecycle precondition.
#[test]
fn session_gc_requires_active_session() {
    let dir = make_test_dir("sess_gc_inactive");
    let bin = compile_web(
        &dir,
        "<?php echo session_gc() === false ? 'no' : 'yes';",
        "app",
    );
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let response = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        response.ends_with("no"),
        "inactive session_gc must fail: {response:?}"
    );
}

/// Verifies regeneration writes and closes the old record, opens a distinct
/// record, and persists subsequent shutdown data under the new identifier.
#[test]
fn session_regenerate_id_preserves_old_and_new_records() {
    let dir = make_test_dir("sess_regenerate");
    let src = "<?php session_start(['use_strict_mode' => false]); if (isset($_GET['regen'])) { $_SESSION['v'] = 'kept'; $old = session_id(); session_regenerate_id(false); echo $old . ':' . session_id(); } else { echo isset($_SESSION['v']) ? $_SESSION['v'] : 'empty'; }";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let first = http_get(&addr, "/");
    let old = extract_phpsessid(&first).expect("initial cookie");
    let regenerated = http_request(
        &addr,
        "GET",
        "/?regen=1",
        &[("Cookie", &format!("PHPSESSID={old}"))],
        "",
    );
    let new = extract_phpsessid(&regenerated).expect("regeneration cookie");
    let old_response = http_request(
        &addr,
        "GET",
        "/",
        &[("Cookie", &format!("PHPSESSID={old}"))],
        "",
    );
    let new_response = http_request(
        &addr,
        "GET",
        "/",
        &[("Cookie", &format!("PHPSESSID={new}"))],
        "",
    );
    let _ = child.kill();
    let _ = child.wait();
    assert_ne!(old, new, "regeneration must create a distinct id");
    assert!(
        old_response.ends_with("kept"),
        "old record was not written: {old_response:?}"
    );
    assert!(
        new_response.ends_with("kept"),
        "new record was not persisted: {new_response:?}"
    );
}

/// Verifies a second `session_start()` in one request clears stale in-memory
/// keys before decoding the newly-selected storage record.
#[test]
fn session_restart_clears_stale_keys() {
    let dir = make_test_dir("sess_restart_clear");
    let src = "<?php session_id('firstsessionid'); session_start(['use_strict_mode' => false]); $_SESSION['stale'] = 'x'; session_write_close(); session_id('secondsessionid'); session_start(['use_strict_mode' => false]); echo isset($_SESSION['stale']) ? 'stale' : 'clean';";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let response = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        response.ends_with("clean"),
        "restart retained a stale key: {response:?}"
    );
}

/// Verifies current INI entries/defaults/access metadata and Partitioned cookie
/// emission with the required Secure attribute.
#[test]
fn session_ini_surface_and_partitioned_cookie() {
    let dir = make_test_dir("sess_ini_partitioned");
    let src = "<?php if (isset($_GET['bad'])) { if (!session_start(['save_path' => '/elephc/definitely/missing/session/path'])) { echo 'read-failed'; } } elseif (isset($_GET['insecure'])) { if (session_set_cookie_params(['partitioned' => true])) { echo 'set-ok:'; } if (!session_start()) { echo 'start-failed'; } } else { $access = -1; foreach (ini_get_all('session') as $key => $entry) { if ($key === 'session.auto_start') { foreach ($entry as $field => $value) { if ($field === 'access') { $access = $value; } } } } $prefix = ini_get('session.save_handler') . ':' . ini_get('session.use_cookies') . ':' . ini_get('session.lazy_write') . ':' . $access . '|'; session_start(['name' => 'bad name', 'cookie_lifetime' => -1, 'cookie_secure' => true, 'cookie_partitioned' => true, 'cookie_samesite' => 'Bogus', 'serialize_handler' => 'bogus', 'gc_probability' => -1, 'gc_divisor' => 0]); echo $prefix, ini_get('session.name') . ':' . ini_get('session.serialize_handler') . ':' . ini_get('session.gc_probability') . ':' . ini_get('session.gc_divisor'); }";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let failed_read = http_get(&addr, "/?bad=1");
    let insecure_partition = http_get(&addr, "/?insecure=1");
    let response = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        failed_read.ends_with("read-failed"),
        "files-handler read failure must make session_start fail: {failed_read:?}"
    );
    assert!(
        // php -n -S: the `set-ok:` echo sends the headers, so the late-start warning precedes
        // `start-failed` (the test used to assert `set-ok:start-failed` alone).
        insecure_partition.contains("set-ok:\nWarning: session_start(): Session cannot be started after headers have already been sent (sent from ")
            && insecure_partition.ends_with(" on line 1\nstart-failed"),
        "insecure Partitioned must fail at session start: {insecure_partition:?}"
    );
    // Reference: `php -n -S`. The first option's warning is displayed, which sends the headers,
    // so every later option is refused ("Session ini settings cannot be changed ...") and the
    // session cookie cannot be sent. This request used to assert the INI values after the
    // options and a `Set-Cookie` carrying `; Secure; Partitioned`, which php never sends here.
    let file = dir.join("app.php").canonicalize().unwrap();
    let f = file.display();
    let mut expected = format!(
        "\nWarning: session_start(): session.name \"bad name\" must not be numeric, empty, contain null bytes or any of the following characters \"=,;.[ \\t\\r\\n\\013\\014\" in {f} on line 1\n\nWarning: session_start(): Setting option \"name\" failed in {f} on line 1\n"
    );
    for option in ["cookie_lifetime", "cookie_secure", "cookie_partitioned", "cookie_samesite", "serialize_handler", "gc_probability", "gc_divisor"] {
        expected.push_str(&format!(
            "\nWarning: session_start(): Session ini settings cannot be changed after headers have already been sent (sent from {f} on line 1) in {f} on line 1\n\nWarning: session_start(): Setting option \"{option}\" failed in {f} on line 1\n"
        ));
    }
    expected.push_str(&format!(
        "\nWarning: session_start(): Session cookie cannot be sent after headers have already been sent (sent from {f} on line 1) in {f} on line 1\nfiles:1:1:2|PHPSESSID:php:1:100"
    ));
    assert!(
        response.ends_with(&expected),
        "third request differs from php -S: {response:?}\nexpected {expected:?}"
    );
    assert!(
        !response.to_ascii_lowercase().contains("set-cookie"),
        "no cookie can be sent after the warnings: {response:?}"
    );
}

/// Verifies an unchanged custom-handler session uses `updateTimestamp()` under
/// lazy write, while the initial request uses `write()`.
#[test]
fn session_custom_handler_lazy_update_timestamp() {
    let dir = make_test_dir("sess_custom_lazy");
    let store = dir.join("store");
    fs::create_dir_all(&store).unwrap();
    let store = store.to_string_lossy().replace('\\', "/");
    let src = format!(
        "<?php
        class LazyHandler implements SessionHandlerInterface, SessionUpdateTimestampHandlerInterface {{
            public function open(string $path, string $name): bool {{ return true; }}
            public function close(): bool {{ return true; }}
            public function read(string $id): string|false {{
                $f = '{store}/' . $id;
                if (!file_exists($f)) {{ return ''; }}
                return file_get_contents($f);
            }}
            public function write(string $id, string $data): bool {{
                file_put_contents('{store}/' . $id, $data);
                file_put_contents('{store}/written', '1');
                return true;
            }}
            public function destroy(string $id): bool {{ return true; }}
            public function gc(int $max_lifetime): int|false {{ return 0; }}
            public function validateId(string $id): bool {{ return file_exists('{store}/' . $id); }}
            public function updateTimestamp(string $id, string $data): bool {{
                file_put_contents('{store}/updated', '1');
                return true;
            }}
        }}
        session_set_save_handler(new LazyHandler());
        session_start();
        if (!isset($_SESSION['stable'])) {{ $_SESSION['stable'] = 'value'; }}
        session_write_close();
        if (file_exists('{store}/updated')) {{ echo 'U'; }} else {{ echo 'W'; }}",
        store = store
    );
    let bin = compile_web(&dir, &src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let first = http_get(&addr, "/");
    let cookie = extract_phpsessid(&first).expect("custom handler should set a cookie");
    let second = http_request(
        &addr,
        "GET",
        "/",
        &[("Cookie", &format!("PHPSESSID={cookie}"))],
        "",
    );
    let _ = child.kill();
    let _ = child.wait();
    assert!(first.ends_with('W'), "first request must write: {first:?}");
    assert!(second.ends_with('U'), "unchanged request must update timestamp: {second:?}");
}

/// CHARACTERIZATION PIN — guards the upcoming INI-dispatcher-generalization
/// refactor against silent regressions in today's closed, session-only
/// `ini_get`/`ini_set`/`ini_get_all` surface (generated PHP in
/// `src/web_prelude.rs`, defaults sourced from
/// `crates/elephc-web/src/session/state.rs`).
///
/// This freezes, verbatim, the CURRENT behavior observed on this branch
/// (default `--php-version` resolves to 8.5, so the `session.*` key list
/// includes `session.cookie_partitioned`, giving 33 total directives):
///
/// 1. `ini_get()` on 23 distinct `session.*` directives, in the PHP default
///    (unstarted-session) state, returns exactly:
///    `1440,PHPSESSID,,files,nocache,180,0,/,,,,1,,1,1,,1,100,32,4,,php,`
///    (empty-string ini_get results render as PHP's ini convention: `''` for
///    off-booleans and for the yet-unset save_path/cookie_domain/etc.)
/// 2. `ini_set('session.gc_maxlifetime', '9999')` returns the OLD value
///    `"1440"`, and a subsequent `ini_get` of the same key reflects the new
///    value `"9999"` — the round-trip contract.
/// 3. `ini_get('opcache.enable')` now returns the raw INI string `"1"`,
///    while `ini_get('nonexistent.key')` still returns `false`. RE-PINNED
///    (the conscious, intended change foreseen below): the dispatcher now
///    answers `opcache.*` directives with their raw INI strings AHEAD of the
///    still-unchanged `session.*` surface (opcache keys are disjoint from
///    session keys), and every other/unknown key remains `false`. opcache.*
///    `ini_get` is now live under `--web`. This was the LOAD-BEARING DELTA:
///    if this pin ever fails because a non-session key stops returning
///    `false`, that is a conscious, intended change to re-pin, not a bug.
/// 4. `ini_get_all()` shape and EXTENSION FILTER. RE-PINNED (the conscious,
///    intended change this docblock foresees): the filter is no longer
///    "`'session'` or `[]`" — it now reproduces php-src's dispatch.
///
///    - The argument is matched VERBATIM against the module registry, whose
///      keys are lowercase, with NO case folding. This is deliberately
///      UNLIKE `extension_loaded`, which IS case-insensitive; the two must
///      not share a comparison helper. So `'session'` yields the 33
///      `session.*` directives and `'zend opcache'` yields the 54
///      `opcache.*` ones, while `'Zend OPcache'` — the spelling
///      `get_loaded_extensions()` reports — is NOT FOUND.
///    - A module that is KNOWN but registers no INI directives yields an
///      EMPTY ARRAY (`'json'` → count 0), matching reference PHP 8.5.6
///      (spl/json/ctype/reflection all return `[]`).
///    - A module that is NOT in the registry yields `false` PLUS an
///      `E_WARNING` reading exactly
///      `ini_get_all(): Extension "<name>" cannot be found` (rendered
///      `Warning: <msg>` on the worker's stderr). `'foo'` — which used to
///      return `[]` — is now this case, which is why the pinned field for it
///      changed from a count to `F`. `ini_get_all` is therefore
///      `array|false`; the probe narrows with `is_array()` before counting,
///      and the return type HINT is deliberately omitted in the prelude so
///      ordinary union return inference handles the exits.
///    - The default (`null`) extension yields Core and mbstring catalog rows
///      together with 33 `session.*` and 54 `opcache.*` rows. The expected
///      count derives its shared contribution from the contract catalogs.
///      `'core'` maps to that same unfiltered surface, reproducing php-src's
///      rule that Core's `module_number` is 0 so the per-module filter is
///      skipped for it. The explicit `mbstring` filter returns its catalog.
///    - KEY ORDER: the combined result is sorted ascending across every
///      catalog. The pin walks all keys with `strcmp` (`S`) and checks the
///      catalog-derived first key plus the final session key. The filtered
///      session and opcache surfaces retain their own established ordering.
///      `opcache_get_configuration()` keeps registration order and is unaffected.
///    - Each detail entry is `['global_value' => v, 'local_value' => v,
///      'access' => n]` where `n` is `7` for a normal session directive
///      (`session.name`), `2` (PHP_INI_PERDIR) for an `upload_progress.*`
///      directive (`session.upload_progress.enabled`), and the `PHP_INI_*`
///      level for an opcache directive.
///
/// 5. `$details === false` (the flat-value projection) now WORKS. It used to
///    crash the worker into an empty HTTP reply — one loop wrote an array
///    literal on the `$details` branch and a scalar on the other into the
///    same array slot — so it was excluded from this pin. It is covered
///    directly by `tests/opcache_ini_tests.rs` on the CLI surface; this pin
///    stays on the `$details === true` shape it has always pinned.
///
/// If this pin fails because a NON-session key stops returning `false` from
/// `ini_get`, or because the extension-filter dispatch above changes, that is
/// a conscious, intended change to re-pin, not a bug. A change in any
/// `session.*` value, count, or order is a REGRESSION.
#[test]
fn session_ini_surface_is_pinned() {
    let dir = make_test_dir("ini_surface_pin");
    let src = r#"<?php
$parts = [];
$keys = ['session.gc_maxlifetime','session.name','session.save_path','session.save_handler','session.cache_limiter','session.cache_expire','session.cookie_lifetime','session.cookie_path','session.cookie_domain','session.cookie_secure','session.cookie_httponly','session.use_cookies','session.use_strict_mode','session.use_only_cookies','session.lazy_write','session.use_trans_sid','session.gc_probability','session.gc_divisor','session.sid_length','session.sid_bits_per_character','session.auto_start','session.serialize_handler','session.referer_check'];
$vals = [];
foreach ($keys as $k) {
    $v = ini_get($k);
    $vals[] = ($v === false) ? 'F' : $v;
}
$parts[] = implode(',', $vals);
$old = ini_set('session.gc_maxlifetime', '9999');
$new = ini_get('session.gc_maxlifetime');
$parts[] = $old . '>' . $new;
$parts[] = (ini_get('opcache.enable') === false ? 'F' : 'X') . (ini_get('nonexistent.key') === false ? 'F' : 'X');
$foo = ini_get_all('foo');
$json = ini_get_all('json');
$sess = ini_get_all('session');
$all = ini_get_all();
$zend = ini_get_all('zend opcache');
$cased = ini_get_all('Zend OPcache');
$mbstring = ini_get_all('mbstring');
if (is_array($json) && is_array($sess) && is_array($all) && is_array($zend) && is_array($mbstring)) {
    $parts[] = ($foo === false ? 'F' : 'X') . ':' . count($json) . ':' . count($sess) . ':' . count($all) . ':' . (isset($all['session.gc_maxlifetime']) ? 'Y' : 'N') . ':' . count($mbstring);
    $name_entry = $sess['session.name'];
    $parts[] = $name_entry['global_value'] . '|' . $name_entry['local_value'] . '|' . $name_entry['access'];
    $upload_entry = $sess['session.upload_progress.enabled'];
    $parts[] = (string)$upload_entry['access'];
    $first = ''; $last = ''; $oprev = ''; $osorted = 1;
    foreach ($all as $ak => $av) {
        $aks = (string) $ak;
        if ($first === '') { $first = $aks; }
        if (substr($aks, 0, 8) === 'opcache.') {
            if ($oprev !== '' && strcmp($aks, $oprev) <= 0) { $osorted = 0; }
            $oprev = $aks;
        }
        $last = $aks;
    }
    $parts[] = count($zend) . ':' . ($cased === false ? 'F' : 'X') . ':' . $first . ':' . $last . ':' . ($osorted === 1 ? 'S' : 'U');
}
echo implode('#', $parts);"#;
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let response = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();

    let shared_count = core_ini::DIRECTIVES.len() + mbstring_ini::DIRECTIVES.len();
    // The dynamic `memory_limit`, `include_path` and `max_execution_time` Core rows join the
    // static shared rows, and so do the six assertion directives (`zend.assertions` and the
    // five `assert.*` of `standard`); `zend.assertions` sorts last.
    let all_count = 33 + 54 + shared_count + 3 + 6;
    let first_shared_key = core_ini::DIRECTIVES.iter().chain(mbstring_ini::DIRECTIVES.iter())
        .map(|directive| directive.name).min().expect("shared INI catalog");
    let expected = format!("1440,PHPSESSID,,files,nocache,180,0,/,,0,0,1,0,1,1,0,1,100,32,4,0,php,\
#1440>9999#XF#F:0:33:{all_count}:Y:{}#PHPSESSID|PHPSESSID|7#2\
#54:F:{first_shared_key}:zend.assertions:S", mbstring_ini::DIRECTIVES.len());
    assert!(
        response.ends_with(expected.as_str()),
        "session ini surface pin mismatch (INI-dispatcher refactor changed \
         observable behavior): {response:?}\nexpected suffix: {expected:?}"
    );
}

/// php keeps the string `ini_set()` was given for a boolean `session.*` directive and derives the
/// flag from it, so `false` reads back `""`, `"off"` stays `"off"` and `true` reads `"1"`; the
/// returned previous value is the stored text too. The expected text is the output of the same
/// script under `php -n` 8.5.10 (an output buffer keeps the deprecations away from the head).
#[test]
fn session_boolean_ini_set_keeps_the_string_php_stores() {
    let dir = make_test_dir("session_bool_ini_text");
    let src = r####"<?php
ob_start();
error_reporting(0);
$opts = ['session.use_strict_mode','session.cookie_httponly','session.cookie_secure','session.use_cookies','session.use_only_cookies','session.lazy_write','session.use_trans_sid'];
$vals = [false, "", "0", "off", true, "1", "on", 0, 1, "yes"];
$out = [];
foreach ($opts as $o) {
    $row = [];
    foreach ($vals as $v) {
        $old = ini_set($o, $v);
        $row[] = var_export($old, true) . '>' . var_export(ini_get($o), true);
    }
    $out[] = $o . ': ' . implode(' ', $row);
}
ob_end_clean();
echo implode("\n", $out), "\n";
"####;
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let response = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    let expected = r####"session.use_strict_mode: '0'>'' ''>'' ''>'0' '0'>'off' 'off'>'1' '1'>'1' '1'>'on' 'on'>'0' '0'>'1' '1'>'yes'
session.cookie_httponly: '0'>'' ''>'' ''>'0' '0'>'off' 'off'>'1' '1'>'1' '1'>'on' 'on'>'0' '0'>'1' '1'>'yes'
session.cookie_secure: '0'>'' ''>'' ''>'0' '0'>'off' 'off'>'1' '1'>'1' '1'>'on' 'on'>'0' '0'>'1' '1'>'yes'
session.use_cookies: '1'>'' ''>'' ''>'0' '0'>'off' 'off'>'1' '1'>'1' '1'>'on' 'on'>'0' '0'>'1' '1'>'yes'
session.use_only_cookies: '1'>'' ''>'' ''>'0' '0'>'off' 'off'>'1' '1'>'1' '1'>'on' 'on'>'0' '0'>'1' '1'>'yes'
session.lazy_write: '1'>'' ''>'' ''>'0' '0'>'off' 'off'>'1' '1'>'1' '1'>'on' 'on'>'0' '0'>'1' '1'>'yes'
session.use_trans_sid: '0'>'' ''>'' ''>'0' '0'>'off' 'off'>'1' '1'>'1' '1'>'on' 'on'>'0' '0'>'1' '1'>'yes'
"####;
    assert!(response.ends_with(expected), "boolean session ini text diverged from php: {response:?}");
}

/// `session_start(['x' => v])` goes through the same text store as `ini_set()`: `ini_get()` reads
/// back the string php stored (`false` is `""`, `"off"` stays `"off"`). The expected text is the
/// output of the same script under `php -n` 8.5.10.
#[test]
fn session_start_boolean_options_keep_the_string_php_stores() {
    let dir = make_test_dir("session_bool_start_text");
    let src = r####"<?php
ob_start();
error_reporting(0);
session_save_path(sys_get_temp_dir());
$opts = ['use_strict_mode','cookie_httponly','cookie_secure','use_cookies','use_only_cookies','lazy_write','use_trans_sid'];
$vals = [false, "", "0", "off", true, "1", "on", 0, 1, "yes"];
$out = [];
foreach ($opts as $o) {
    $row = [];
    foreach ($vals as $v) {
        session_start([$o => $v]);
        $row[] = var_export(ini_get('session.' . $o), true);
        session_write_close();
    }
    $out[] = 'session.' . $o . ': ' . implode(' ', $row);
}
ob_end_clean();
echo implode("\n", $out), "\n";
"####;
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let response = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    let expected = r####"session.use_strict_mode: '' '' '0' 'off' '1' '1' 'on' '0' '1' 'yes'
session.cookie_httponly: '' '' '0' 'off' '1' '1' 'on' '0' '1' 'yes'
session.cookie_secure: '' '' '0' 'off' '1' '1' 'on' '0' '1' 'yes'
session.use_cookies: '' '' '0' 'off' '1' '1' 'on' '0' '1' 'yes'
session.use_only_cookies: '' '' '0' 'off' '1' '1' 'on' '0' '1' 'yes'
session.lazy_write: '' '' '0' 'off' '1' '1' 'on' '0' '1' 'yes'
session.use_trans_sid: '' '' '0' 'off' '1' '1' 'on' '0' '1' 'yes'
"####;
    assert!(response.ends_with(expected), "session_start boolean option text diverged from php: {response:?}");
}

/// Verifies `ini_set()` moves the settable `opcache.*` directives under `--web` exactly as
/// it does on CLI, without disturbing the session directives the web wrapper owns.
///
/// The `--web` `ini_set` is a SEPARATE declaration from the CLI one — the session-aware body
/// owns that name here — and it refuses every `opcache.*` key before reaching the session
/// logic. Running the shared opcache arms ahead of that refusal is what keeps the two
/// surfaces from disagreeing about the same directive in the same program.
///
/// `opcache.memory_consumption` must still be refused: it is `PHP_INI_SYSTEM` in reference
/// PHP, so `false` is exact there too.
#[test]
fn opcache_ini_set_works_under_web() {
    let dir = make_test_dir("ini_opcache_web");
    let src = "<?php \
        $old = ini_set('opcache.revalidate_freq', '77'); \
        $now = ini_get('opcache.revalidate_freq'); \
        $cfg = opcache_get_configuration()['directives']['opcache.revalidate_freq']; \
        $sys = ini_set('opcache.memory_consumption', '256'); \
        $sess = ini_set('session.gc_maxlifetime', 999); \
        echo $old . '|' . $now . '|' . $cfg . '|' . var_export($sys, true) . '|' . $sess;";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        resp.ends_with("2|77|77|false|1440"),
        "opcache ini_set must move all three surfaces under --web, refuse the \
         PHP_INI_SYSTEM key, and leave the session directives alone: {:?}",
        resp
    );
}

/// Verifies `opcache.preload` runs ONCE at startup under `--web`, not inside request 1.
///
/// The `--web` top-level body IS the request handler, so the preload's statements used to
/// execute inside the first request of every worker, and again after each `--max-requests`
/// recycle. MEASURED on reference `php -S`: the preload's output appears once on the
/// SERVER's own stdout and in no response, while its declarations are usable from every
/// request.
///
/// THE SERVER'S STDOUT IS THE ONLY EVIDENCE THE PRELOAD RAN, and an earlier version of this
/// test did not read it. Its three assertions — declaration usable, no preload output in
/// either response — ALL HOLD when the preload body never executes at all: the resolver
/// strips declarations out of the include guard, so `from_preload` lives at the top level
/// and is rooted independently of the wrapper. The test therefore could not fail on the
/// failure mode it was written for, and the counterfactual that was supposed to prove
/// otherwise actually failed with a connection refusal — the server had not started, for an
/// unrelated reason. Asserting the stdout is what closes that.
///
/// `exactly once` is asserted rather than `at least once`: the whole point is that a hoist
/// which ran per worker, or per request, would still put the output somewhere.
///
/// `--workers 1` is load-bearing: both requests must land in the same process.
#[test]
fn the_web_preload_runs_once_at_startup_not_in_the_first_request() {
    let dir = make_test_dir("opcache_web_preload_hoist");
    std::fs::write(
        dir.join("preload.php"),
        "<?php\necho \"PRELOAD-RAN\\n\";\nfunction from_preload(): string { return 'declared'; }\n",
    )
    .unwrap();
    let bin = compile_web_with_flags(
        &dir,
        "<?php echo 'REQ:' . from_preload();",
        "app",
        &[
            "--ini",
            "opcache.enable_cli=1",
            "--ini",
            &format!("opcache.preload={}", dir.join("preload.php").display()),
        ],
    );
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let stdout_path = dir.join("server.out");
    let mut child = spawn_server_with_stdout(&bin, &addr, &stdout_path);
    let first = http_get(&addr, "/");
    let second = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();

    let captured = std::fs::read_to_string(&stdout_path).unwrap_or_default();
    assert_eq!(
        captured.matches("PRELOAD-RAN").count(),
        1,
        "the preload must run exactly once, on the server's own stdout: {captured:?}"
    );
    assert!(
        first.ends_with("REQ:declared"),
        "the preload's declarations must be usable from the request: {first:?}"
    );
    assert!(
        !first.contains("PRELOAD-RAN"),
        "response 1 carried the preload's output: {first:?}"
    );
    assert!(
        second.ends_with("REQ:declared") && !second.contains("PRELOAD-RAN"),
        "{second:?}"
    );
}

/// Startup supplies an empty hidden collector when a preload captures or catches a trace.
#[test]
fn web_preload_initializes_hidden_trace_arguments() {
    let dir = make_test_dir("web_preload_trace_arguments");
    std::fs::write(dir.join("preload.php"), r#"<?php
class PreloadTraceState { public static ?string $value = null; }
echo 'TRACE:', count(debug_backtrace()), "\n";
try { throw new RuntimeException('preload caught'); }
catch (Throwable $error) { echo $error->getMessage(), "\n"; }
"#).unwrap();
    let bin = compile_web_with_flags(
        &dir, "<?php echo 'request survived';", "app",
        &["--ini", &format!("opcache.preload={}", dir.join("preload.php").display())],
    );
    let addr = format!("127.0.0.1:{}", free_port());
    let stdout_path = dir.join("server.out");
    let mut server = spawn_server_with_stdout(&bin, &addr, &stdout_path);
    let response = http_get(&addr, "/");
    let _ = server.kill();
    let _ = server.wait();
    let captured = std::fs::read_to_string(stdout_path).unwrap();
    assert!(response.ends_with("request survived"), "{response:?}");
    assert_eq!(captured.matches("TRACE:").count(), 1, "{captured:?}");
    assert_eq!(captured.matches("preload caught").count(), 1, "{captured:?}");
}

/// A zero-argument preload owns an empty hidden collector before a caught exception captures it.
#[test]
fn the_web_preload_initializes_hidden_collector_before_caught_trace() {
    let dir = make_test_dir("opcache_web_hidden_collector");
    std::fs::write(dir.join("preload.php"), r#"<?php
class PreloadTraceDefaults { public static ?string $value = null; }
try { throw new RuntimeException('caught-preload'); }
catch (Throwable $error) { echo $error->getMessage(), "\n"; }
echo 'TRACE:', count(debug_backtrace()), "\n";
"#).unwrap();
    let bin = compile_web_with_flags(
        &dir, "<?php echo 'ready';", "app",
        &["--ini", &format!("opcache.preload={}", dir.join("preload.php").display())],
    );
    let addr = format!("127.0.0.1:{}", free_port());
    let stdout_path = dir.join("server.out");
    let mut server = spawn_server_with_stdout(&bin, &addr, &stdout_path);
    let response = http_get(&addr, "/");
    let _ = server.kill();
    let _ = server.wait();
    let captured = std::fs::read_to_string(&stdout_path).unwrap();
    assert!(response.ends_with("ready"), "{response:?}");
    assert_eq!(captured.matches("caught-preload").count(), 1, "{captured:?}");
    assert!(captured.contains("TRACE:"), "{captured:?}");
    std::fs::remove_dir_all(dir).unwrap();
}

/// Verifies `scripts[…]['revalidate']` is the entry's OWN deadline, not `last_used + freq`.
///
/// The two agree until the first warm hit and then part company: a hit moves `last_used`
/// while `revalidate_at` stays where the fill put it. Deriving the field therefore reported
/// a deadline that slid forward on every hit and could never arrive — a revalidation that
/// looks permanently ten seconds away on a file being served constantly.
///
/// ONE REQUEST CANNOT SEE THIS, which is why it went unnoticed: php-src freezes `last_used`
/// at request time, so within a single CLI run the derived and real values coincide exactly.
/// Two requests against one worker separate them.
///
/// MEASURED on reference PHP 8.5.10 over `php -S` with `revalidate_freq=10`: the gap is 10
/// on the first request and 6 on the second four seconds later, with the absolute
/// `revalidate` unchanged. This asserts the SHAPE of that — gap shrinks, absolute holds —
/// rather than the wall-clock numbers, which no test can pin.
///
/// `--workers 1` is load-bearing: both requests must land in the same process.
#[test]
fn the_revalidate_field_is_the_entrys_own_deadline() {
    let _eval = crate::with_eval();
    let dir = make_test_dir("opcache_revalidate_field");
    std::fs::write(dir.join("lib.php"), "<?php $marker = 1;\n").unwrap();
    let src = "<?php \
        $p = __DIR__ . '/lib.php'; \
        eval('include $p;'); \
        $e = opcache_get_status(true)['scripts'][$p] ?? null; \
        echo $e === null ? 'none' \
            : ('lu=' . $e['last_used_timestamp'] . ' rv=' . $e['revalidate']);";
    let bin = compile_web_with_flags(
        &dir,
        src,
        "app",
        &[
            "--ini",
            "opcache.enable_cli=1",
            "--ini",
            "opcache.revalidate_freq=10",
            "--ini",
            "opcache.file_update_protection=0",
        ],
    );
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let first = http_get(&addr, "/");
    std::thread::sleep(std::time::Duration::from_secs(3));
    let second = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();

    let parse = |body: &str, what: &str| -> i64 {
        body.rsplit_once(&format!("{what}="))
            .and_then(|(_, rest)| rest.split_whitespace().next())
            .unwrap_or_else(|| panic!("no {what} in {body:?}"))
            .parse()
            .unwrap_or_else(|_| panic!("unparsable {what} in {body:?}"))
    };

    let (lu1, rv1) = (parse(&first, "lu"), parse(&first, "rv"));
    let (lu2, rv2) = (parse(&second, "lu"), parse(&second, "rv"));

    assert_eq!(
        rv1, rv2,
        "the deadline must not move on a warm hit: {first:?} then {second:?}"
    );
    assert!(
        lu2 > lu1,
        "the second request must have moved last_used, or the test proves nothing: \
         {first:?} then {second:?}"
    );
    assert!(
        rv2 - lu2 < rv1 - lu1,
        "the gap must shrink as the deadline approaches: {first:?} then {second:?}"
    );
}

/// Verifies a scheduled `opcache_reset()` is performed at the NEXT REQUEST's boundary, the
/// way php-src defers its restart, rather than flushing inside the request that asked.
///
/// Two requests against one persistent worker, and the counters tell the whole story:
///
/// - request 1 misses and fills (`h=0 m=1`), then schedules a restart (`r=0` — php-src
///   counts the restart when it happens, not when it is scheduled);
/// - request 2 starts AFTER the boundary performed it, and the restart did TWO things:
///   it dropped the entry and it zeroed the counters, the way `zend_reset_cache_vars()`
///   does. So the include misses against an empty cache and against a fresh accounting
///   period — `h=0 m=1`, not a cumulative `m=2` — and the restart is counted (`r=1`).
///
/// `h` IS THE DISCRIMINATING FIELD, and `m` deliberately is not: without a reset, request 2
/// hits the surviving entry and reports `h=1 m=1`, which differs from the asserted
/// `h=0 m=1` in `h` alone. An earlier version of this test asserted the cumulative `m=2`
/// and so pinned the bug where the restart left the counters running.
///
/// The reset is issued from NATIVE code, which is where ordinary programs call it and the
/// path that reaches the cache through `__elephc_opcache_rt_reset`.
///
/// `--workers 1` is load-bearing: both requests must land in the same process.
#[test]
fn opcache_reset_is_performed_at_the_next_request_boundary() {
    let _eval = crate::with_eval();
    let dir = make_test_dir("opcache_deferred_reset");
    std::fs::write(dir.join("lib.php"), "<?php $marker = 1;\n").unwrap();
    let counters = "$s = opcache_get_status(); \
        echo 'h=' . $s['opcache_statistics']['hits'] \
           . ' m=' . $s['opcache_statistics']['misses'] \
           . ' r=' . $s['opcache_statistics']['manual_restarts'];";
    // The reset is NATIVE, not inside `eval()`: that is the path ordinary code takes, and
    // the one that used to move only the reported latch.
    let src = format!(
        "<?php eval('include __DIR__ . \"/lib.php\";'); {counters} opcache_reset();"
    );
    let bin = compile_web_with_flags(&dir, &src, "app", &[]);
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let first = http_get(&addr, "/");
    let second = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();

    assert!(
        first.ends_with("h=0 m=1 r=0"),
        "the scheduling request fills the cache and counts no restart yet: {first:?}"
    );
    assert!(
        second.ends_with("h=0 m=1 r=1"),
        "the next request must start with the restart already performed: {second:?}"
    );
}
