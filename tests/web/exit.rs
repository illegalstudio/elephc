//! Purpose:
//! End-to-end tests for `exit()` / `die()` in a `--web` handler: the request ends, the worker
//! does not, in the default worker mode and in both isolated modes.
//!
//! Called from:
//! - `tests/web_tests.rs` through Rust's integration test harness.
//!
//! Key details:
//! - One router program per mode serves every scenario by path, so a mode costs one compile.
//! - Every expected status, header and body below was captured from `php -S` (php 8.5.10)
//!   running the same scenario as its own script.
//! - A scenario that exits is always followed by a plain request on the same server, which
//!   proves the worker (or handler child) kept serving.

use super::*;

/// The router: each `case` is one php-verified scenario.
const EXIT_ROUTER: &str = r#"<?php
class D { public function __destruct() { echo "[dtor]"; } }
class DX { public function __destruct() { echo "[dtor]"; exit("E"); } }
class A { public function m() { echo "m;"; exit("bye"); } }
function f() { echo "in f;"; exit("bye"); }
function g() { yield 1; echo "g;"; exit("bye"); }
function dtor_local() { $d = new D; exit("x"); }
function inner() { try { exit("x"); } catch (Throwable $t) { echo "[cb]"; } finally { echo "[fb]"; } }
function outer() { try { inner(); } catch (Throwable $t) { echo "[ca]"; } finally { echo "[fa]"; } }
function shut_deep() { try { echo "deep;"; exit("E"); } catch (Throwable $t) { echo "[c]"; } finally { echo "[f]"; } }
function hold() { static $o; $o = new DX; }
function fin_return() { try { exit("x"); } finally { return 5; } }
$path = parse_url($_SERVER['REQUEST_URI'], PHP_URL_PATH);
switch ($path) {
    case '/a': echo "a"; exit;
    case '/loc': header('Location: /x'); exit;
    case '/gone': http_response_code(404); exit("gone");
    case '/int3': echo "x"; exit(3);
    case '/die': die("msg");
    case '/fn': f(); echo "after"; break;
    case '/meth': (new A)->m(); echo "after"; break;
    case '/clos': $c = function () { echo "c;"; exit("bye"); }; $c(); echo "after"; break;
    case '/gen': foreach (g() as $v) { echo $v; } echo "after"; break;
    case '/fin': try { echo "t;"; exit("x"); } finally { echo "FINALLY"; }
    case '/catchall': try { echo "t;"; exit("x"); } catch (Throwable $e) { echo "CAUGHT"; } finally { echo "FINALLY"; }
    case '/nested': outer(); echo "after"; break;
    case '/finret': fin_return(); echo "after"; break;
    case '/ob': ob_start(); echo "buffered;"; exit("x");
    case '/obcb': ob_start(fn($b) => strtoupper($b)); echo "buffered;"; exit("x");
    case '/obplain': ob_start(); echo "left open"; break;
    case '/dtor': $d = new D; echo "a;"; exit("x");
    case '/dtorlocal': dtor_local(); echo "after"; break;
    case '/dtorexit': $d = new DX; $e = new DX; echo "a;"; break;
    case '/obdtor': ob_start(function ($b) { return "<" . $b . ">"; }); echo "in;"; $d = new D; exit("x");
    case '/hdrs': header('X-A: 1'); setcookie('c', 'v'); echo "a"; exit(0);
    case '/tern': echo "a"; $x = 5 > 3 ? exit("tern") : 1; echo "no";
    case '/amap': array_map(function ($x) { echo "m$x;"; if ($x == 2) { exit("E"); } }, [1, 2, 3]); echo "after"; break;
    case '/usort': $a = [3, 1, 2]; usort($a, function ($x, $y) { echo "cmp;"; exit("E"); }); echo "after"; break;
    case '/fiber':
        $fb = new Fiber(function () { echo "f1;"; Fiber::suspend(1); echo "f2;"; exit("E"); });
        $fb->start(); echo "m;";
        try { $fb->resume(); } catch (Throwable $t) { echo "CAUGHT"; } finally { echo "FIN"; }
        echo "after"; break;
    case '/sess': session_start(); $_SESSION['n'] = ($_SESSION['n'] ?? 0) + 1; echo "n=" . $_SESSION['n']; exit;
    case '/shutexit': echo "m;"; register_shutdown_function(function () { echo "s1;"; }); register_shutdown_function(function () { echo "s2;"; exit("E"); }); register_shutdown_function(function () { echo "s3;"; }); break;
    case '/shutdeep': echo "m;"; register_shutdown_function(function () { try { shut_deep(); } finally { echo "[outer]"; } }); register_shutdown_function(function () { echo "s3;"; }); break;
    case '/shutdtor': $d = new D; echo "m;"; register_shutdown_function(function () { echo "s;"; exit("E"); }); break;
    case '/shutob': ob_start(); echo "m;"; register_shutdown_function(function () { echo "s;"; exit("E"); }); break;
    case '/dxob': ob_start(); echo 'before;'; $d = new DX; break;
    case '/dxob2': ob_start(); echo 'o1;'; ob_start(); echo 'o2;'; $d = new DX; break;
    case '/dxobcb': ob_start(function ($b) { return "<" . $b . ">"; }); echo 'in;'; $d = new DX; break;
    case '/dxeval': ob_start(); echo 'm;'; $e = eval('return new DX;'); break;
    case '/dxglobal': ob_start(); echo "m;"; register_shutdown_function(function () { echo "s;"; $GLOBALS['g'] = new DX; }); break;
    case '/dxstatic': ob_start(); echo "m;"; hold(); break;
    case '/pid': echo getmypid(); exit;
    case '/boom': throw new Exception('kaboom');
    default: echo "plain";
}
"#;

