//! Purpose:
//! Verifies `getopt()` in a `--web` handler: a request has no command line to parse.
//!
//! Called from:
//! - `tests/web_tests.rs` through Rust's integration test harness.
//!
//! Key details:
//! - The expected body was captured from `php -S` (php 8.5), whose cli-server SAPI, like
//!   PHP-FPM, leaves `register_argc_argv` off: `getopt()` answers `false` and sets
//!   `$rest_index` to 1, even though the server binary itself was started with options.

use super::*;

/// Answers `false` with `$rest_index` 1 on every request, whatever the server's own arguments.
#[test]
fn web_getopt_answers_false_without_a_command_line() {
    let dir = make_test_dir("web_getopt");
    let source = r#"<?php
$rest = 99;
var_dump(getopt("w:", ["workers:", "listen:"], $rest), $rest);
"#;
    let bin = compile_web(&dir, source, "app");
    let addr = format!("127.0.0.1:{}", free_port());
    let mut child = spawn_server(&bin, &addr, "1");
    let responses: Vec<_> = (0..2).map(|_| http_get(&addr, "/")).collect();
    let _ = child.kill();
    let _ = child.wait();
    for (index, response) in responses.iter().enumerate() {
        assert_eq!(raw_response_body(response), "bool(false)\nint(1)\n", "request {index}: {response}");
    }
    fs::remove_dir_all(dir).unwrap();
}
