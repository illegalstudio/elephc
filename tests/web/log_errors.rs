//! Purpose:
//! End-to-end tests for `log_errors` / `error_log` in a `--web` handler: the log line goes to the
//! server's stderr and never into the response body, and a request's `ini_set()` of either
//! setting does not leak into the next request served by the same worker.
//!
//! Called from:
//! - `tests/web_tests.rs` through Rust's integration test harness.
//!
//! Key details:
//! - One router program serves every scenario by path on a single worker, so the leak check
//!   really observes the same process. The server is compiled with `log_errors=1` and
//!   `display_errors=1`, so a body carries php's display copy (`Warning: ...`) while stderr
//!   carries the log copy (`PHP Warning:  ...`), as `php -S` with the same ini does.
//! - Stderr is captured to a file and read after the server was terminated.

use super::*;

/// The router: a warning, an uncaught exception, a request that retargets the log, a plain one.
const LOG_ROUTER: &str = r#"<?php
$path = parse_url($_SERVER['REQUEST_URI'], PHP_URL_PATH);
switch ($path) {
    case '/warn': echo "w;"; echo $undefined; break;
    case '/fatal': echo "f;"; throw new Exception("boom");
    case '/retarget':
        ini_set('log_errors', '0');
        ini_set('error_log', $_GET['file']);
        echo "set;";
        break;
    default: echo "plain";
}
"#;

/// Serves the router with `log_errors=1` on one worker and returns the captured stderr after
/// the scenario ran against the server address.
fn serve_and_capture(label: &str, scenario: impl FnOnce(&str, &Path)) -> String {
    let dir = make_test_dir(label);
    let bin = compile_web_with_flags(
        &dir,
        LOG_ROUTER,
        "app",
        &["--ini", "log_errors=1", "--ini", "display_errors=1"],
    );
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let stderr_path = dir.join("server.stderr");
    let stderr = fs::File::create(&stderr_path).expect("create log_errors stderr capture");
    let mut child = Command::new(&bin)
        .args(["--listen", &addr, "--workers", "1"])
        .stderr(Stdio::from(stderr))
        .spawn_group()
        .expect("spawn log_errors server");
    wait_until_ready(&addr);
    scenario(&addr, &dir);
    let _ = Command::new("kill").args(["-TERM", &child.id().to_string()]).status();
    let _ = child.wait();
    fs::read_to_string(&stderr_path).expect("read log_errors stderr")
}

/// A warning and an uncaught exception are logged to stderr and never into the response body.
#[test]
fn web_log_errors_go_to_stderr_not_the_response_body() {
    let mut bodies = Vec::new();
    let stderr = serve_and_capture("web_log_errors_stderr", |addr, _dir| {
        bodies.push(http_request(addr, "GET", "/warn", &[], ""));
        bodies.push(http_request(addr, "GET", "/fatal", &[], ""));
    });
    assert!(bodies[0].starts_with("HTTP/1.1 200"), "{:?}", bodies[0]);
    let warn_body = raw_response_body(&bodies[0]);
    assert!(warn_body.contains("Warning: Undefined variable $undefined in "), "{warn_body:?}");
    assert!(!warn_body.contains("PHP Warning"), "the log line leaked into the body: {warn_body:?}");
    assert!(bodies[1].starts_with("HTTP/1.1 500"), "{:?}", bodies[1]);
    assert!(!raw_response_body(&bodies[1]).contains("PHP Fatal error"), "{:?}", bodies[1]);
    assert!(stderr.contains("PHP Warning:  Undefined variable $undefined in "), "{stderr:?}");
    assert!(
        stderr.contains("PHP Fatal error:  Uncaught Exception: boom in "),
        "the fatal was not logged: {stderr:?}"
    );
}

/// `ini_set('log_errors' / 'error_log')` made by one request does not outlive it.
#[test]
fn web_log_errors_ini_set_does_not_leak_into_the_next_request() {
    let mut log_file = std::path::PathBuf::new();
    let stderr = serve_and_capture("web_log_errors_leak", |addr, dir| {
        log_file = dir.join("leak.log");
        let target = log_file.to_string_lossy().into_owned();
        let retarget = http_request(addr, "GET", &format!("/retarget?file={target}"), &[], "");
        assert_eq!(raw_response_body(&retarget), "set;", "{retarget:?}");
        // The request that switched the log off (and moved it) logs nothing more itself.
        http_request(addr, "GET", "/warn", &[], "");
        http_request(addr, "GET", "/warn", &[], "");
    });
    // Both warns come after the retarget, but each is a fresh request: the compiled
    // `log_errors=1` and the empty `error_log` apply again, so stderr gets both lines.
    assert_eq!(stderr.matches("PHP Warning:  Undefined variable $undefined in ").count(), 2, "{stderr:?}");
    assert!(
        !log_file.exists() || fs::read_to_string(&log_file).unwrap().is_empty(),
        "the retargeted file received a later request's log: {:?}",
        fs::read_to_string(&log_file)
    );
}