/// One scenario: path, expected status line, a header that must be present (or empty), body.
type Case = (&'static str, &'static str, &'static str, &'static str);

/// The scenarios, with the status, header and body php produced for each.
const CASES: &[Case] = &[
    ("/a", "200", "", "a"),
    ("/loc", "302", "Location: /x", ""),
    ("/gone", "404", "", "gone"),
    ("/int3", "200", "", "x"),
    ("/die", "200", "", "msg"),
    ("/fn", "200", "", "in f;bye"),
    ("/meth", "200", "", "m;bye"),
    ("/clos", "200", "", "c;bye"),
    ("/gen", "200", "", "1g;bye"),
    ("/fin", "200", "", "t;x"),
    ("/catchall", "200", "", "t;x"),
    ("/nested", "200", "", "x"),
    ("/finret", "200", "", "x"),
    ("/ob", "200", "", "buffered;x"),
    ("/obcb", "200", "", "BUFFERED;X"),
    ("/obplain", "200", "", "left open"),
    ("/dtor", "200", "", "a;x[dtor]"),
    ("/dtorlocal", "200", "", "x[dtor]"),
    ("/dtorexit", "200", "", "a;[dtor]E"),
    ("/obdtor", "200", "", "<in;x[dtor]>"),
    ("/hdrs", "200", "X-A: 1", "a"),
    ("/tern", "200", "", "atern"),
    ("/amap", "200", "", "m1;m2;E"),
    ("/usort", "200", "", "cmp;E"),
    ("/fiber", "200", "", "f1;m;f2;E"),
    // exit() inside a shutdown function ends the request: the later callbacks are skipped, no
    // catch or finally runs, and the worker survives (php 8.5.10 -S output).
    ("/shutexit", "200", "", "m;s1;s2;E"),
    ("/shutdeep", "200", "", "m;deep;E"),
    ("/shutdtor", "200", "", "m;s;E[dtor]"),
    ("/shutob", "200", "", "m;s;E"),
    // A destructor's exit() at request end keeps the buffered output and ends the request: each
    // scenario holds one exiting object so php's destruction order cannot matter. A global or
    // static local released at request end behaves the same (and the next request is still served).
    ("/dxob", "200", "", "before;[dtor]E"),
    ("/dxob2", "200", "", "o1;o2;[dtor]E"),
    ("/dxobcb", "200", "", "<in;[dtor]E>"),
    ("/dxeval", "200", "", "m;[dtor]E"),
    ("/dxglobal", "200", "", "m;s;[dtor]E"),
    ("/dxstatic", "200", "", "m;[dtor]E"),
];

