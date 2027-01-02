//! Purpose:
//! End-to-end tests for what a `--web` response holds before the script changes it:
//! `X-Powered-By`, the default `Content-type`, the initial output buffer, and the `$_SERVER`
//! keys that name the script and the request.
//!
//! Called from:
//! - `tests/web_tests.rs` through Rust's integration test harness.
//!
//! Key details:
//! - The cases rewrite php-src 8.5.10 tests, named beside each one; no `.phpt` file is read.
//! - One router runs compiled, a second one hands the same scripts to `eval()`.
//! - The routers use the `pool` model, where the first output byte sends the head, as in PHP.

use super::response_headers::{application_response, split_warnings};
use super::*;

/// The version header every response opens with. Its value is checked against `PHP_VERSION`.
const POWERED: &str = "x-powered-by: PHP/8.5.0";
/// The default type, spelled as hyper sends its name.
const HTML: &str = "content-type: text/html; charset=UTF-8";

/// `(path, script, headers in wire order, body without its warnings)`.
const CASES: &[(&str, &str, &[&str], &str)] = &[
    // sapi/cgi/tests/011.phpt: header_remove() beside the default headers
    ("/cgi-011/1", "", &[POWERED, HTML], ""),
    ("/cgi-011/2", "header_remove();", &[HTML], ""),
    ("/cgi-011/3", r#"header_remove("X-Foo");"#, &[POWERED, HTML], ""),
    ("/cgi-011/4", r#"header("X-Foo: Bar");"#, &[POWERED, "x-foo: Bar", HTML], ""),
    ("/cgi-011/5", r#"header("X-Foo: Bar"); header("X-Bar: Baz"); header_remove("X-Foo");"#, &[POWERED, "x-bar: Baz", HTML], ""),
    ("/cgi-011/6", r#"header("X-Foo: Bar"); header_remove("X-Foo: Bar");"#, &[POWERED, "x-foo: Bar", HTML], ""),
    ("/cgi-011/7", r#"header("X-Foo: Bar"); header_remove("X-Foo:");"#, &[POWERED, "x-foo: Bar", HTML], ""),
    ("/cgi-011/8", r#"header("X-Foo: Bar"); header_remove();"#, &[HTML], ""),
    ("/cgi-011/9", r#"header_remove("");"#, &[POWERED, HTML], ""),
    ("/cgi-011/10", r#"header_remove(":");"#, &[POWERED, HTML], ""),
    ("/cgi-011/11", r#"header("X-Foo: Bar"); echo "flush\n"; flush(); header_remove("X-Foo");"#, &[POWERED, "x-foo: Bar", HTML], "flush\n"),
    // sapi/cgi/tests/bug61605.phpt: header_remove() does not remove all headers
    (
        "/cgi-bug61605",
        r#"header("A: first"); header("A: second", TRUE); $headers1 = headers_list();
            header("A: third", FALSE); $headers2 = headers_list();
            header_remove("A"); $headers3 = headers_list();
            echo implode("|", $headers1), "\n", implode("|", $headers2), "\n", implode("|", $headers3);"#,
        &[POWERED, HTML],
        "X-Powered-By: PHP/8.5.0|A: second\nX-Powered-By: PHP/8.5.0|A: second|A: third\nX-Powered-By: PHP/8.5.0",
    ),
    // sapi/cli/tests/gh12363.phpt: a script's own Date is the only one
    ("/cli-gh12363", "header('Date: Mon, 25 Mar 1985 00:20:00 GMT');", &[POWERED, "date: Mon, 25 Mar 1985 00:20:00 GMT", HTML], ""),
    // sapi/cli/tests/php_cli_server_008.phpt, _017 and _018: the protocol, the script, and any method
    ("/cli-server-008", r#"var_dump($_SERVER["SERVER_PROTOCOL"]);"#, &[POWERED, HTML], "string(8) \"HTTP/1.1\"\n"),
    ("/cli-server-017", "var_dump(basename($_SERVER['SCRIPT_FILENAME']));", &[POWERED, HTML], "string(7) \"app.php\"\n"),
    ("/cli-server-018", "var_dump($_SERVER['REQUEST_METHOD']);", &[POWERED, HTML], "string(3) \"GET\"\n"),
    // What php-src leaves untested.
    (
        "/script-keys",
        r#"echo $_SERVER['SCRIPT_NAME'], ' ', $_SERVER['PHP_SELF'], ' ',
            $_SERVER['DOCUMENT_ROOT'] === dirname($_SERVER['SCRIPT_FILENAME']) ? 'root' : 'other', ' ',
            is_float($_SERVER['REQUEST_TIME_FLOAT']) && (int) $_SERVER['REQUEST_TIME_FLOAT'] === $_SERVER['REQUEST_TIME'] ? 'time' : 'other';"#,
        &[POWERED, HTML],
        "/app.php /app.php root time",
    ),
    ("/list-once-sent", r#"$before = count(headers_list()); echo $before; echo implode("|", headers_list());"#, &[POWERED, HTML],
        "1X-Powered-By: PHP/8.5.0|Content-type: text/html; charset=UTF-8"),
    ("/own-type", "header('Content-Type: application/json'); echo '{}';", &[POWERED, "content-type: application/json"], "{}"),
    ("/own-text-type", "header('Content-Type: text/plain');", &[POWERED, "content-type: text/plain;charset=UTF-8"], ""),
    ("/removed-type", "header('Content-Type: image/png'); header_remove('Content-Type');", &[POWERED], ""),
    (
        "/changed-defaults",
        "ini_set('default_mimetype', 'text/plain'); ini_set('default_charset', 'ISO-8859-1');",
        &[POWERED, "content-type: text/plain; charset=ISO-8859-1"],
        "",
    ),
    ("/no-charset", "ini_set('default_charset', '');", &[POWERED, "content-type: text/html"], ""),
    ("/no-type", "ini_set('default_mimetype', '');", &[POWERED], ""),
    (
        "/restored-defaults",
        r#"ini_set('default_charset', 'latin1'); ini_restore('default_charset');
            echo ini_set('default_mimetype', "a\nb") === false ? 'refused' : 'taken';"#,
        &[POWERED, HTML],
        "refused",
    ),
    ("/unbuffered", "echo ob_get_level(), ini_get('output_buffering');", &[POWERED, HTML], "00"),
];

/// Compiles `source`, serves the requests with one worker, and returns the responses.
pub(super) fn serve(name: &str, source: &str, flags: &[&str], requests: &[(&str, &str, &[(&str, &str)], &str)]) -> Vec<String> {
    let dir = make_test_dir(name);
    let bin = compile_web_with_flags(&dir, source, "app", flags);
    let addr = format!("127.0.0.1:{}", free_port());
    let mut child = spawn_server(&bin, &addr, "1");
    let responses = requests
        .iter()
        .map(|(method, path, headers, body)| http_request(&addr, method, path, headers, body))
        .collect();
    let _ = child.kill();
    let _ = child.wait();
    responses
}

/// Checks every case of the table against the router in `source`.
fn assert_cases(name: &str, source: &str) {
    let requests: Vec<_> = CASES.iter().map(|case| ("GET", case.0, &[][..], "")).collect();
    let responses = serve(name, source, &["--web-isolation=pool"], &requests);
    let mut failures = Vec::new();
    for ((path, _, expected, expected_body), response) in CASES.iter().zip(responses) {
        let (mut headers, body) = application_response(&response);
        if let Some(date) = expected.iter().position(|line| line.starts_with("date: ")) {
            assert_eq!(response.matches("\r\ndate: ").count(), 1, "{path}: {response:?}");
            assert!(response.contains(expected[date]), "{path}: {response:?}");
            headers.insert(date, expected[date].to_string());
        }
        if headers != *expected || split_warnings(&body).0 != *expected_body {
            failures.push(format!("{path}: {response:?}"));
        }
    }
    assert!(failures.is_empty(), "{name}:\n{}", failures.join("\n"));
}

/// Compiled scripts start from PHP's default response.
#[test]
fn web_response_defaults_match_php_in_compiled_code() {
    let mut source = String::from("<?php\nswitch ($_SERVER['REQUEST_URI']) {\n");
    for (path, script, ..) in CASES {
        source.push_str(&format!("case '{path}': {script} break;\n"));
    }
    source.push_str("}\n");
    assert_cases("web_response_defaults_compiled", &source);
}

/// Interpreted scripts see and change the same default response.
#[test]
fn web_response_defaults_match_php_in_eval_code() {
    let mut source = String::from("<?php\n$scripts = [\n");
    for (path, script, ..) in CASES {
        source.push_str(&format!("'{path}' => <<<'CODE'\n{script}\nCODE,\n"));
    }
    source.push_str("];\neval($scripts[$_SERVER['REQUEST_URI']]);\n");
    assert_cases("web_response_defaults_eval", &source);
}

/// Startup settings replace the defaults, a request's own changes end with it, and
/// `output_buffering` keeps the head open until the buffer fills.
#[test]
fn web_response_defaults_follow_startup_settings() {
    let source = r#"<?php
$first = headers_sent();
if ($_SERVER['REQUEST_URI'] === '/change') { ini_set('default_mimetype', 'text/css'); }
echo str_repeat('x', $_SERVER['REQUEST_URI'] === '/large' ? 200 : 10);
echo json_encode([ob_get_level(), $first, headers_sent(), ini_get('default_mimetype'), ini_get('expose_php')]);
"#;
    let flags = ["--web-isolation=pool", "--ini", "expose_php=Off", "--ini", "default_mimetype=text/plain",
        "--ini", "default_charset=ISO-8859-1", "--ini", "output_buffering=128"];
    let requests = ["/change", "/", "/large"].map(|path| ("GET", path, &[][..], ""));
    let responses = serve("web_response_startup_settings", source, &flags, &requests);
    let small = "x".repeat(10);
    for (response, kind, body) in [
        (&responses[0], "text/css", format!("{small}[1,false,false,\"text\\/css\",\"Off\"]")),
        (&responses[1], "text/plain", format!("{small}[1,false,false,\"text\\/plain\",\"Off\"]")),
        (&responses[2], "text/plain", format!("{}[1,false,true,\"text\\/plain\",\"Off\"]", "x".repeat(200))),
    ] {
        let (headers, actual) = application_response(response);
        assert_eq!(headers, [format!("content-type: {kind}; charset=ISO-8859-1")], "{response:?}");
        assert_eq!(actual, body, "{response:?}");
    }
}

/// php starts its startup buffer for any non-zero `output_buffering`, a negative one included.
#[test]
fn web_negative_output_buffering_still_buffers() {
    let source = r#"<?php
echo str_repeat('x', 200);
echo json_encode([ob_get_level(), headers_sent()]);
"#;
    for value in ["-1", "-4096"] {
        let ini = format!("output_buffering={value}");
        let responses = serve("web_negative_buffering", source, &["--ini", &ini], &[("GET", "/", &[][..], "")]);
        assert_eq!(raw_response_body(&responses[0]), format!("{}[1,false]", "x".repeat(200)), "{value}");
    }
}

/// PHP reads a body into `$_POST` for the exact method `POST` only (`sapi_activate()`); other
/// methods leave it to `php://input`. The request side of `sapi/cli/tests/bug66606_2.phpt` too.
#[test]
fn web_post_superglobal_needs_the_post_method() {
    let source = r#"<?php
echo json_encode([$_POST, file_get_contents('php://input'), $_SERVER["CONTENT_TYPE"], $_SERVER["CONTENT_LENGTH"]]);
"#;
    let form = [("Content-Type", "application/x-www-form-urlencoded")];
    let methods = ["POST", "PUT", "PATCH", "DELETE", "post"];
    let requests: Vec<_> = methods.iter().map(|method| (*method, "/", &form[..], "a=b")).collect();
    let tail = r#","a=b","application\/x-www-form-urlencoded","3"]"#;
    for (method, response) in methods.iter().zip(serve("web_post_method", source, &[], &requests)) {
        let post = if *method == "POST" { r#"[{"a":"b"}"# } else { "[[]" };
        assert_eq!(raw_response_body(&response), format!("{post}{tail}"), "{method}");
    }
}
