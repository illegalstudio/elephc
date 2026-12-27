//! Purpose:
//! End-to-end tests for the response functions in a `--web` handler: `header()`,
//! `header_remove()`, `headers_list()`, `headers_sent()`, `http_response_code()`, the cookie
//! functions and `ob_gzhandler()`.
//!
//! Called from:
//! - `tests/web_tests.rs` through Rust's integration test harness.
//!
//! Key details:
//! - `PHP_SRC_CASES` rewrites the php-src 8.5.10 tests that cover them; each case names
//!   its source, no `.phpt` file is read. They are built without PHP's startup `X-Powered-By` and
//!   default `Content-type`, which `response_defaults.rs` covers.
//! - One script table feeds two routers, one compiled and one that hands the script to `eval()`,
//!   so both paths are held to the same expectation at the cost of one compile each.
//! - The routers use the `pool` model, where the first output byte sends the head, as in PHP.

use super::*;

/// The start of the warning for an edit made after the head was sent.
const SENT: &str = "Warning: Cannot modify header information - headers already sent";
/// PHP's warning for a name that holds a colon.
const COLON: &str = "Warning: Header to delete may not contain colon.";

/// One script with the response it must produce.
struct Case {
    /// Request path and source: the php-src test name, then the script's position in it.
    path: &'static str,
    /// PHP statements, valid both in a `switch` arm and in `eval()`.
    script: &'static str,
    /// Every application header of the response, in order, names lowercased as hyper sends them.
    headers: &'static [&'static str],
    /// The body with the warnings removed.
    body: &'static str,
    /// How many times each warning appears: `(SENT, COLON)`.
    warnings: (usize, usize),
}