/// Asserts every scenario against one running server, with a plain request after each.
fn assert_exit_cases(addr: &str, mode: &str) {
    for (path, status, header, body) in CASES {
        let response = http_request(addr, "GET", path, &[], "");
        assert!(
            response.starts_with(&format!("HTTP/1.1 {status}")),
            "{mode} {path}: status: {response:?}"
        );
        if !header.is_empty() {
            assert!(
                response.to_ascii_lowercase().contains(&header.to_ascii_lowercase()),
                "{mode} {path}: header {header}: {response:?}"
            );
        }
        assert_eq!(raw_response_body(&response), *body, "{mode} {path}: body: {response:?}");
        let next = http_request(addr, "GET", "/plain", &[], "");
        assert_eq!(raw_response_body(&next), "plain", "{mode} {path}: next request: {next:?}");
    }
    let session_first = http_request(addr, "GET", "/sess", &[], "");
    let cookie = session_first
        .lines()
        .find_map(|line| line.to_ascii_lowercase().starts_with("set-cookie: ").then(|| &line[12..]))
        .and_then(|value| value.split(';').next())
        .unwrap_or_else(|| panic!("{mode}: no session cookie: {session_first:?}"))
        .to_string();
    assert_eq!(raw_response_body(&session_first), "n=1", "{mode}: {session_first:?}");
    let session_second = http_request(addr, "GET", "/sess", &[("Cookie", &cookie)], "");
    assert_eq!(
        raw_response_body(&session_second),
        "n=2",
        "{mode}: the session written before exit() was not saved: {session_second:?}"
    );
    let boom = http_request(addr, "GET", "/boom", &[], "");
    assert!(boom.starts_with("HTTP/1.1 500"), "{mode}: an uncaught exception stays a 500: {boom:?}");
}

/// Compiles the router in `mode` (`None` is the default worker mode), serves it, and checks it.
fn run_exit_router(mode: Option<&str>) {
    let label = mode.unwrap_or("worker");
    let dir = make_test_dir(&format!("web_exit_{label}"));
    let bin = match mode {
        Some(mode) => compile_isolated_web(&dir, EXIT_ROUTER, "app", mode),
        None => compile_web(&dir, EXIT_ROUTER, "app"),
    };
    let addr = format!("127.0.0.1:{}", free_port());
    let _server = spawn_server(&bin, &addr, "1");
    assert_exit_cases(&addr, label);
}

/// `exit()` ends the request, not the worker, in the default worker mode.
#[test]
fn web_exit_ends_the_request_in_worker_mode() {
    run_exit_router(None);
}

/// `exit()` ends the request, not the handler child, in pool isolation.
#[test]
fn web_exit_ends_the_request_in_pool_mode() {
    run_exit_router(Some("pool"));
}

/// `exit()` ends the request, not the handler child, in request isolation.
#[test]
fn web_exit_ends_the_request_in_request_mode() {
    run_exit_router(Some("request"));
}

/// Returns the resident set size of `pid` in KiB, as `ps` reports it.
fn resident_kib(pid: u32) -> u64 {
    let output = Command::new("ps").args(["-o", "rss=", "-p", &pid.to_string()]).output().unwrap();
    String::from_utf8_lossy(&output.stdout).trim().parse().unwrap_or(0)
}

/// 200 requests that each call `exit()` are served by one worker: its pid never changes and its
/// memory stops growing once warm.
#[test]
fn web_exit_200_requests_keep_one_worker_and_flat_memory() {
    let dir = make_test_dir("web_exit_200");
    let bin = compile_web(&dir, EXIT_ROUTER, "app");
    let addr = format!("127.0.0.1:{}", free_port());
    let _server = spawn_server(&bin, &addr, "1");
    let pid_of = |addr: &str| -> u32 {
        let response = http_request(addr, "GET", "/pid", &[], "");
        raw_response_body(&response).trim().parse().unwrap_or_else(|_| panic!("no pid: {response:?}"))
    };
    let pid = pid_of(&addr);
    for _ in 0..20 {
        assert_eq!(pid_of(&addr), pid);
    }
    let warm = resident_kib(pid);
    for _ in 0..180 {
        assert_eq!(pid_of(&addr), pid, "the worker changed: exit() killed it");
    }
    let end = resident_kib(pid);
    assert!(end < warm + 4096, "memory grew from {warm} KiB to {end} KiB over 180 exits");
}

