//! Purpose:
//! Runs php-src's own session tests, rewritten as inline cases, against a `--web` server.
//!
//! Called from:
//! - `tests/web_session_tests.rs` through Rust's integration test harness.
//!
//! Key details:
//! - The cases are derived from php-src 8.5.10 `ext/session/tests`; no `.phpt` file is read.
//! - Compiling a `--web` program costs more than running one, so the cases of a list share a
//!   program. Its entry file includes the case the request path names, and one worker answers
//!   them all in turn: what a request leaves behind fails the next case.
//! - `ini` holds the `--INI--` directives of the session extension, applied with `ini_set()`
//!   before the case runs.
//! - Cases whose expected output needs what the documentation lists as unsupported are absent:
//!   a session entry that references another, an uncaught exception printed in the response, and
//!   directives that only a `php.ini` can set.

use super::*;
use regex::RegexBuilder;

#[path = "php_src_lifecycle.rs"]
mod lifecycle;

#[path = "php_src_settings.rs"]
mod settings;

#[path = "php_src_storage.rs"]
mod storage;

#[path = "php_src_handlers.rs"]
mod handlers;

/// One php-src test.
struct Case {
    /// The php-src test, which is also the request path.
    name: &'static str,
    /// The program.
    php: &'static str,
    /// The session directives set before it runs.
    ini: &'static [(&'static str, &'static str)],
    /// The `Cookie` header, or nothing.
    cookie: &'static str,
    /// The query string, or nothing.
    query: &'static str,
    /// The urlencoded body, or nothing for a `GET` request.
    post: &'static str,
    /// Whether `expect` is the output itself; it is an `EXPECTF` pattern otherwise.
    exact: bool,
    /// The expected output.
    expect: &'static str,
}

/// Returns the entry file, which includes the case the request path names.
fn entry(cases: &[Case]) -> String {
    let mut php = "<?php\nswitch (strtok(ltrim($_SERVER['REQUEST_URI'], '/'), '?')) {\n".to_string();
    for case in cases {
        php.push_str(&format!("    case '{}':\n", case.name));
        for (directive, value) in case.ini {
            php.push_str(&format!("        @ini_set('{directive}', '{value}');\n"));
        }
        php.push_str(&format!("        require __DIR__ . '/{}.php';\n        break;\n", case.name));
    }
    php.push_str("}\n");
    php
}

/// Converts an `EXPECTF` pattern into a regular expression.
fn expectf(pattern: &str) -> String {
    let mut regex = regex::escape(pattern);
    for (token, replacement) in [
        ("%d", r"\d+"),
        ("%i", r"[+-]?\d+"),
        ("%s", r"[^\r\n]+"),
        ("%S", r"[^\r\n]*"),
        ("%a", ".+"),
        ("%A", ".*"),
        ("%w", r"\s*"),
        ("%x", "[0-9a-fA-F]+"),
        ("%f", r"[+-]?\.?\d+\.?\d*(?:[Ee][+-]?\d+)?"),
        ("%c", "."),
    ] {
        regex = regex.replace(token, replacement);
    }
    regex
}

/// Compiles `cases` into one program, requests each of them, and reports every mismatch at once.
fn run(label: &str, cases: &[Case]) {
    let dir = make_test_dir(label);
    for case in cases {
        fs::write(dir.join(format!("{}.php", case.name)), case.php).expect("case source");
    }
    let bin = compile_web(&dir, &entry(cases), "app");
    let sessions = dir.join("sessions");
    fs::create_dir(&sessions).expect("session directory");
    let addr = format!("127.0.0.1:{}", free_port());
    let mut child = spawn_server_with_env(&bin, &addr, "1", &[("TMPDIR", sessions.to_str().unwrap())]);
    let mut failures = Vec::new();
    for case in cases {
        let path = match case.query {
            "" => format!("/{}", case.name),
            query => format!("/{}?{query}", case.name),
        };
        let mut headers = Vec::new();
        if !case.cookie.is_empty() {
            headers.push(("Cookie", case.cookie));
        }
        let method = if case.post.is_empty() { "GET" } else { "POST" };
        if method == "POST" {
            headers.push(("Content-Type", "application/x-www-form-urlencoded"));
        }
        let response = http_request(&addr, method, &path, &headers, case.post);
        let body = response.split_once("\r\n\r\n").map_or("", |(_, body)| body);
        let body = body.trim().replace("\r\n", "\n");
        let expected = case.expect.trim();
        let matches = if case.exact {
            body == expected
        } else {
            RegexBuilder::new(&format!("^{}$", expectf(expected)))
                .dot_matches_new_line(true)
                .build()
                .unwrap_or_else(|error| panic!("{}: invalid pattern: {error}", case.name))
                .is_match(&body)
        };
        if !matches {
            failures.push(format!("=== {}\n--- expected\n{expected}\n--- actual\n{body}", case.name));
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    assert!(failures.is_empty(), "{} of {} cases differ\n{}", failures.len(), cases.len(), failures.join("\n"));
}

/// Starting, reading, unsetting, regenerating and destroying a session.
#[test]
fn php_src_session_lifecycle_bundle() {
    run("session_php_src_lifecycle", lifecycle::LIFECYCLE);
}

/// Names, IDs, cookies, cache headers and the directives of the extension.
#[test]
fn php_src_session_settings_bundle() {
    run("session_php_src_settings", settings::SETTINGS);
}

/// What a session stores, in the three formats, and what happens when it cannot be stored.
#[test]
fn php_src_session_storage_bundle() {
    run("session_php_src_storage", storage::STORAGE);
}

/// `session_set_save_handler()`, `SessionHandler` and the handler interfaces.
#[test]
fn php_src_session_handlers_bundle() {
    run("session_php_src_handlers", handlers::HANDLERS);
}
