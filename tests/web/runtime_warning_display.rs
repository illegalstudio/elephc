//! Purpose:
//! Verifies a runtime warning raised during a `--web` request is part of the response body, as
//! php-fpm and `php -S` show it with `display_errors=1`, and is not written to the server's
//! stderr.
//!
//! Called from:
//! - `tests/web_tests.rs` through Rust's integration test harness.
//!
//! Key details:
//! - The diagnostic goes through the same output layer as `echo`, so the bytes before and after
//!   it keep php's order.

use super::*;

/// Removes this test's generated sources, binaries, cache, and diagnostic log.
struct WarningFixture(PathBuf);

impl Drop for WarningFixture {
    /// Deletes only the fixture directory owned by this test.
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A warning in a request lands in the response body between the surrounding output, and the
/// server's own stderr stays free of it.
#[test]
fn web_runtime_warning_is_displayed_in_the_response_body() {
    let fixture = WarningFixture(make_test_dir("web_runtime_warning"));
    let binary = compile_web_with_flags(&fixture.0, r#"<?php
$a = [1];
echo 'before|';
echo $a[5];
echo '|after';
"#, "app", &["--strict-php"]);
    let diagnostics_path = fixture.0.join("server.stderr");
    let diagnostics = fs::File::create(&diagnostics_path).unwrap();
    let addr = format!("127.0.0.1:{}", free_port());
    let mut server = Command::new(&binary)
        .args(["--listen", &addr, "--workers", "1", "--handler-concurrency", "1"])
        .stderr(Stdio::from(diagnostics))
        .spawn_group()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while TcpStream::connect(&addr).is_err() {
        assert!(
            server.leader_state() == LeaderState::Running && Instant::now() < deadline,
            "server did not start: {}",
            fs::read_to_string(&diagnostics_path).unwrap()
        );
        std::thread::sleep(Duration::from_millis(25));
    }
    let response = http_get_with_timeout(&addr, "/", Duration::from_secs(5)).unwrap();
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    let body = raw_response_body(&response);
    let start = body.find(" in /").expect("the warning names its file");
    let end = body.find(" on line ").expect("the warning names its line");
    assert_eq!(
        format!("{} in FILE{}", &body[..start], &body[end..]),
        "before|\nWarning: Undefined array key 5 in FILE on line 4\n|after",
        "php -S prints the warning inline in the response body"
    );
    server.kill().unwrap();
    server.wait().unwrap();
    let diagnostics = fs::read_to_string(diagnostics_path).unwrap();
    assert!(
        !diagnostics.contains("Warning:"),
        "the warning must not be written to the server's stderr: {diagnostics}"
    );
}