/// The php-src tests of the response functions.
const PHP_SRC_CASES: &[Case] = &[
    // sapi/cgi/tests/011.phpt: header_remove()
    Case { path: "/cgi-011/1", script: "", headers: &[], body: "", warnings: (0, 0) },
    Case { path: "/cgi-011/2", script: "header_remove();", headers: &[], body: "", warnings: (0, 0) },
    Case { path: "/cgi-011/3", script: r#"header_remove("X-Foo");"#, headers: &[], body: "", warnings: (0, 0) },
    Case { path: "/cgi-011/4", script: r#"header("X-Foo: Bar");"#, headers: &["x-foo: Bar"], body: "", warnings: (0, 0) },
    Case {
        path: "/cgi-011/5",
        script: r#"header("X-Foo: Bar"); header("X-Bar: Baz"); header_remove("X-Foo");"#,
        headers: &["x-bar: Baz"],
        body: "",
        warnings: (0, 0),
    },
    Case {
        path: "/cgi-011/6",
        script: r#"header("X-Foo: Bar"); header_remove("X-Foo: Bar");"#,
        headers: &["x-foo: Bar"],
        body: "",
        warnings: (0, 1),
    },
    Case {
        path: "/cgi-011/7",
        script: r#"header("X-Foo: Bar"); header_remove("X-Foo:");"#,
        headers: &["x-foo: Bar"],
        body: "",
        warnings: (0, 1),
    },
    Case { path: "/cgi-011/8", script: r#"header("X-Foo: Bar"); header_remove();"#, headers: &[], body: "", warnings: (0, 0) },
    Case { path: "/cgi-011/9", script: r#"header_remove("");"#, headers: &[], body: "", warnings: (0, 0) },
    Case { path: "/cgi-011/10", script: r#"header_remove(":");"#, headers: &[], body: "", warnings: (0, 1) },
    Case {
        path: "/cgi-011/11",
        script: r#"header("X-Foo: Bar"); echo "flush\n"; flush(); header_remove("X-Foo");"#,
        headers: &["x-foo: Bar"],
        body: "flush\n",
        warnings: (1, 0),
    },
    // sapi/cgi/tests/bug61605.phpt: header_remove() does not remove all headers
    Case {
        path: "/cgi-bug61605",
        script: r#"header("A: first");
            header("A: second", TRUE);
            $headers1 = headers_list();
            header("A: third", FALSE);
            $headers2 = headers_list();
            header_remove("A");
            $headers3 = headers_list();
            print_r($headers1); print_r($headers2); print_r($headers3);"#,
        headers: &[],
        body: "Array\n(\n    [0] => A: second\n)\nArray\n(\n    [0] => A: second\n    [1] => A: third\n)\nArray\n(\n)\n",
        warnings: (0, 0),
    },
    // ext/standard/tests/general_functions/gh21018.phpt: header() removes headers with the same prefix
    Case {
        path: "/standard-gh21018",
        script: "header('a: 1'); header('a-test: 1'); header('a: 1'); var_dump(headers_list());",
        headers: &["a-test: 1", "a: 1"],
        body: "array(2) {\n  [0]=>\n  string(9) \"a-test: 1\"\n  [1]=>\n  string(4) \"a: 1\"\n}\n",
        warnings: (0, 0),
    },
    // ext/standard/tests/general_functions/head.phpt: header() and friends. That test runs in the
    // CLI SAPI, whose list stays empty; a server SAPI lists the accepted line without a colon.
    Case {
        path: "/standard-head",
        script: r#"$v1 = headers_sent();
            $v2 = headers_list();
            var_dump(header("HTTP 1.0", true, 200));
            var_dump($v1);
            var_dump($v2);
            var_dump(header(""));
            var_dump(header("", true));
            var_dump(headers_sent());
            var_dump(headers_list());
            var_dump(header("HTTP blah"));
            var_dump(header("HTTP blah", true));
            var_dump(headers_sent());
            var_dump(headers_list());
            echo "Done\n";"#,
        headers: &[],
        body: "NULL\nbool(false)\narray(0) {\n}\nNULL\nNULL\nbool(true)\narray(1) {\n  [0]=>\n  string(8) \"HTTP 1.0\"\n}\nNULL\nNULL\nbool(true)\narray(1) {\n  [0]=>\n  string(8) \"HTTP 1.0\"\n}\nDone\n",
        warnings: (4, 0),
    },
    // ext/standard/tests/general_functions/bug60227_1.phpt, with the texts of _2, _3 and _4
    Case {
        path: "/standard-bug60227",
        script: r#"ob_start();
            header("X-Foo1: a");
            header("X-Foo2: b\n ");
            header("X-Foo3: c\r\n ");
            header("X-Foo4: d\r ");
            foreach (["X-Foo5: e\rSet-Cookie: ID=123", "X-Foo6: e\n foo", "X-foo: e\n\rfoo", "X-foo: e\r\nfoo"] as $line) {
                header($line);
                echo str_contains(error_get_last()["message"], "Header may not contain more than a single header, new line detected") ? "refused," : "missed,";
                error_clear_last();
            }"#,
        headers: &["x-foo1: a", "x-foo2: b", "x-foo3: c", "x-foo4: d"],
        body: "refused,refused,refused,refused,",
        warnings: (0, 0),
    },
    // sapi/fpm/tests/gh12385.phpt: flush() forces the headers out
    Case {
        path: "/fpm-gh12385",
        script: r#"header("X-Test: 12345"); flush(); var_dump(headers_sent());"#,
        headers: &["x-test: 12345"],
        body: "bool(true)\n",
        warnings: (0, 0),
    },
    // ext/standard/tests/network/setcookie.phpt
    Case {
        path: "/standard-setcookie",
        script: r#"setcookie('name');
            setcookie('name', '');
            setcookie('name', 'value');
            setcookie('name', 'space value');
            setcookie('name', 'value', 0);
            setcookie('name', 'value', $tsp = time() + 5);
            setcookie('name', 'value', $tsn = time() - 6);
            setcookie('name', 'value', $tsc = time());
            setcookie('name', 'value', 0, '/path/');
            setcookie('name', 'value', 0, '', 'domain.tld');
            setcookie('name', 'value', 0, '', '', TRUE);
            setcookie('name', 'value', 0, '', '', FALSE, TRUE);
            setcookie('name', 'value', ['expires' => $tsp]);
            setcookie('name', 'value', ['expires' => $tsn, 'path' => '/path/', 'domain' => 'domain.tld', 'secure' => true, 'httponly' => true, 'samesite' => 'Strict']);
            setcookie('name', 'value', ['secure' => true, 'partitioned' => true]);
            $lines = implode("\n", headers_list());
            header_remove('Set-Cookie');
            // The dates become names, and a second that rolls over is absorbed as in php-src.
            foreach (['past' => $tsn, 'future' => $tsp, 'now' => $tsc] as $label => $time) {
                $lines = str_replace(date('D, d M Y H:i:s', $time), $label, $lines);
            }
            echo str_replace('Max-Age=4', 'Max-Age=5', $lines), "\n", count(headers_list());"#,
        headers: &[],
        body: "Set-Cookie: name=deleted; expires=Thu, 01 Jan 1970 00:00:01 GMT; Max-Age=0\n\
            Set-Cookie: name=deleted; expires=Thu, 01 Jan 1970 00:00:01 GMT; Max-Age=0\n\
            Set-Cookie: name=value\nSet-Cookie: name=space%20value\nSet-Cookie: name=value\n\
            Set-Cookie: name=value; expires=future GMT; Max-Age=5\n\
            Set-Cookie: name=value; expires=past GMT; Max-Age=0\n\
            Set-Cookie: name=value; expires=now GMT; Max-Age=0\n\
            Set-Cookie: name=value; path=/path/\nSet-Cookie: name=value; domain=domain.tld\n\
            Set-Cookie: name=value; secure\nSet-Cookie: name=value; HttpOnly\n\
            Set-Cookie: name=value; expires=future GMT; Max-Age=5\n\
            Set-Cookie: name=value; expires=past GMT; Max-Age=0; path=/path/; domain=domain.tld; secure; HttpOnly; SameSite=Strict\n\
            Set-Cookie: name=value; secure; Partitioned\n0",
        warnings: (0, 0),
    },
    // ext/standard/tests/network/setcookie_error.phpt
    Case {
        path: "/standard-setcookie-error",
        script: r#"ob_start();
            foreach ([[''], ['invalid='], ['name', 'invalid;'], ['name', 'value', 100, 'invalid;'],
                ['name', 'value', 100, 'path', 'invalid;'], ['name', 'value', 315328464000]] as $arguments) {
                try { setcookie(...$arguments); } catch (\ValueError $e) { echo $e->getMessage() . "\n"; }
            }
            var_dump(headers_list());"#,
        headers: &["set-cookie: name=invalid%3B"],
        body: concat!(
            "setcookie(): Argument #1 ($name) must not be empty\n",
            r#"setcookie(): Argument #1 ($name) cannot contain "=", ",", ";", " ", "\t", "\r", "\n", "\013", or "\014""#, "\n",
            r#"setcookie(): "path" option cannot contain ",", ";", " ", "\t", "\r", "\n", "\013", or "\014""#, "\n",
            r#"setcookie(): "domain" option cannot contain ",", ";", " ", "\t", "\r", "\n", "\013", or "\014""#, "\n",
            r#"setcookie(): "expires" option cannot have a year greater than 9999"#, "\n",
            "array(1) {\n  [0]=>\n  string(27) \"Set-Cookie: name=invalid%3B\"\n}\n",
        ),
        warnings: (0, 0),
    },
    // ext/standard/tests/network/setrawcookie_error.phpt
    Case {
        path: "/standard-setrawcookie-error",
        script: r#"ob_start();
            foreach ([[''], ['invalid='], ['name', 'invalid;'], ['name', 'value', 100, 'invalid;'],
                ['name', 'value', 100, 'path', 'invalid;'], ['name', 'value', 315328464000]] as $arguments) {
                try { setrawcookie(...$arguments); } catch (\ValueError $e) { echo $e->getMessage() . "\n"; }
            }
            var_dump(headers_list());"#,
        headers: &[],
        body: concat!(
            "setrawcookie(): Argument #1 ($name) must not be empty\n",
            r#"setrawcookie(): Argument #1 ($name) cannot contain "=", ",", ";", " ", "\t", "\r", "\n", "\013", or "\014""#, "\n",
            r#"setrawcookie(): Argument #2 ($value) cannot contain ",", ";", " ", "\t", "\r", "\n", "\013", or "\014""#, "\n",
            r#"setrawcookie(): "path" option cannot contain ",", ";", " ", "\t", "\r", "\n", "\013", or "\014""#, "\n",
            r#"setrawcookie(): "domain" option cannot contain ",", ";", " ", "\t", "\r", "\n", "\013", or "\014""#, "\n",
            r#"setrawcookie(): "expires" option cannot have a year greater than 9999"#, "\n",
            "array(0) {\n}\n",
        ),
        warnings: (0, 0),
    },
    // ext/standard/tests/network/setcookie_array_option_error.phpt
    Case {
        path: "/standard-setcookie-array-option-error",
        script: r#"ob_start();
            foreach ([['unknown_key' => 'only'], [0 => 'numeric_key'], ['path' => '/path/', 'foo' => 'bar'],
                ['path' => '/;/'], ['path' => '/path/', 'domain' => 'ba;r'], ['partitioned' => true],
                ['expires' => 315328464000]] as $options) {
                try { setcookie('name', 'value', $options); } catch (\ValueError $e) { echo $e->getMessage() . "\n"; }
            }
            try {
                setcookie('name4', 'value4', [], "path", "domain.tld", true, true);
            } catch (\ArgumentCountError $e) {
                echo $e->getMessage() . "\n";
            }
            var_dump(headers_list());"#,
        headers: &[],
        body: concat!(
            r#"setcookie(): option "unknown_key" is invalid"#, "\n",
            "setcookie(): option array cannot have numeric keys\n",
            r#"setcookie(): option "foo" is invalid"#, "\n",
            r#"setcookie(): "path" option cannot contain ",", ";", " ", "\t", "\r", "\n", "\013", or "\014""#, "\n",
            r#"setcookie(): "domain" option cannot contain ",", ";", " ", "\t", "\r", "\n", "\013", or "\014""#, "\n",
            r#"setcookie(): "partitioned" option cannot be used without "secure" option"#, "\n",
            r#"setcookie(): "expires" option cannot have a year greater than 9999"#, "\n",
            "setcookie(): Expects exactly 3 arguments when argument #3 ($expires_or_options) is an array\n",
            "array(0) {\n}\n",
        ),
        warnings: (0, 0),
    },
    // ext/standard/tests/network/setcookie_option_case_variant_leak.phpt
    Case {
        path: "/standard-setcookie-option-case-variant-leak",
        script: r#"$base = memory_get_usage();
            for ($i = 0; $i < 500; $i++) {
                @setcookie('name', 'value', ['path' => '/aaaaaaaaaaaaaaaa' . $i, 'Path' => '/bbbbbbbbbbbbbbbb' . $i]);
                if ($i === 499) { echo headers_list()[0], "\n"; }
                @header_remove();
            }
            var_dump(memory_get_usage() - $base < 5000);"#,
        headers: &["set-cookie: name=value; path=/bbbbbbbbbbbbbbbb499"],
        body: "Set-Cookie: name=value; path=/bbbbbbbbbbbbbbbb499\nbool(true)\n",
        warnings: (0, 0),
    },
    // ext/standard/tests/setrawcookie_basic_001.phpt and setrawcookie_basic_002.phpt
    Case {
        path: "/standard-setrawcookie-basic",
        script: r#"$first = setrawcookie('cookie_name', rawurlencode('cookie_content'));
            echo 'output' . PHP_EOL;
            var_dump($first, @setrawcookie('cookie_name', rawurlencode('cookie_content')));"#,
        headers: &["set-cookie: cookie_name=cookie_content"],
        body: "output\nbool(true)\nbool(false)\n",
        warnings: (0, 0),
    },
    // ext/zlib/tests/bug65391.phpt: ob_gzhandler adds its Vary header beside the script's
    Case {
        path: "/zlib-bug65391",
        script: r#"header("Vary: Cookie"); ob_start("ob_gzhandler"); ob_flush(); print_r(headers_list()); ob_end_flush();"#,
        headers: &["vary: Cookie", "vary: Accept-Encoding"],
        body: "Array\n(\n    [0] => Vary: Cookie\n    [1] => Vary: Accept-Encoding\n)\n",
        warnings: (0, 0),
    },
];

/// What php-src does not test: name forms, null, callables, warning handling and the status.
const CASES: &[Case] = &[
    Case {
        path: "/names",
        script: r#"header("X-A: 1"); header("X-A: 2", false); header("X-Ab: 3"); header("X-B: 4");
            \HEADER_REMOVE("x-a"); header_remove(name: "X-B \r\n"); header_remove("X-Missing");
            echo implode("|", \Headers_List());"#,
        headers: &["x-ab: 3"],
        body: "X-Ab: 3",
        warnings: (0, 0),
    },
    Case { path: "/null", script: r#"header("X-A: 1"); header_remove(null); echo count(headers_list());"#, headers: &[], body: "0", warnings: (0, 0) },
    // `?q=` selects the name at run time: absent is null, empty is an empty string.
    Case {
        path: "/runtime-null",
        script: r#"header("X-A: 1"); header_remove($_GET["q"] ?? null); echo count(headers_list());"#,
        headers: &[],
        body: "0",
        warnings: (0, 0),
    },
    Case {
        path: "/runtime-empty?q=",
        script: r#"header("X-A: 1"); header_remove($_GET["q"] ?? null); echo count(headers_list());"#,
        headers: &["x-a: 1"],
        body: "1",
        warnings: (0, 0),
    },
    Case {
        path: "/nullable-parameter",
        script: r#"header("X-A: 1"); header("X-B: 2"); remove_named("X-A"); $named = count(headers_list());
            remove_named(null); echo $named, count(headers_list());"#,
        headers: &[],
        body: "10",
        warnings: (0, 0),
    },
    Case {
        path: "/numeric-name",
        script: r#"header("12: a"); header("X-A: 1"); header_remove(12); echo implode("|", headers_list());"#,
        headers: &["x-a: 1"],
        body: "X-A: 1",
        warnings: (0, 0),
    },
    Case {
        path: "/callables",
        script: r#"header("X-A: 1"); header("X-B: 2"); header("X-C: 3");
            $remove = header_remove(...); $remove("X-A"); call_user_func("header_remove", "X-B");
            $list = headers_list(...); $left = implode("|", $list());
            call_user_func("header_remove", null); $none = count(call_user_func("headers_list"));
            header("X-D: 4"); $remove(); echo $left, ";", $none, count($list());"#,
        headers: &[],
        body: "X-C: 3;00",
        warnings: (0, 0),
    },
    Case {
        path: "/silenced",
        script: r#"header("X-A: 1"); @header_remove("X-A:"); echo "ok";"#,
        headers: &["x-a: 1"],
        body: "ok",
        warnings: (0, 0),
    },
    Case {
        path: "/throwing-handler",
        script: r#"header("X-A: 1");
            set_error_handler(function ($level, $message) { throw new RuntimeException($level . ":" . $message); });
            try { header_remove("X-A:"); echo "missed"; } catch (RuntimeException $e) { echo $e->getMessage(); }
            restore_error_handler();"#,
        headers: &["x-a: 1"],
        body: "2:Header to delete may not contain colon.",
        warnings: (0, 0),
    },
    Case {
        path: "/status",
        script: r#"header("Location: /next"); header_remove("Location"); echo http_response_code();"#,
        headers: &[],
        body: "302",
        warnings: (0, 0),
    },
    Case {
        path: "/spelling",
        script: r#"header("X-A:1"); header("X-B:   2  "); echo implode("|", headers_list());"#,
        headers: &["x-a: 1", "x-b: 2"],
        body: "X-A:1|X-B:   2",
        warnings: (0, 0),
    },
    Case {
        path: "/stringable",
        script: r#"$name = new Named("X-A"); header(new Named("X-A: 1")); header(new Named("X-B: 2"), false);
            header_remove($name); echo implode("|", headers_list());"#,
        headers: &["x-b: 2"],
        body: "X-B: 2",
        warnings: (0, 0),
    },
    Case {
        path: "/added",
        script: r#"header("X-A: 1", true, 202); header("X-A: 2"); header("X-A: 3", false);
            call_user_func("header", "X-B: 4"); header(header: "X-C: 5", response_code: 203);
            echo implode(":", [http_response_code(), http_response_code(201), http_response_code()]);"#,
        headers: &["x-a: 2", "x-a: 3", "x-b: 4", "x-c: 5"],
        body: "203:203:201",
        warnings: (0, 0),
    },
    Case {
        path: "/sent",
        script: r#"$file = $line = "kept"; ob_start(); echo "a";
            echo json_encode([headers_sent($file, $line), $file, $line]); $inner = ob_get_contents();
            ob_end_clean(); echo $inner; $sent = headers_sent($file, $line);
            echo $sent ? "sent" : "unsent", strtok(basename($file), "("), $line > 0 ? ":line" : ":none";"#,
        headers: &[],
        body: "a[false,\"\",0]sentapp.php:line",
        warnings: (0, 0),
    },
    Case {
        path: "/late-status",
        script: r#"echo "a"; var_dump(@http_response_code(418), http_response_code());"#,
        headers: &[],
        body: "abool(false)\nint(200)\n",
        warnings: (0, 0),
    },
    // A late edit warns every time and the list keeps what was sent.
    Case {
        path: "/late",
        script: r#"header("X-A: 1"); echo "a"; header_remove(); header_remove("X-A"); echo implode("|", headers_list());"#,
        headers: &["x-a: 1"],
        body: "aX-A: 1",
        warnings: (2, 0),
    },
];

/// Splits a response into its application headers and its body.
pub(super) fn application_response(response: &str) -> (Vec<String>, String) {
    let (head, body) = response.split_once("\r\n\r\n").expect("response head");
    let headers = head
        .lines()
        .skip(1)
        .filter(|line| {
            let name = line.split(':').next().unwrap_or_default().to_ascii_lowercase();
            !["date", "content-length", "transfer-encoding", "connection"].contains(&name.as_str())
        })
        .map(str::to_string)
        .collect();
    (headers, body.to_string())
}

/// Removes every displayed warning from a body and counts the two known ones.
pub(super) fn split_warnings(body: &str) -> (String, (usize, usize)) {
    let counts = (body.matches(SENT).count(), body.matches(COLON).count());
    let mut rest = String::new();
    let mut remaining = body;
    while let Some(start) = remaining.find("\nWarning: ") {
        rest.push_str(&remaining[..start]);
        let after = &remaining[start + 1..];
        remaining = after.find('\n').map_or("", |end| &after[end + 1..]);
    }
    rest.push_str(remaining);
    (rest, counts)
}

/// Serves every case from `source` and compares headers, body and warnings.
fn assert_cases(name: &str, source: &str) {
    let dir = make_test_dir(name);
    let flags = ["--web-isolation=pool", "--ini", "expose_php=0", "--ini", "default_mimetype="];
    let bin = compile_web_with_flags(&dir, source, "app", &flags);
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let mut child = spawn_server(&bin, &addr, "1");
    let responses: Vec<_> = PHP_SRC_CASES
        .iter()
        .chain(CASES)
        .map(|case| (case, http_request(&addr, "GET", case.path, &[], "")))
        .collect();
    let _ = child.kill();
    let _ = child.wait();
    let mut failures = Vec::new();
    for (case, response) in responses {
        let (headers, body) = application_response(&response);
        let (body, warnings) = split_warnings(&body);
        if headers != case.headers || body != case.body || warnings != case.warnings {
            failures.push(format!("{}: {response:?}", case.path));
        }
    }
    assert!(failures.is_empty(), "{name}:\n{}", failures.join("\n"));
}

/// The declarations both routers share.
const DECLARATIONS: &str = "function remove_named(?string $name): void { header_remove($name); }
class Named { public function __construct(private string $text) {} public function __toString(): string { return $this->text; } }
";

/// Compiled scripts edit and list the pending headers as PHP does.
#[test]
fn web_response_functions_match_php_in_compiled_code() {
    let mut source = format!("<?php\n{DECLARATIONS}switch (strtok($_SERVER['REQUEST_URI'], '?')) {{\n");
    for case in PHP_SRC_CASES.iter().chain(CASES) {
        let path = case.path.split('?').next().unwrap();
        source.push_str(&format!("case '{path}': {} break;\n", case.script));
    }
    source.push_str("}\n");
    assert_cases("web_response_headers_compiled", &source);
}

/// Scripts known only at run time go through the interpreter and edit the same list.
#[test]
fn web_response_functions_match_php_in_eval_code() {
    let mut source = format!("<?php\n{DECLARATIONS}$scripts = [\n");
    for case in PHP_SRC_CASES.iter().chain(CASES) {
        let path = case.path.split('?').next().unwrap();
        source.push_str(&format!("'{path}' => <<<'CODE'\n{}\nCODE,\n", case.script));
    }
    source.push_str("];\neval($scripts[strtok($_SERVER['REQUEST_URI'], '?')]);\n");
    assert_cases("web_response_headers_eval", &source);
}

/// Compiled and interpreted calls share one list, and the next request starts from an empty one,
/// in the default `worker` model. The first output freezes the list there too, as for `header()`.
#[test]
fn web_response_header_list_is_shared_with_eval_and_reset_per_request() {
    let dir = make_test_dir("web_response_headers_shared");
    let source = r#"<?php
$first = count(headers_list());
header("X-Compiled: 1");
header("X-Kept: 2");
$code = $_GET["code"] ?? '$seen = implode("|", headers_list()); header_remove("x-compiled");';
eval($code);
echo $first, ";", $seen, ";", implode("|", headers_list());
header_remove("X-Kept");
"#;
    let bin = compile_web_with_flags(&dir, source, "app", &["--ini", "expose_php=0", "--ini", "default_mimetype="]);
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let mut child = spawn_server(&bin, &addr, "1");
    let responses = [http_request(&addr, "GET", "/", &[], ""), http_request(&addr, "GET", "/", &[], "")];
    let _ = child.kill();
    let _ = child.wait();
    for response in &responses {
        let (headers, body) = application_response(response);
        assert_eq!(headers, ["x-kept: 2"], "{response:?}");
        let (body, warnings) = split_warnings(&body);
        assert_eq!(body, "0;X-Compiled: 1|X-Kept: 2;X-Kept: 2", "{response:?}");
        assert_eq!(warnings, (1, 0), "{response:?}");
    }
}

/// Rewrites the php-src session tests that read their cookie through `headers_list()`:
/// `ext/session/tests/gh9200.phpt` (the regular expression becomes plain string checks) and
/// `ext/session/tests/session_regenerate_id_cookie.phpt`.
#[test]
fn web_headers_list_reports_session_cookies() {
    let dir = make_test_dir("web_response_headers_session");
    let source = r#"<?php
function find_cookie_header() {
    $headers = headers_list();
    $target  = "Set-Cookie: PHPSESSID=";
    foreach ($headers as $h) {
        if (strstr($h, $target) !== FALSE) {
            return TRUE;
        }
    }
    var_dump($headers);
    return FALSE;
}
if ($_SERVER['REQUEST_URI'] === '/gh9200') {
    session_set_cookie_params(3600);
    session_name("foo");
    session_id('bar');
    session_start();
    foreach (headers_list() as $header) {
        if (str_starts_with($header, 'Set-Cookie: foo=bar; expires=') && str_contains($header, ' GMT; Max-Age=3600; path=/')) {
            echo "Success", PHP_EOL;
            exit;
        }
    }
    echo "Fail", PHP_EOL;
    var_dump(headers_list());
    exit;
}
ob_start();
var_dump(session_start());
var_dump(find_cookie_header());
$id = session_id();
var_dump(session_regenerate_id());
var_dump(find_cookie_header());
var_dump($id !== session_id());
var_dump(strlen(session_id()));
var_dump(session_destroy());
ob_end_flush();
"#;
    let bin = compile_web_with_flags(&dir, source, "app", &["--ini", "expose_php=0", "--ini", "default_mimetype="]);
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let mut child = spawn_server(&bin, &addr, "1");
    let gh9200 = http_request(&addr, "GET", "/gh9200", &[], "");
    let regenerate = http_request(&addr, "GET", "/regenerate", &[], "");
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(raw_response_body(&gh9200), "Success\n", "{gh9200:?}");
    assert_eq!(
        raw_response_body(&regenerate),
        "bool(true)\nbool(true)\nbool(true)\nbool(true)\nbool(true)\nint(32)\nbool(true)\n",
        "{regenerate:?}"
    );
}

/// Verifies output handlers still read a static local used by reference and a global whose
/// reference went into an argument array, on every request.
#[test]
fn web_output_handlers_read_referenced_statics_and_globals() {
    let dir = make_test_dir("web_handler_referenced_roots");
    let source = r#"<?php
class Noisy { function __construct(public string $n) {} }
function reffed(string $v = "") { static $s = "init"; $r = &$s; if ($v !== "") $r = $v; return $s; }
function reffedArr(string $v = "") { static $s = []; $r = &$s; if ($v !== "") $r[] = $v; return json_encode($s); }
function reffedInt($v = 0) { static $s = 0; $r = &$s; $r += $v; return $s; }
function holder($v = null) { static $o; $r = &$o; if ($v) $r = $v; return $o ? $o->n : "none"; }
$a = ["x"]; $s = "str";
function take(array $args) { $args[0][] = "y"; $args[1] .= "!"; }
$args = [&$a, &$s]; take($args);
ob_start(function (string $buf) {
    global $a, $s;
    return $buf . "|" . reffed() . "," . reffedArr() . "," . reffedInt() . "," . holder() . "," . json_encode([$a, $s]);
});
reffed("set"); reffedArr("a"); reffedInt(5); holder(new Noisy("object"));
echo "body";
"#;
    let bin = compile_web(&dir, source, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let mut child = spawn_server(&bin, &addr, "1");
    let responses: Vec<String> = (0..3).map(|_| http_request(&addr, "GET", "/", &[], "")).collect();
    let _ = child.kill();
    let _ = child.wait();
    for response in responses {
        assert_eq!(
            raw_response_body(&response),
            r#"body|set,["a"],5,object,[["x","y"],"str!"]"#,
            "{response:?}"
        );
    }
}

/// Verifies a locale a request sets is gone at the next request, which starts with PHP's.
#[test]
fn web_locale_is_restored_between_requests() {
    let dir = make_test_dir("web_locale_reset");
    let source = r#"<?php
echo setlocale(LC_ALL, "0"), "\n";
setlocale(LC_ALL, "C.UTF-8");
"#;
    let bin = compile_web(&dir, source, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let mut child = spawn_server(&bin, &addr, "1");
    let first = http_request(&addr, "GET", "/", &[], "");
    let second = http_request(&addr, "GET", "/", &[], "");
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(raw_response_body(&first), raw_response_body(&second), "{first:?} {second:?}");
}