/// In the application lifecycle `exit()` ends the request, and the one application object keeps
/// serving in the same process: the count goes on and the pid never changes.
#[test]
fn web_exit_ends_the_request_in_application_mode() {
    let dir = make_test_dir("web_exit_application");
    let src = r#"<?php
use Elephc\Web\Request;
use Elephc\Web\Worker;
use Elephc\Web\WorkerApplication;
class Application implements WorkerApplication {
    private int $count = 0;
    public function handle(Request $request): void {
        $this->count++;
        if (($_SERVER['REQUEST_URI'] ?? '') === '/exit') { ob_start(); echo "before;"; exit("bye"); }
        echo $this->count, ':', getmypid();
    }
    public function shutdown(): void {}
}
Worker::register(new Application());
"#;
    let bin = compile_web_with_flags(&dir, src, "app", &["--web-lifecycle=application", "--strict-php"]);
    let addr = format!("127.0.0.1:{}", free_port());
    let _server = spawn_server(&bin, &addr, "1");
    let first = http_request(&addr, "GET", "/", &[], "");
    let (count, pid) = raw_response_body(&first).split_once(':').expect("count:pid").to_owned();
    assert_eq!(count, "1", "{first:?}");
    for round in 0..3 {
        let exited = http_request(&addr, "GET", "/exit", &[], "");
        assert!(exited.starts_with("HTTP/1.1 200"), "{exited:?}");
        assert_eq!(raw_response_body(&exited), "before;bye", "{exited:?}");
        let next = http_request(&addr, "GET", "/", &[], "");
        assert_eq!(
            raw_response_body(&next),
            format!("{}:{pid}", 3 + 2 * round),
            "the application did not keep serving in the same process: {next:?}"
        );
    }
}

/// In the application lifecycle a destructor that calls `exit()` while the handler's local is
/// released keeps the buffered output, and the application keeps serving in the same process.
#[test]
fn web_exit_in_a_destructor_in_application_mode() {
    let dir = make_test_dir("web_exit_application_dtor");
    let src = r#"<?php
use Elephc\Web\Request;
use Elephc\Web\Worker;
use Elephc\Web\WorkerApplication;
class DX { public function __destruct() { echo "[dx]"; exit("E"); } }
class Application implements WorkerApplication {
    private int $count = 0;
    public function handle(Request $request): void {
        $this->count++;
        if (($_SERVER['REQUEST_URI'] ?? '') === '/l') { ob_start(); echo "b;"; $x = new DX; return; }
        echo $this->count, ':', getmypid();
    }
    public function shutdown(): void {}
}
Worker::register(new Application());
"#;
    let bin = compile_web_with_flags(&dir, src, "app", &["--web-lifecycle=application", "--strict-php"]);
    let addr = format!("127.0.0.1:{}", free_port());
    let _server = spawn_server(&bin, &addr, "1");
    let first = http_request(&addr, "GET", "/", &[], "");
    let (_, pid) = raw_response_body(&first).split_once(':').expect("count:pid").to_owned();
    for round in 0..3 {
        let exited = http_request(&addr, "GET", "/l", &[], "");
        assert_eq!(raw_response_body(&exited), "b;[dx]E", "{exited:?}");
        let next = http_request(&addr, "GET", "/", &[], "");
        assert_eq!(raw_response_body(&next), format!("{}:{pid}", 3 + 2 * round), "{next:?}");
    }
}

