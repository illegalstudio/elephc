//! Purpose:
//! Verifies that a `--web` program defaults `html_errors` to On like php's web SAPIs (#2564),
//! while `--ini html_errors=0` still turns it off.
//!
//! Called from:
//! - `tests/web_tests.rs` through Rust's integration test harness.
//!
//! Key details:
//! - The expected body was captured from `php -n -S` (php 8.5) serving the same script; the
//!   script path in the warning is replaced by `{FILE}`.

use super::*;

/// The script: reports the directive, then raises a warning.
const SOURCE: &str = "<?php\nvar_dump(ini_get('html_errors'));\necho $undef;\n";

/// Compiles the script with `flags`, serves one request, and returns the body with the script
/// path replaced by `{FILE}`.
fn serve_once(prefix: &str, flags: &[&str]) -> String {
    let dir = make_test_dir(prefix);
    let bin = compile_web_with_flags(&dir, SOURCE, "app", flags);
    let file = fs::canonicalize(dir.join("app.php")).unwrap().to_string_lossy().into_owned();
    let addr = format!("127.0.0.1:{}", free_port());
    let mut child = spawn_server(&bin, &addr, "1");
    let response = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    let body = raw_response_body(&response).replace(&file, "{FILE}");
    fs::remove_dir_all(dir).unwrap();
    body
}

/// Without any `--ini`, warnings render as php's HTML diagnostic.
#[test]
fn web_html_errors_defaults_on() {
    assert_eq!(
        serve_once("web_html_errors_default", &[]),
        "string(1) \"1\"\n<br />\n<b>Warning</b>:  Undefined variable $undef in <b>{FILE}</b> on line <b>3</b><br />\n"
    );
}

/// An explicit `--ini html_errors=0` keeps the plain-text shape.
#[test]
fn web_html_errors_can_be_turned_off() {
    assert_eq!(
        serve_once("web_html_errors_off", &["--ini", "html_errors=0"]),
        "string(1) \"0\"\n\nWarning: Undefined variable $undef in {FILE} on line 3\n"
    );
}
