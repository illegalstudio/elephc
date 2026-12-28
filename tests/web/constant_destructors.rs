//! Purpose:
//! End-to-end tests for the destructors of objects held by runtime-arbitrated (conditional)
//! constants in a `--web` handler: their output must reach the response, buffered or not,
//! and they must run while the constant is still registered, in every web-isolation mode.
//!
//! Called from:
//! - `tests/web_tests.rs` through Rust's integration test harness.
//!
//! Key details:
//! - One router program per mode serves every scenario by path, so a mode costs one compile.
//! - Every expected body below was captured from `php -S` (php 8.5.10) running the same
//!   router as its own script: php-src calls `zend_call_destructors` over the whole object
//!   store before `php_output_end_all`, so a shutdown destructor — including one reached
//!   through a constant's array or hash payload — runs while the constant table is still
//!   registered, and a buffer it opens is drained into the response instead of being
//!   discarded by the next request's reset.
//! - A scenario is always followed by a plain request on the same server, which proves the
//!   worker kept serving and that the end-of-request output drains left the output layer's
//!   re-entry guard clear for the next request.
//! - The `/cb` scenario asserts containment rather than an exact body: php 8.5 emits a
//!   "Producing output from user output handler ... is deprecated" notice for a handler that
//!   produces output during request shutdown, a notice elephc does not implement (pre-existing
//!   gap, unrelated to constants); the semantic lines the callback produces must match.

use super::*;

/// The router: each `case` is one php-verified scenario. Each scenario uses its own constant
/// name so a worker-mode request never re-defines a constant an earlier scenario defined.
const CONSTANT_DTOR_ROUTER: &str = r#"<?php
class CDA { public function __destruct() { ob_start(); echo "DA-BUF\n"; } }
class CDB { public function __destruct() { echo "DB-DIRECT\n"; ob_start(); echo "DB-BUF\n"; } }
class CDC { public function __destruct() { ob_start(); echo "DC-BUF\n"; } }
class CDD { public function __destruct() { echo "DD-dtor: defined(XD)=" . (defined('XD') ? 'true' : 'false') . "\n"; } }
class CDE { public function __destruct() {
    ob_start(function ($b) {
        return $b . "CB-defined=" . (defined('XE') ? 'true' : 'false') . ";CB-redefine=" . var_export(define('XE', 'r'), true) . "\n";
    });
    echo "element-dtor\n";
} }
class CDF { public function __destruct() { echo "DF-dtor: defined(XF)=" . (defined('XF') ? 'true' : 'false') . "\n"; } }
$path = parse_url($_SERVER['REQUEST_URI'], PHP_URL_PATH);
switch ($path) {
    case '/ob':
        if (isset($_GET['take'])) { define('XA', new CDA()); }
        echo "end\n";
        break;
    case '/obdirect':
        if (isset($_GET['take'])) { define('XB', new CDB()); }
        echo "end\n";
        break;
    case '/arr':
        if (isset($_GET['take'])) { define('XC', [new CDC(), new CDC()]); }
        echo "end\n";
        break;
    case '/nested':
        if (isset($_GET['take'])) { define('XD', [[new CDD()], 'k' => ['n' => new CDD()]]); }
        echo "end\n";
        break;
    case '/cb':
        if (isset($_GET['take'])) { define('XE', [new CDE()]); }
        echo "end\n";
        break;
    case '/diamond':
        if (isset($_GET['take'])) {
            $d0 = [new CDF(), new CDF()];
            $d1 = [$d0, $d0]; $d2 = [$d1, $d1]; $d3 = [$d2, $d2]; $d4 = [$d3, $d3];
            define('XF', [$d4, $d4]);
        }
        echo "end\n";
        break;
    default:
        echo "plain\n";
}
"#;

