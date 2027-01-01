//! Purpose:
//! End-to-end tests for a `--web` request that exhausts `memory_limit`: the client gets the
//! fatal report under status 500 and the server keeps serving from a fresh process.
//!
//! Called from:
//! - `cargo test --test integration web_tests::` through Rust's test harness.
//!
//! Key details:
//! - The heap is compiled at 8 MiB so the fixtures exhaust it quickly.
//! - A response already sent to the client cannot change status; broker modes cut it off.

use super::*;

/// Handler that exhausts the heap on `?big=1`, inside a Fiber and behind an output buffer
/// on `?big=2`, and otherwise names its process.
const FILL: &str = r#"<?php
function fill() { $a = []; for ($i = 0; $i < 100000; $i++) { $a[] = str_repeat('x', 1000) . $i; } }
$big = $_GET["big"] ?? "";
if ($big === "1") { register_shutdown_function(function () { echo "shutdown"; }); fill(); }
if ($big === "2") { ob_start(); echo "buffered"; (new Fiber(function () { fill(); }))->start(); }
echo "ok ", getmypid();
"#;

/// Gets `/`, retrying while the master replaces its only worker and nothing is listening.
fn get_from_replacement(addr: &str) -> String {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match http_get_with_timeout(addr, "/", Duration::from_secs(5)) {
            Ok(response) if response.starts_with("HTTP/1.1") => return response,
            other => assert!(Instant::now() < deadline, "no replacement worker: {other:?}"),
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// Every isolation mode answers 500 with the report and replaces the exhausted process.
#[test]
fn web_memory_exhaustion_answers_500_and_recycles_the_process() {
    for mode in ["worker", "pool", "request"] {
        let dir = make_test_dir(&format!("web_memory_{mode}"));
        let flags: &[&str] = &["--heap-size", "8388608"];
        let isolation = format!("--web-isolation={mode}");
        let mut flags = flags.to_vec();
        if mode != "worker" {
            flags.push(&isolation);
        }
        let bin = compile_web_with_flags(&dir, FILL, "app", &flags);
        let addr = format!("127.0.0.1:{}", free_port());
        let _server = spawn_server(&bin, &addr, "1");
        let mut previous = String::new();
        for path in ["/?big=1", "/?big=2", "/?big=1"] {
            let healthy = get_from_replacement(&addr);
            assert!(healthy.starts_with("HTTP/1.1 200"), "{mode}: {healthy}");
            let pid = raw_response_body(&healthy).to_string();
            assert!(pid.starts_with("ok "), "{mode}: {healthy}");
            assert_ne!(pid, previous, "{mode}: the exhausted process was reused");
            previous = pid;

            let failed = http_get(&addr, path);
            assert!(failed.starts_with("HTTP/1.1 500"), "{mode} {path}: {failed}");
            let body = raw_response_body(&failed);
            assert!(
                body.contains("Fatal error: Allowed memory size of 8388608 bytes exhausted"),
                "{mode} {path}: {failed}"
            );
            assert!(!body.contains("ok ") && !body.contains("shutdown"), "{mode} {path}: {failed}");
            assert!(!body.contains("buffered"), "{mode} {path}: {failed}");
        }
    }
}
