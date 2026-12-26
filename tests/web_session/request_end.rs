//! Purpose:
//! Checks when a session is saved at the end of a request, and what a handler may do then.
//!
//! Called from:
//! - `tests/web_session_tests.rs` through Rust's integration test harness.
//!
//! Key details:
//! - PHP runs the shutdown functions, saves the session of a registered handler, runs the
//!   destructors, then saves a session that is still open.
//! - The expected bodies come from `php -S`.

use super::*;

/// Compiles `source`, sends the requests of `paths` to one worker, and returns the bodies.
fn bodies(label: &str, source: &str, paths: &[&str]) -> Vec<String> {
    responses(label, source, paths).into_iter().map(|(_, body)| body).collect()
}

/// Compiles `source`, sends the requests of `paths` to one worker, and returns the status and the
/// body of each response, or a zero status when the worker gave none.
fn responses(label: &str, source: &str, paths: &[&str]) -> Vec<(u16, String)> {
    let dir = make_test_dir(label);
    let bin = compile_web(&dir, source, "app");
    let addr = format!("127.0.0.1:{}", free_port());
    let mut child = spawn_server_with_env(&bin, &addr, "1", &[("TMPDIR", dir.to_str().unwrap())]);
    let responses = paths
        .iter()
        .map(|path| {
            let response = http_get(&addr, path);
            let status = response.split(' ').nth(1).and_then(|code| code.parse().ok()).unwrap_or(0);
            let body = response.split_once("\r\n\r\n").map_or("", |(_, body)| body);
            (status, body.to_string())
        })
        .collect();
    let _ = child.kill();
    let _ = child.wait();
    responses
}

/// Verifies shutdown functions and destructors still find the session open and change what is
/// stored, also after `exit()`.
#[test]
fn a_session_is_saved_after_shutdown_functions_and_destructors() {
    let source = r#"<?php
class Closer { function __destruct() { $_SESSION['d'] = 1; echo "D"; } }
session_id('requestend'); session_start(); echo json_encode($_SESSION), "\n";
$closer = new Closer;
$_SESSION['n'] = ($_SESSION['n'] ?? 0) + 1;
register_shutdown_function(function () { $_SESSION['s'] = 1; echo "S", session_status(); });
if (isset($_GET['exit'])) { exit("exit"); }
echo "end";
"#;
    assert_eq!(
        bodies("session_request_end", source, &["/", "/?exit=1", "/"]),
        [
            "[]\nendS2D",
            "{\"n\":1,\"s\":1,\"d\":1}\nexitS2D",
            "{\"n\":2,\"s\":1,\"d\":1}\nendS2D",
        ],
    );
}

/// Verifies a registered handler writes after the shutdown functions and before the destructors,
/// and that an `exit()` or an exception inside it does not lose the output or the worker.
#[test]
fn a_handler_writes_after_the_shutdown_functions() {
    let source = r#"<?php
class Handler implements SessionHandlerInterface {
    public string $mode = '';
    function open(string $path, string $name): bool { return true; }
    function close(): bool { echo "[close]"; return true; }
    function read(string $id): string|false { return ''; }
    function write(string $id, string $data): bool {
        echo "[write $data]";
        if ($this->mode === 'exit') { exit("bye"); }
        if ($this->mode === 'throw') { throw new Exception("no"); }
        return true;
    }
    function destroy(string $id): bool { return true; }
    function gc(int $lifetime): int|false { return 0; }
    function __destruct() { echo "[gone]"; }
}
class Last { function __destruct() { echo "[last]"; } }
ob_start();
$handler = new Handler; $handler->mode = $_GET['mode'] ?? '';
session_set_save_handler($handler, !isset($_GET['manual']));
$last = new Last;
session_start(); $_SESSION['a'] = 1;
register_shutdown_function(function () { $_SESSION['b'] = 2; echo "[shutdown]"; });
echo "[body]";
"#;
    assert_eq!(
        bodies("session_handler_end", source, &["/", "/?mode=exit", "/?mode=throw", "/?manual=1", "/"]),
        [
            "[body][shutdown][write a|i:1;b|i:2;][close][last][gone]",
            "[body][shutdown][write a|i:1;b|i:2;]bye[last][gone]",
            "[body][shutdown][write a|i:1;b|i:2;][last][gone]",
            "[body][shutdown][last][write a|i:1;b|i:2;][close][gone]",
            "[body][shutdown][write a|i:1;b|i:2;][close][last][gone]",
        ],
    );
}