/// `exit()` inside `eval()` code ends the request like a compiled one: the output so far is
/// sent, no `finally` of either side runs, and the worker serves the next request. Expected
/// body from php: `a;e;E`.
#[test]
fn web_exit_inside_eval_ends_the_request() {
    let dir = make_test_dir("web_exit_eval");
    let src = "<?php if (($_SERVER['REQUEST_URI'] ?? '') === '/plain') { echo 'plain'; } else { echo 'a;'; try { eval('try { echo \"e;\"; exit(\"E\"); } finally { echo \"EFIN\"; }'); } finally { echo 'FIN'; } echo 'after'; }";
    let bin = compile_web(&dir, src, "app");
    let addr = format!("127.0.0.1:{}", free_port());
    let _server = spawn_server(&bin, &addr, "1");
    for _ in 0..3 {
        let response = http_request(&addr, "GET", "/", &[], "");
        assert!(response.starts_with("HTTP/1.1 200"), "{response:?}");
        assert_eq!(raw_response_body(&response), "a;e;E", "{response:?}");
        let next = http_request(&addr, "GET", "/plain", &[], "");
        assert_eq!(raw_response_body(&next), "plain", "{next:?}");
    }
}

/// A handler with an early top-level `return` has several epilogue copies; `exit()` inside a
/// shutdown function must still resume into one of them (the label is defined once), end the
/// request with php's body and leave the worker serving. Expected body from php: `m;s;E[dtor]`.
#[test]
fn web_exit_in_a_shutdown_function_with_an_early_return() {
    let dir = make_test_dir("web_exit_shutdown_early_return");
    let src = r#"<?php
class D { public function __destruct() { echo "[dtor]"; } }
$d = new D;
if (($_SERVER['REQUEST_URI'] ?? '') === '/plain') { echo 'plain'; return; }
echo "m;";
register_shutdown_function(function () { echo "s;"; exit("E"); });
if (($_SERVER['REQUEST_URI'] ?? '') === '/early') { return; }
echo "late;";
"#;
    let bin = compile_web(&dir, src, "app");
    let addr = format!("127.0.0.1:{}", free_port());
    let _server = spawn_server(&bin, &addr, "1");
    for path in ["/early", "/", "/early"] {
        let response = http_request(&addr, "GET", path, &[], "");
        assert!(response.starts_with("HTTP/1.1 200"), "{path}: {response:?}");
        let expected = if path == "/early" { "m;s;E[dtor]" } else { "m;late;s;E[dtor]" };
        assert_eq!(raw_response_body(&response), expected, "{path}: {response:?}");
        let next = http_request(&addr, "GET", "/plain", &[], "");
        assert_eq!(raw_response_body(&next), "plain[dtor]", "{path}: next: {next:?}");
    }
}

/// Router for the request-tail scenarios: an `exit()` raised by an output callback in the final
/// buffer drain, by a session write handler, or by a destructor held where only the tail frees it.
const TAIL_ROUTER: &str = r#"<?php
class DX { public function __destruct() { echo "[dtor]"; exit("E"); } }
class Keep { public static $o; }
class H implements SessionHandlerInterface {
    public function open(string $p, string $n): bool { return true; }
    public function close(): bool { return true; }
    public function read(string $id): string|false { return ""; }
    public function write(string $id, string $data): bool { echo "[w]"; exit("E"); }
    public function destroy(string $id): bool { return true; }
    public function gc(int $m): int|false { return 0; }
}
$path = parse_url($_SERVER['REQUEST_URI'], PHP_URL_PATH);
switch ($path) {
    case '/final': ob_start(function ($b) { exit('X'); return $b; }); echo 'a'; break;
    case '/echoexit': ob_start(function ($b) { echo "cbout"; exit('X'); }); echo 'a'; break;
    case '/inner': ob_start(function ($b) { return "<o:" . $b . ">"; }); echo 'o;'; ob_start(function ($b) { exit('X'); }); echo 'i;'; break;
    case '/both': ob_start(function ($b) { exit('X1'); }); echo 'a'; ob_start(function ($b) { exit('X2'); }); echo 'b'; break;
    case '/viadtor': ob_start(function ($b) { exit('X'); }); echo 'a'; $d = new DX; break;
    case '/viashut': ob_start(function ($b) { exit('X'); }); echo 'a'; register_shutdown_function(function () { echo "s;"; }); break;
    case '/session': session_set_save_handler(new H, true); session_start(); $_SESSION['a'] = 1; echo "m;"; break;
    case '/dxprop': ob_start(); echo "m;"; Keep::$o = new DX; break;
    case '/dxeval': echo "m;"; eval('$o = new DX;'); break;
    default: echo "plain";
}
"#;

