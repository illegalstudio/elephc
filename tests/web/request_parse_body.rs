//! Purpose:
//! End-to-end tests for `request_parse_body()` under `--web`: both body formats, every limit and
//! option, the exceptions and the temporary files.
//!
//! Called from:
//! - `tests/web_tests.rs` through Rust's integration test harness.
//!
//! Key details:
//! - The cases rewrite php-src 8.5.10's `ext/standard/tests/http/request_parse_body/*.phpt` and
//!   `sapi/fpm/tests/request_parse_body_*.phpt`, named beside each one; no `.phpt` file is read.
//! - One server runs compiled, a second one makes the same calls inside `eval()`.
//! - `tests/codegen/response_functions.rs` covers the option checks without a request.

use super::response_defaults::serve;
use super::*;

/// The boundary php-src's fixtures use.
const BOUNDARY: &str = "---------------------------84000087610663814162942123332";

/// The content type of a multipart fixture.
const MULTIPART: &str =
    "multipart/form-data; boundary=---------------------------84000087610663814162942123332";

/// The content type of a urlencoded fixture.
const FORM: &str = "application/x-www-form-urlencoded";

/// Builds a multipart body from `(headers, content)` parts.
fn body(parts: &[(&str, &str)]) -> String {
    let mut body = String::new();
    for (headers, content) in parts {
        body.push_str(&format!("--{BOUNDARY}\r\n{headers}\r\n\r\n{content}\r\n"));
    }
    body.push_str(&format!("--{BOUNDARY}--"));
    body
}