/// Verifies an exception that escapes a shutdown function ends as PHP's uncaught exception of a
/// request: the output, the session and the worker survive, and the response is a 500 unless the
/// registered handler answers it, in which case the remaining functions still run.
#[test]
fn an_exception_in_a_shutdown_function_keeps_the_session_and_the_worker() {
    let source = r#"<?php
class Closer { function __destruct() { echo "[gone]"; } }
class Handler extends SessionHandler {
    function write(string $id, string $data): bool { echo "[write]"; return parent::write($id, $data); }
}
ob_start();
if (isset($_GET['own'])) { session_set_save_handler(new Handler); }
session_id('shutdownthrow'); session_start(); $_SESSION['n'] = ($_SESSION['n'] ?? 0) + 1;
$closer = new Closer;
$mode = $_GET['mode'] ?? '';
if ($mode === 'handled') { set_exception_handler(function ($e) { echo "[handled ", $e->getMessage(), "]"; }); }
if ($mode === 'again') { set_exception_handler(function ($e) { echo "[handled]"; throw new Exception('again'); }); }
if ($mode === 'exit') { set_exception_handler(function ($e) { echo "[handled]"; exit("bye"); }); }
register_shutdown_function(function () { echo "[one]"; $_SESSION['s'] = 1; throw new Exception('late'); });
register_shutdown_function(function () { echo "[two]"; throw new Exception('later'); });
register_shutdown_function(function () { echo "[three]"; });
echo $_SESSION['n'];
"#;
    assert_eq!(
        responses(
            "session_shutdown_throw",
            source,
            &["/", "/?mode=handled", "/?mode=again", "/?mode=exit", "/?own=1", "/?own=1&mode=handled", "/"],
        ),
        [
            (500, "1[one][gone]"),
            (200, "2[one][handled late][two][handled later][three][gone]"),
            (500, "3[one][handled][gone]"),
            (200, "4[one][handled]bye[gone]"),
            (500, "5[one][gone][write]"),
            (200, "6[one][handled late][two][handled later][three][write][gone]"),
            (500, "7[one][gone]"),
        ]
        .map(|(status, body)| (status, body.to_string())),
    );
}

/// Verifies an exception that escapes a destructor of the request's end, or a second one after the
/// handler answered the body's, neither loses the session nor ends the worker.
#[test]
fn an_exception_in_a_destructor_keeps_the_session_and_the_worker() {
    let source = r#"<?php
class Closer { function __destruct() { echo "[gone]"; throw new Exception('late'); } }
ob_start();
session_id('destructorthrow'); session_start(); $_SESSION['n'] = ($_SESSION['n'] ?? 0) + 1;
if (isset($_GET['handled'])) { set_exception_handler(function ($e) { echo "[handled ", $e->getMessage(), "]"; }); }
$closer = new Closer;
echo $_SESSION['n'];
if (isset($_GET['body'])) { throw new Exception('body'); }
"#;
    assert_eq!(
        responses("session_destructor_throw", source, &["/", "/?handled=1", "/?handled=1&body=1", "/"]),
        [
            (500, "1[gone]"),
            (200, "2[gone][handled late]"),
            (200, "3[handled body][gone][handled late]"),
            (500, "4[gone]"),
        ]
        .map(|(status, body)| (status, body.to_string())),
    );
}