/// Each scenario with the body php 8.5 produced for it (`php -S`).
const TAIL_CASES: &[(&str, &str)] = &[
    ("/final", ""),
    ("/echoexit", ""),
    ("/inner", ""),
    ("/both", ""),
    ("/viadtor", ""),
    ("/viashut", ""),
    ("/session", "m;[w]E"),
    ("/dxprop", "m;[dtor]E"),
    ("/dxeval", "m;[dtor]E"),
];

/// An `exit()` in an output callback of the final drain, in a session write handler, or in a
/// destructor run by the tail ends that step only: the request-end steps still run exactly once
/// (the `--gc-stats` line the tail prints appears once per request), the buffers left open are
/// dropped without calling their callbacks, and the worker serves the next request.
#[test]
fn web_exit_in_the_request_tail_runs_the_remaining_steps() {
    let dir = make_test_dir("web_exit_tail");
    let bin = compile_web_with_flags(&dir, TAIL_ROUTER, "app", &["--gc-stats"]);
    let log = dir.join("stderr.log");
    let addr = format!("127.0.0.1:{}", free_port());
    let _server = Command::new(&bin)
        .arg("--listen").arg(&addr)
        .arg("--workers").arg("1")
        .stderr(Stdio::from(fs::File::create(&log).unwrap()))
        .spawn_group()
        .expect("failed to spawn web server");
    wait_until_ready(&addr);
    let tails = || fs::read_to_string(&log).unwrap().lines().filter(|l| l.starts_with("GC:")).count();
    let before = tails();
    let mut requests = 0;
    for (path, body) in TAIL_CASES {
        let response = http_request(&addr, "GET", path, &[], "");
        requests += 1;
        assert!(response.starts_with("HTTP/1.1 200"), "{path}: {response:?}");
        assert_eq!(raw_response_body(&response), *body, "{path}: {response:?}");
        let next = http_request(&addr, "GET", "/plain", &[], "");
        requests += 1;
        assert_eq!(raw_response_body(&next), "plain", "{path}: next: {next:?}");
        assert_eq!(tails() - before, requests, "{path}: the request tail did not run exactly once per request");
    }
}

/// In the application lifecycle an `exit()` raised by an output callback of the end-of-request
/// drain ends the request without ending the application: the buffer's bytes are dropped (php
/// prints an empty body), the remaining end-of-request steps run, and the next request is served
/// by the same process without a stale buffer capturing it.
#[test]
fn web_exit_in_an_output_callback_in_application_mode() {
    let dir = make_test_dir("web_exit_application_callback");
    let src = r#"<?php
use Elephc\Web\Request;
use Elephc\Web\Worker;
use Elephc\Web\WorkerApplication;
class Application implements WorkerApplication {
    private int $count = 0;
    public function handle(Request $request): void {
        $this->count++;
        if (($_SERVER['REQUEST_URI'] ?? '') === '/cb') { ob_start(function ($b) { exit('X'); }); echo "b;"; return; }
        echo $this->count, ':', getmypid();
    }
    public function shutdown(): void {}
}
Worker::register(new Application());
"#;
    let bin = compile_web_with_flags(&dir, src, "app", &["--web-lifecycle=application", "--strict-php"]);
    let addr = format!("127.0.0.1:{}", free_port());
    let _server = spawn_server(&bin, &addr, "1");
    let first = http_request(&addr, "GET", "/", &[], "");
    let (_, pid) = raw_response_body(&first).split_once(':').expect("count:pid").to_owned();
    for round in 0..3 {
        let exited = http_request(&addr, "GET", "/cb", &[], "");
        assert!(exited.starts_with("HTTP/1.1 200"), "{exited:?}");
        assert_eq!(raw_response_body(&exited), "", "{exited:?}");
        let next = http_request(&addr, "GET", "/", &[], "");
        assert_eq!(raw_response_body(&next), format!("{}:{pid}", 3 + 2 * round), "{next:?}");
    }
}