/// The scenarios with an exact expected body (status is always 200), captured from php -S.
const EXACT_CASES: &[(&str, &str)] = &[
    // A conditional constant holds an object whose destructor starts a buffer and writes to
    // it: the destructor pass runs before the request's final output flush, so the bytes are
    // drained into the response (php 8.5.10 -S output).
    ("/ob?take=1", "end\nDA-BUF\n"),
    // Direct and buffered destructor output both reach the response, in that order.
    ("/obdirect?take=1", "end\nDB-DIRECT\nDB-BUF\n"),
    // A conditional constant holding an array: the element destructors run in the early
    // destructor pass (before the first flush), so their buffered output is drained into the
    // response (php 8.5.10 -S output).
    ("/arr?take=1", "end\nDC-BUF\nDC-BUF\n"),
    // Nested array and hash payloads: the recursive walk reaches every element destructor,
    // and each still sees the constant defined (php 8.5.10 -S output).
    ("/nested?take=1", "end\nDD-dtor: defined(XD)=true\nDD-dtor: defined(XD)=true\n"),
    // A copy-on-write diamond: every level references the same child storage twice, so an
    // unmarked walk would visit the leaves 2^depth times. The visited mark keeps each
    // distinct container walked once, and both leaf destructors still run exactly once
    // while the constant is registered (php 8.5.10 -S output).
    ("/diamond?take=1", "end\nDF-dtor: defined(XF)=true\nDF-dtor: defined(XF)=true\n"),
    // Without the define the request ends with no destructor output at all.
    ("/ob", "end\n"),
];

/// Asserts every scenario against one running server, with a plain request after each.
fn assert_constant_dtor_cases(addr: &str, mode: &str) {
    for (path, body) in EXACT_CASES {
        let response = http_request(addr, "GET", path, &[], "");
        assert!(
            response.starts_with("HTTP/1.1 200"),
            "{mode} {path}: status: {response:?}"
        );
        assert_eq!(raw_response_body(&response), *body, "{mode} {path}: body: {response:?}");
        let next = http_request(addr, "GET", "/plain", &[], "");
        assert_eq!(raw_response_body(&next), "plain\n", "{mode} {path}: next request: {next:?}");
    }
    // An output handler callback opened by an element destructor runs at the request's final
    // output flush, while the constant is still registered: it sees the constant defined and
    // its define() hits the duplicate guard, as php-src keeps the constant table registered
    // through php_output_end_all. php 8.5 additionally emits a deprecation notice for handler
    // output during shutdown that elephc does not implement, so only the semantic lines are
    // asserted here.
    let response = http_request(addr, "GET", "/cb?take=1", &[], "");
    assert!(
        response.starts_with("HTTP/1.1 200"),
        "{mode} /cb: status: {response:?}"
    );
    let body = raw_response_body(&response);
    assert!(
        body.contains("CB-defined=true;CB-redefine=false"),
        "{mode} /cb: the callback must see the constant defined and the duplicate guard active: {response:?}"
    );
    let next = http_request(addr, "GET", "/plain", &[], "");
    assert_eq!(raw_response_body(&next), "plain\n", "{mode} /cb: next request: {next:?}");
}

/// Compiles the router in `mode` (`None` is the default worker mode), serves it, and checks it.
fn run_constant_dtor_router(mode: Option<&str>) {
    let label = mode.unwrap_or("worker");
    let dir = make_test_dir(&format!("web_constdtor_{label}"));
    let bin = match mode {
        Some(mode) => compile_isolated_web(&dir, CONSTANT_DTOR_ROUTER, "app", mode),
        None => compile_web(&dir, CONSTANT_DTOR_ROUTER, "app"),
    };
    let addr = format!("127.0.0.1:{}", free_port());
    let _server = spawn_server(&bin, &addr, "1");
    assert_constant_dtor_cases(&addr, label);
}

/// A conditional constant's destructor output reaches the response in the default worker mode.
#[test]
fn web_constant_destructor_output_reaches_the_response_in_worker_mode() {
    run_constant_dtor_router(None);
}

/// Same guarantee in pool isolation.
#[test]
fn web_constant_destructor_output_reaches_the_response_in_pool_mode() {
    run_constant_dtor_router(Some("pool"));
}

/// Same guarantee in request isolation.
#[test]
fn web_constant_destructor_output_reaches_the_response_in_request_mode() {
    run_constant_dtor_router(Some("request"));
}