/// One request: its name, method, content type, body, options, and the expected output.
type Case = (&'static str, &'static str, &'static str, String, &'static str, &'static str);

/// Returns the requests both servers answer.
///
/// The output is `json_encode([$post, $files])`, with each temporary name replaced by the content
/// of its file, or the exception. The function is then called again: the body is gone, but what
/// comes before reading it is checked again.
fn cases() -> Vec<Case> {
    let field = |name: &'static str| (name, "post field data");
    let file = |headers: &'static str| (headers, "file data");
    let mixed = || {
        body(&[
            field("Content-Disposition: form-data; name=\"post_field_name\""),
            file("Content-Disposition: form-data; name=\"file_name\"; filename=\"original_file_name.txt\"\r\nContent-Type: text/plain"),
        ])
    };
    let fields = || {
        body(&[
            field("Content-Disposition: form-data; name=\"field1\""),
            field("Content-Disposition: form-data; name=\"field2\""),
        ])
    };
    let files = || {
        body(&[
            file("Content-Disposition: form-data; name=\"file1\"; filename=\"file1.txt\"\r\nContent-Type: text/plain"),
            file("Content-Disposition: form-data; name=\"file2\"; filename=\"file2.txt\"\r\nContent-Type: text/plain"),
        ])
    };
    let parts_exceeded = "RequestParseBodyException: Multipart body parts limit exceeded 1. To increase the limit change max_multipart_body_parts in php.ini.";
    let variables_exceeded = "RequestParseBodyException: Input variables exceeded 1. To increase the limit change max_input_vars in php.ini.";
    let files_exceeded = "RequestParseBodyException: Maximum number of allowable file uploads has been exceeded";
    vec![
        ("invalid_boundary", "PUT", "multipart/form-data; boundary=\"foobar", "empty".into(), "null",
            "RequestParseBodyException: Invalid boundary in multipart/form-data POST data"),
        ("multipart", "PUT", MULTIPART, mixed(), "null",
            r#"[{"post_field_name":"post field data"},{"file_name":{"name":"original_file_name.txt","full_path":"original_file_name.txt","type":"text\/plain","tmp_name":"file data","error":0,"size":9}}]"#),
        ("multipart_garbled", "PUT", MULTIPART,
            body(&[field("Content-Disposition: form-data;\r\nContent-Type: text/plain")]), "null",
            "RequestParseBodyException: File Upload Mime headers garbled"),
        ("multipart_max_parts", "PUT", MULTIPART, mixed(), "['max_multipart_body_parts' => 1]", parts_exceeded),
        ("multipart_missing_boundary", "PUT", "multipart/form-data", "empty".into(), "null",
            "RequestParseBodyException: Missing boundary in multipart/form-data POST data"),
        ("multipart_options_max_files", "PUT", MULTIPART, files(), "['max_file_uploads' => 1]", files_exceeded),
        ("multipart_options_max_input_vars", "PUT", MULTIPART, fields(), "['max_input_vars' => 1]", variables_exceeded),
        ("multipart_options_max_parts", "PUT", MULTIPART, fields(), "['Max_Multipart_Body_Parts' => '1']", parts_exceeded),
        ("multipart_options_post_max_size", "PUT", MULTIPART, fields(), "['post_max_size' => '302']",
            "RequestParseBodyException: POST Content-Length of 312 bytes exceeds the limit of 302 bytes"),
        ("multipart_options_upload_max_filesize", "PUT", MULTIPART,
            body(&[("Content-Disposition: form-data; name=\"file1\"; filename=\"file1.txt\"", &"a".repeat(129))]),
            "['upload_max_filesize' => '128']",
            r#"[[],{"file1":{"name":"file1.txt","full_path":"file1.txt","type":"","tmp_name":"","error":1,"size":0}}]"#),
        ("unsupported_content_type", "PUT", "application/json", r#"{"hello": "world"}"#.into(), "null",
            r#"RequestParseBodyException: Content-Type "application/json" is not supported"#),
        ("urlencoded", "PUT", FORM, "foo=foo&bar[]=1&bar[]=2".into(), "null", r#"[{"foo":"foo","bar":["1","2"]},[]]"#),
        // sapi/fpm: a file part without a field name takes a number
        ("fpm_multipart", "PUT", MULTIPART,
            body(&[
                ("Content-disposition: form-data; name=\"get_parameter\"", "foo"),
                ("Content-disposition: form-data; filename=\"uploaded_file\"", "bar"),
            ]),
            "null",
            r#"[{"get_parameter":"foo"},[{"name":"uploaded_file","full_path":"uploaded_file","type":"","tmp_name":"bar","error":0,"size":3}]]"#),
        // What php-src leaves untested.
        ("no_content_type", "PUT", "", "a=b".into(), "null",
            "RequestParseBodyException: Request does not provide a content type"),
        ("content_type_parameters", "PATCH", "Application/X-WWW-Form-Urlencoded; charset=UTF-8", "a=b".into(), "null", r#"[{"a":"b"},[]]"#),
        ("already_read_for_post", "POST", FORM, "a=b".into(), "null", "[[],[]]"),
        ("urlencoded_max_input_vars", "PUT", FORM, "a=1&b=2&c=3".into(), "['max_input_vars' => 1]",
            "Warning: request_parse_body(): Input variables exceeded 1. To increase the limit change max_input_vars in php.ini.\n[{\"a\":\"1\",\"b\":\"2\"},[]]"),
        ("urlencoded_post_max_size", "PUT", FORM, "a=1&b=2".into(), "['post_max_size' => 6]",
            "Warning: request_parse_body(): POST Content-Length of 7 bytes exceeds the limit of 6 bytes\n[[],[]]Warning: request_parse_body(): POST Content-Length of 7 bytes exceeds the limit of 6 bytes\n"),
        ("bytes", "PUT", FORM, "k%FF=%00%FE%22".into(), "null", "hex:6bff=00fe22"),
    ]
}

/// The functions both servers share, before the call.
const REPORT: &str = r#"<?php
function report(callable $call): void {
    set_error_handler(function (int $level, string $message): bool {
        echo $level === E_WARNING ? 'Warning: ' : "$level: ", $message, "\n";
        return true;
    });
    try {
        [$post, $files] = $call();
        foreach ($files as $name => $file) {
            if ($file['tmp_name'] !== '') {
                file_put_contents(__DIR__ . '/spooled.txt', $file['tmp_name'] . "\n", FILE_APPEND);
                $files[$name]['tmp_name'] = file_get_contents($file['tmp_name']);
            }
        }
        if ($_SERVER['REQUEST_URI'] === '/bytes') {
            foreach ($post as $name => $value) { echo 'hex:', bin2hex($name), '=', bin2hex($value); }
        } else {
            echo json_encode([$post, $files]);
        }
        if ($call() !== [[], []]) { echo ' read twice'; }
    } catch (Throwable $e) {
        echo get_class($e), ': ', $e->getMessage();
    }
}
$_POST = ['post_global'];
$_FILES = ['files_global'];
"#;

/// Serves every case with `source` and compares the answers.
fn assert_cases(name: &str, source: &str) {
    let cases = cases();
    let headers: Vec<Vec<(&str, &str)>> = cases
        .iter()
        .map(|case| if case.2.is_empty() { vec![] } else { vec![("Content-Type", case.2)] })
        .collect();
    let paths: Vec<String> = cases.iter().map(|case| format!("/{}", case.0)).collect();
    let requests: Vec<_> = cases
        .iter()
        .zip(&headers)
        .zip(&paths)
        .map(|((case, headers), path)| (case.1, path.as_str(), &headers[..], case.3.as_str()))
        .collect();
    let mut failures = Vec::new();
    for (case, response) in cases.iter().zip(serve(name, source, &["--web-isolation=pool"], &requests)) {
        let expected = format!("{}|[[\"post_global\"],[\"files_global\"]]", case.5);
        let actual = raw_response_body(&response);
        if actual != expected {
            failures.push(format!("{}:\n  {actual}\n  {expected}", case.0));
        }
    }
    assert!(failures.is_empty(), "{name}:\n{}", failures.join("\n"));
}

/// Compiled scripts parse the body of any method, and leave `$_POST` and `$_FILES` alone.
#[test]
fn web_request_parse_body_matches_php_in_compiled_code() {
    let mut source = format!("{REPORT}switch ($_SERVER['REQUEST_URI']) {{\n");
    for case in cases() {
        source.push_str(&format!("case '/{}': report(fn() => request_parse_body({})); break;\n", case.0, case.4));
    }
    source.push_str("}\necho '|', json_encode([$_POST, $_FILES]);\n");
    assert_cases("web_request_parse_body_compiled", &source);
}

/// Interpreted scripts call the same function.
#[test]
fn web_request_parse_body_matches_php_in_eval_code() {
    let mut source = format!("{REPORT}$options = [\n");
    for case in cases() {
        source.push_str(&format!("'/{}' => \"{}\",\n", case.0, case.4));
    }
    source.push_str(
        "];\n$code = 'return request_parse_body(' . $options[$_SERVER['REQUEST_URI']] . ');';\n\
        report(fn() => eval($code));\necho '|', json_encode([$_POST, $_FILES]);\n",
    );
    assert_cases("web_request_parse_body_eval", &source);
}

/// The server's own limits apply without options (`multipart_max_files.phpt` and
/// `multipart_max_input_vars.phpt`), an option raises them for one call, and the temporary files
/// go away with their request.
#[test]
fn web_request_parse_body_starts_from_the_server_limits() {
    let source = r#"<?php
if ($_SERVER['REQUEST_METHOD'] === 'GET') {
    $paths = file(__DIR__ . '/spooled.txt', FILE_IGNORE_NEW_LINES);
    echo count($paths), count(array_filter($paths, 'file_exists'));
    return;
}
try {
    [$_POST, $_FILES] = request_parse_body($_SERVER['REQUEST_URI'] === '/raised' ? ['max_file_uploads' => 2, 'max_input_vars' => 2] : null);
    foreach ($_FILES as $file) { file_put_contents(__DIR__ . '/spooled.txt', $file['tmp_name'] . "\n", FILE_APPEND); }
    echo implode(',', array_keys($_POST)), '|', implode(',', array_keys($_FILES));
} catch (RequestParseBodyException $e) {
    echo $e->getMessage();
}
"#;
    let dir = make_test_dir("web_request_parse_body_limits");
    let bin = compile_web_with_flags(&dir, source, "app", &["--web-isolation=pool", "--ini", "max_input_vars=1"]);
    let addr = format!("127.0.0.1:{}", free_port());
    let _server = spawn_server_with_args(&bin, &addr, "1", &["--max-file-uploads", "1"]);
    let field = |name: &'static str| (name, "x");
    let fields = body(&[
        field("Content-Disposition: form-data; name=\"field1\""),
        field("Content-Disposition: form-data; name=\"field2\""),
    ]);
    let files = body(&[
        field("Content-Disposition: form-data; name=\"file1\"; filename=\"file1.txt\""),
        field("Content-Disposition: form-data; name=\"file2\"; filename=\"file2.txt\""),
    ]);
    for (path, content, expected) in [
        ("/", &fields, "Input variables exceeded 1. To increase the limit change max_input_vars in php.ini."),
        ("/", &files, "Maximum number of allowable file uploads has been exceeded"),
        ("/raised", &fields, "field1,field2|"),
        ("/raised", &files, "|file1,file2"),
    ] {
        let response = http_request(&addr, "PUT", path, &[("Content-Type", MULTIPART)], content);
        assert_eq!(raw_response_body(&response), expected, "{path}");
    }
    assert_eq!(raw_response_body(&http_request(&addr, "GET", "/", &[], "")), "20");
}

/// `php://input` follows the body as php does: a multipart body goes to its parser and is not
/// kept, a urlencoded one stays readable, and a body read first leaves the call nothing to parse.
#[test]
fn web_request_parse_body_shares_the_body_with_php_input() {
    let source = r#"<?php
$read = fn() => strlen(file_get_contents('php://input'));
$first = $_SERVER['REQUEST_URI'] === '/read-first' ? $read() : '-';
[$post] = $_SERVER['REQUEST_METHOD'] === 'PUT' ? request_parse_body() : [$_POST];
echo json_encode([$first, array_keys($post), $read()]);
"#;
    let dir = make_test_dir("web_request_parse_body_input");
    let bin = compile_web(&dir, source, "app");
    let addr = format!("127.0.0.1:{}", free_port());
    let _server = spawn_server(&bin, &addr, "1");
    let multipart = body(&[("Content-Disposition: form-data; name=\"a\"", "x")]);
    let ask = |method: &str, path: &str, kind: &str, sent: &str| {
        raw_response_body(&http_request(&addr, method, path, &[("Content-Type", kind)], sent)).to_string()
    };
    assert_eq!(ask("PUT", "/", MULTIPART, &multipart), r#"["-",["a"],0]"#);
    assert_eq!(ask("POST", "/", MULTIPART, &multipart), r#"["-",["a"],0]"#);
    let form = "application/x-www-form-urlencoded";
    assert_eq!(ask("PUT", "/", form, "a=x"), r#"["-",["a"],3]"#);
    assert_eq!(ask("PUT", "/read-first", form, "a=x"), r#"[3,[],3]"#);
}

/// A raised `max_input_nesting_level` is honoured past the 512 levels `unserialize()` stops at by
/// default, so one deep field does not lose the request's whole form.
#[test]
fn web_request_parse_body_reads_deeply_nested_fields() {
    let source = r#"<?php
[$post] = request_parse_body();
$depth = 0;
for ($value = $post['a'] ?? null; is_array($value); $value = $value['x']) { $depth++; }
echo json_encode([$depth, $value, $post['b'] ?? null]);
"#;
    let dir = make_test_dir("web_request_parse_body_deep");
    let bin = compile_web_with_flags(&dir, source, "app", &["--ini", "max_input_nesting_level=1024"]);
    let addr = format!("127.0.0.1:{}", free_port());
    let _server = spawn_server(&bin, &addr, "1");
    let sent = format!("a{}=v&b=w", "[x]".repeat(600));
    let response = http_request(&addr, "PUT", "/", &[("Content-Type", FORM)], &sent);
    assert_eq!(raw_response_body(&response), r#"[600,"v","w"]"#);
}
