//! Purpose:
//! End-to-end tests for the response functions in a command-line program: `headers_sent()`,
//! `http_response_code()`, `header()`, the cookie functions and `ob_gzhandler()`.
//!
//! Called from:
//! - `cargo test --test codegen_tests_ext` through Rust's test harness.
//!
//! Key details:
//! - php-src 8.5.10 tests are rewritten here, each naming its source; no `.phpt` file is read.
//! - `tests/web/response_headers.rs` covers the same functions on a real HTTP response.

use crate::support::*;

/// Runs a program and returns its output with displayed diagnostics in place.
fn run(source: &str) -> String {
    let output = compile_and_run_capture_merged(source);
    assert!(output.success, "{}{}", output.stdout, output.stderr);
    output.stdout
}

/// Moves a program into an `eval()` whose text the compiler cannot see.
fn interpreted(source: &str) -> String {
    let body = source.strip_prefix("<?php\n").expect("a fixture opens with its tag");
    format!("<?php\n$code = <<<'CODE'\n{body}\nCODE;\neval($argc > 0 ? $code : '');\n")
}

/// Rewrites `ext/standard/tests/general_functions/http_response_code.phpt`,
/// `Zend/tests/output_started_at_eval.phpt` and
/// `ext/zlib/tests/bug61443.phpt`.
#[test]
fn test_response_state_matches_php_src() {
    let out = run(r#"<?php
var_dump(http_response_code(), http_response_code(201), http_response_code());
echo "Now we've sent the headers\n";
var_dump(http_response_code(500));
"#);
    let (before, late) = out.split_once("\n\nWarning: http_response_code(): Cannot set response code - headers already sent (output started at ").expect(&out);
    assert_eq!(before, "bool(false)\nbool(true)\nint(201)\nNow we've sent the headers");
    assert!(late.contains(".php:2) in "), "{out}");
    assert!(late.ends_with(" on line 4\nbool(false)\n"), "{out}");

    let out = run("<?php\neval('echo \"Foo\\n\";');\nheader('Foo: Bar');\n");
    assert!(
        out.starts_with("Foo\n\nWarning: Cannot modify header information - headers already sent by (output started at "),
        "{out}"
    );
    assert!(out.contains(".php(2) : eval()'d code:1) in "), "{out}");
    assert!(out.ends_with(" on line 3\n"), "{out}");

    let out = run(r#"<?php
ob_start(); echo "foo\n"; ob_get_clean();
if(!headers_sent()) ini_set('zlib.output_compression', true); echo "end\n";
?>
DONE
"#);
    assert_eq!(out, "end\nDONE\n");
}

/// `headers_sent()` always writes both references, ignores buffered output, keeps the first
/// output's line, and works by name, as a callable and with one argument.
#[test]
fn test_headers_sent_reports_the_first_output() {
    let out = run(r#"<?php
namespace App;
function status(): int { return http_response_code(404) ? http_response_code() : 0; }
ob_start();
$file = 7;
$line = "x";
echo "";
$before = headers_sent($file, $line);
$seen = [$before, $file, $line, status()];
ob_end_flush();
print "";
echo "first\n"; echo "second\n";
\Headers_Sent(line: $line);
var_dump($seen, headers_sent($file), basename($file) !== "", $line);
$check = headers_sent(...);
var_dump($check(), call_user_func("headers_sent"), function_exists("HEADERS_SENT"));
"#);
    assert_eq!(
        out,
        "first\nsecond\narray(4) {\n  [0]=>\n  bool(false)\n  [1]=>\n  string(0) \"\"\n  [2]=>\n  int(0)\n  [3]=>\n  int(404)\n}\n\
         bool(true)\nbool(true)\nint(12)\nbool(true)\nbool(true)\nbool(true)\n"
    );
}

/// The late warnings obey `@` and a user error handler, and release what they allocate.
#[test]
fn test_late_response_edits_warn_like_php() {
    let output = compile_and_run_with_heap_debug(r#"<?php
class Line { public function __toString(): string { return "X-Line: " . strlen("abc"); } }
echo "a\n";
@header(new Line());
set_error_handler(function ($level, $message) { echo $level, ":", preg_match('/started at .+:3\)$/', $message), "\n"; return true; });
header(new Line());
header_remove(new Line());
$lines = [1, new Line(), "X-B: " . strlen("ab")];
header($lines[1]);
header($lines[2]);
header_remove($lines[1]);
var_dump(http_response_code(500), setcookie("a", "b"), @setrawcookie("a"));
restore_error_handler();
"#);
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, "a\n2:1\n2:1\n2:1\n2:1\n2:1\n2:1\n2:1\n2:1\nbool(false)\nbool(false)\nbool(false)\n");
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// `ob_gzhandler()` compresses with the encoding the client accepts. Covers php-src's
/// `ext/zlib/tests/ob_004.phpt`, `gh7953.phpt`, `ob_gzhandler_legacy_002.phpt`, `bug61820.phpt`
/// and `tests/output/bug60282.phpt`.
#[test]
fn test_ob_gzhandler_compresses_for_the_client() {
    let source = r#"<?php
function served(callable $body): string {
    ob_start();
    ob_start("ob_gzhandler");
    $body();
    ob_end_flush();
    return (string) ob_get_clean();
}
$once = served(function () { echo "hi\n"; });
$flushed = served(function () { ob_clean(); echo "dropped"; ob_clean(); echo "Hello "; ob_flush(); echo "World"; });
if (getenv("HTTP_ACCEPT_ENCODING") === "deflate") {
    var_dump(gzuncompress($once), gzuncompress($flushed));
} elseif (str_contains((string) getenv("HTTP_ACCEPT_ENCODING"), "gzip")) {
    foreach ([$once, $flushed] as $page) {
        $text = gzinflate(substr($page, 10, -8));
        $tail = unpack("Vcrc/Vlength", substr($page, -8));
        var_dump(bin2hex(substr($page, 0, 10)), $text, $tail["crc"] === crc32($text), $tail["length"] === strlen($text));
    }
} else {
    var_dump($once, $flushed, ob_gzhandler("", PHP_OUTPUT_HANDLER_START));
}
"#;
    let member = |text: &str| {
        format!("string(20) \"1f8b0800000000000003\"\nstring({}) \"{text}\"\nbool(true)\nbool(true)\n", text.len())
    };
    for (accept, expected) in [
        ("gzip, deflate", member("hi\n") + &member("Hello World")),
        ("deflate", "string(3) \"hi\n\"\nstring(11) \"Hello World\"\n".to_string()),
        ("", "string(3) \"hi\n\"\nstring(11) \"Hello World\"\nbool(false)\n".to_string()),
    ] {
        // The interpreted program does not name the handler outside the evaluated text.
        for source in [source, &interpreted(source)] {
            let output = compile_and_run_capture_with_env(source, &[("HTTP_ACCEPT_ENCODING", accept.as_ref())]);
            assert!(output.success, "{accept}: {}", output.stderr);
            assert_eq!(output.stdout, expected, "{accept}: {}", output.stderr);
        }
    }
}

/// Flushed text leaves `ob_gzhandler()` at once, and the bytes sent so far already decode.
#[test]
fn test_ob_gzhandler_sends_each_flush() {
    let source = r#"<?php
ob_start();
ob_start("ob_gzhandler");
$seen = [];
foreach (["first ", "second "] as $text) {
    echo $text;
    ob_flush();
    $seen[] = ob_get_status(true)[0]["buffer_used"];
}
echo "third";
ob_end_flush();
$page = ob_get_clean();
echo json_encode([$seen[0] > 10, $seen[1] > $seen[0], strlen($page) > $seen[1]])
    . json_encode(str_ends_with(substr($page, 0, $seen[0]), "\x00\x00\xff\xff")) . gzinflate(substr($page, 10, -8));
"#;
    for source in [source, &interpreted(source)] {
        let output = compile_and_run_capture_with_env(source, &[("HTTP_ACCEPT_ENCODING", "gzip".as_ref())]);
        assert!(output.success, "{}", output.stderr);
        assert_eq!(output.stdout, "[true,true,true]truefirst second third");
    }
}

/// A page sent in many parts costs the memory of one part, and its checksum still covers all of
/// them, in both formats. The parts are explicit flushes, then buffers written because they are full.
#[test]
fn test_ob_gzhandler_keeps_nothing_it_has_sent() {
    let source = r#"<?php
ob_start();
ob_start("ob_gzhandler"CHUNK);
$part = str_repeat("0123456789abcdef", 1024);
$before = memory_get_peak_usage();
for ($i = 0; $i < 64; $i++) {
    echo $part, $i;
    FLUSH
}
$grown = memory_get_peak_usage() - $before;
ob_end_flush();
$page = (string) ob_get_clean();
$expected = "";
for ($i = 0; $i < 64; $i++) {
    $expected .= $part . $i;
}
if (getenv("HTTP_ACCEPT_ENCODING") === "deflate") {
    $same = gzinflate(substr($page, 2, -4)) === $expected
        && substr($page, -4) === substr(gzcompress($expected, 0), -4);
} else {
    $tail = unpack("Vcrc/Vlength", substr($page, -8));
    $same = $tail["crc"] === crc32($expected) && $tail["length"] === strlen($expected);
}
echo json_encode([$same, $grown < strlen($expected) / 2]);
"#;
    for accept in ["gzip", "deflate"] {
        for (chunk, flush) in [("", "ob_flush();"), (", 4096", "")] {
            let source = source.replace("CHUNK", chunk).replace("FLUSH", flush);
            let output = compile_and_run_capture_with_env(&source, &[("HTTP_ACCEPT_ENCODING", accept.as_ref())]);
            assert!(output.success, "{accept}{chunk}: {}", output.stderr);
            assert_eq!(output.stdout, "[true,true]", "{accept}{chunk}");
        }
    }
}

/// The notice that follows a refused handler obeys `@` and names its place, as the warning does.
#[test]
fn test_refused_output_handler_notice_is_an_ordinary_diagnostic() {
    let output = compile_and_run_capture_with_env(
        r#"<?php
ob_start("ob_gzhandler");
var_dump(@ob_start("ob_gzhandler"));
echo error_get_last()["message"], "\n";
var_dump(ob_start("ob_gzhandler"));
"#,
        &[("HTTP_ACCEPT_ENCODING", "".as_ref())],
    );
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, "bool(false)\nob_start(): Failed to create buffer\nbool(false)\n");
    // The harness displays diagnostics on stderr, and only the call without `@` has any.
    let shown = output.stderr;
    assert_eq!(shown.matches("Warning: ob_start(): Output handler 'ob_gzhandler' cannot be used twice in ").count(), 1, "{shown}");
    assert_eq!(shown.matches("Notice: ob_start(): Failed to create buffer in ").count(), 1, "{shown}");
}

/// The text of a `Stringable` line or name is freed when the warning it causes in `eval()` becomes
/// an exception.
#[test]
fn test_eval_headers_free_a_converted_text_when_the_warning_throws() {
    let output = compile_and_run_with_heap_debug(r#"<?php
class Text {
    public function __construct(private string $text) {}
    public function __toString(): string { return $this->text . str_repeat("-", 40); }
}
function fail(int $level, string $message): bool { throw new RuntimeException($message); }
set_error_handler("fail");
$code = $argc > 0 ? 'try { $call($text); echo "no"; } catch (RuntimeException $e) { echo strlen($e->getMessage()) > 20 ? "caught " : "short "; }' : '';
echo "sent\n";
foreach (["header", "header_remove", "header"] as $call) {
    $text = new Text("X-Name: value");
    eval($code);
    unset($e, $text);
}
restore_error_handler();
"#);
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, "sent\ncaught caught caught ");
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// A strict `eval()` fragment that omits the cookie name is told about the function it called,
/// not the strict entry point compiled for it.
#[test]
fn test_eval_strict_setcookie_errors_name_the_public_function() {
    let out = compile_and_run(r#"<?php
$code = $argc > 0 ? 'declare(strict_types=1); foreach (["setcookie", "setrawcookie"] as $call) { try { $call(); } catch (ArgumentCountError $e) { echo $e->getMessage(), "\n"; } }' : '';
eval($code);
"#);
    assert_eq!(out.matches("function setcookie(), 0 passed").count(), 1, "{out}");
    assert_eq!(out.matches("function setrawcookie(), 0 passed").count(), 1, "{out}");
    assert!(!out.contains("__elephc"), "{out}");
}

/// PHP 8.0 converts `null` and a fractional float for a response function without a deprecation,
/// in `eval()` as in compiled code.
#[test]
fn test_eval_header_conversions_are_silent_under_php_80() {
    let out = compile_and_run_with_php_version(
        r#"<?php
set_error_handler(function (int $level, string $message): bool { echo "$level:$message\n"; return true; });
$code = $argc > 0 ? 'header(null); http_response_code(200.5); header_remove(null); echo http_response_code();' : '';
eval($code);
"#,
        elephc::php_version::PhpVersion::Php80,
    );
    assert_eq!(out, "200");
}

/// A callable a `strict_types` file makes of a cookie function checks its arguments as a direct
/// call there does.
#[test]
fn test_strict_cookie_callables_check_argument_types() {
    let out = compile_and_run(r#"<?php
declare(strict_types=1);
function nothing() { return null; }
$send = setcookie(...);
foreach ([0, 1, 2, 3] as $case) {
    try {
        if ($case === 0) { $send('v', nothing()); }
        elseif ($case === 1) { call_user_func('setcookie', 'v', nothing()); }
        elseif ($case === 2) { call_user_func_array('setcookie', ['v', nothing()]); }
        else { call_user_func('SetRawCookie', 'v', nothing()); }
        echo "no\n";
    } catch (TypeError $e) {
        echo $e->getMessage(), "\n";
    }
}
"#);
    let set = "setcookie(): Argument #2 ($value) must be of type string, null given\n";
    let raw = "setrawcookie(): Argument #2 ($value) must be of type string, null given\n";
    assert_eq!(out, format!("{set}{set}{set}{raw}"));
}

/// A conversion deprecation that an error handler turns into an exception reaches the `catch` of
/// the `eval()` fragment that made the call.
#[test]
fn test_eval_header_conversion_deprecations_are_catchable() {
    let out = compile_and_run(r#"<?php
function fail(int $level, string $message): bool { throw new RuntimeException("$level:$message"); }
set_error_handler("fail");
$code = $argc > 0 ? 'try { if ($case === 0) { header(null); } elseif ($case === 1) { http_response_code(null); } elseif ($case === 2) { http_response_code(200.5); } else { header("X-A: 1", true, "201.5"); } echo "no\\n"; } catch (RuntimeException $e) { echo $e->getMessage(), "\\n"; } finally { echo "done\\n"; }' : '';
for ($case = 0; $case < 4; $case++) {
    eval($code);
}
"#);
    assert_eq!(
        out,
        "8192:header(): Passing null to parameter #1 ($header) of type string is deprecated\ndone\n\
8192:http_response_code(): Passing null to parameter #1 ($response_code) of type int is deprecated\ndone\n\
8192:Implicit conversion from float 200.5 to int loses precision\ndone\n\
8192:Implicit conversion from float-string \"201.5\" to int loses precision\ndone\n"
    );
}

/// A second `ob_gzhandler`, or one inside `mb_output_handler`, is refused as in php-src's
/// `php_zlib_output_conflict_check()`, from compiled and interpreted code.
#[test]
fn test_ob_gzhandler_refuses_conflicting_handlers() {
    let source = r#"<?php
$log = "";
set_error_handler(function ($level, $message) use (&$log) { $log .= "$level:$message|"; return true; });
ob_start("ob_gzhandler");
ob_start();
$twice = ob_start("ob_gzhandler");
$code = $argc > 0 ? '$again = ob_start("ob_gzhandler");' : '';
eval($code);
$level = ob_get_level();
ob_end_clean();
ob_end_clean();
ob_start("mb_output_handler");
$mixed = ob_start("ob_gzhandler");
ob_end_clean();
$after = ob_start("ob_gzhandler");
ob_end_clean();
var_dump($twice, $again, $level, $mixed, $after);
echo str_replace("|", "\n", $log);
"#;
    let output = compile_and_run_capture_with_env(source, &[("HTTP_ACCEPT_ENCODING", "".as_ref())]);
    assert!(output.success, "{}", output.stderr);
    let twice = "2:ob_start(): Output handler 'ob_gzhandler' cannot be used twice\n";
    let refused = "8:ob_start(): Failed to create buffer\n";
    let conflict = "2:ob_start(): Output handler 'ob_gzhandler' conflicts with 'mb_output_handler'\n";
    assert_eq!(
        output.stdout,
        format!("bool(false)\nbool(false)\nint(2)\nbool(false)\nbool(true)\n{twice}{refused}{twice}{refused}{conflict}{refused}")
    );
}

/// Without a web server, `header()` still refuses an unsafe line and keeps the status it sets, as
/// `sapi_header_op()` does; the lines come from `bug60227_2.phpt` to `_4.phpt`. An mbstring build
/// checks the line in its own bridge, so both builds run the same script.
#[test]
fn test_cli_header_checks_the_line_and_keeps_its_status() {
    let script = r#"
set_error_handler(function (int $level, string $message): bool {
    echo $level, ":", $message, "\n";
    return true;
});
ob_start();
foreach (["X-A: a\n ", "X-A: b\r\n\t", " ", "", "X-A: e\rSet-Cookie: ID=123", "X-A: e\n foo", "X-A: e\0 foo"] as $line) {
    header($line);
}
header("X-A: \n bad", true, 500);
$codes = [http_response_code()];
foreach (["HTTP/1.1 404 Not Found", "http/1.0   503", "HTTP/1.1", "HTTP/1.1 x", "X-A: 1"] as $line) {
    header($line);
    $codes[] = http_response_code();
}
header("Location: /a");
$codes[] = http_response_code();
header("HTTP/1.1 308 Kept", true, 500);
header("location: /b");
$codes[] = http_response_code();
http_response_code(201);
header("Location: /c");
$codes[] = http_response_code();
header("Location: /d", true, 307);
$codes[] = http_response_code();
echo json_encode($codes);
"#;
    let expected = "2:Header may not contain more than a single header, new line detected\n\
2:Header may not contain more than a single header, new line detected\n\
2:Header may not contain NUL bytes\n\
2:Header may not contain more than a single header, new line detected\n\
[false,404,503,200,false,false,302,308,201,307]";
    assert_eq!(run(&format!("<?php\n{script}")), expected);
    assert_eq!(run(&format!("<?php $length = mb_strlen('é'); {script}")), expected);
    assert_eq!(run(&interpreted(&format!("<?php\n{script}"))), expected);
}

/// Without a request, `request_parse_body()` checks its options and then throws. Rewrites
/// `multipart_options_invalid_key.phpt`, `_invalid_quantity.phpt`, `_invalid_value_type.phpt` and
/// `options_array_references.phpt` of `ext/standard/tests/http/request_parse_body/`.
#[test]
fn test_request_parse_body_options_match_php_src() {
    let script = r#"
set_error_handler(function (int $level, string $message): bool {
    echo $level, ":", $message, "\n";
    return true;
});
function attempt(?array $options): void {
    try {
        request_parse_body(options: $options);
    } catch (Throwable $e) {
        echo get_class($e), ": ", $e->getMessage(), "\n";
    }
}
attempt(["foo" => 1]);
attempt([42 => 1]);
attempt(["" => 1]);
attempt(["upload_max_filesize" => "1GB"]);
foreach ([[], null, true, false, 1.5, new stdClass()] as $value) {
    attempt(["max_input_vars" => $value]);
}
attempt($options);
attempt(["MAX_FILE_UPLOADS" => 1, "Max_Multipart_Body_Parts" => "2"]);
attempt(null);
echo implode(",", class_parents(new RequestParseBodyException())), "\n";
"#;
    let none = "RequestParseBodyException: Request does not provide a content type\n";
    let mut expected = String::from(
        "ValueError: Invalid key \"foo\" in $options argument\n\
ValueError: Invalid integer key in $options argument\n\
ValueError: Invalid empty string key in $options argument\n\
2:Invalid quantity \"1GB\": unknown multiplier \"B\", interpreting as \"1\" for backwards compatibility\n",
    );
    expected.push_str(none);
    for name in ["array", "null", "true", "false", "float", "stdClass"] {
        expected.push_str(&format!("ValueError: Invalid {name} value in $options argument\n"));
    }
    expected.push_str(&none.repeat(3));
    expected.push_str("Exception\n");
    let references = r#"$options = ["post_max_size" => "128M"];
foreach ($options as $k => &$v) {}"#;
    assert_eq!(run(&format!("<?php\n{references}{script}")), expected);
    // The interpreter does not iterate a string-keyed array by reference.
    let plain = r#"$options = ["post_max_size" => "128M"];"#;
    assert_eq!(run(&interpreted(&format!("<?php\n{plain}{script}"))), expected);
}

/// A script can replace a superglobal with any array, from any scope, and keep writing to it.
#[test]
fn test_superglobals_accept_any_array() {
    let out = run(r#"<?php
function replace(): void { $_POST = ['a', 'b']; $_POST[] = 'c'; }
$parsed = [['p' => 1], [['q' => 2]]];
$_POST = ['list'];
$_POST[] = 'x';
echo json_encode($_POST);
[$_POST, $_FILES] = $parsed;
echo json_encode([$_POST, $_FILES]);
$_COOKIE = [];
$_COOKIE['a']['b'] = 1;
$_COOKIE[5] = 1;
unset($_COOKIE['a']);
echo json_encode($_COOKIE);
replace();
echo json_encode($_POST);
"#);
    assert_eq!(out, r#"["list","x"][{"p":1},[{"q":2}]]{"5":1}["a","b","c"]"#);
}

/// The response functions of interpreted code refuse an argument of the wrong type before the
/// response changes, as PHP does.
#[test]
fn test_interpreted_response_functions_check_argument_types() {
    let script = r#"<?php
header('X-Kept: 1');
try { header_remove(['X-Kept']); echo "accepted\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { http_response_code([1]); echo "accepted\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { http_response_code('abc'); echo "accepted\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { header(['X: 1']); echo "accepted\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { header('X: 1', []); echo "accepted\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { header('X: 1', true, 'no'); echo "accepted\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
var_dump(http_response_code());
"#;
    assert_eq!(
        run(&interpreted(script)),
        "header_remove(): Argument #1 ($name) must be of type ?string, array given\n\
         http_response_code(): Argument #1 ($response_code) must be of type int, array given\n\
         http_response_code(): Argument #1 ($response_code) must be of type int, string given\n\
         header(): Argument #1 ($header) must be of type string, array given\n\
         header(): Argument #2 ($replace) must be of type bool, array given\n\
         header(): Argument #3 ($response_code) must be of type int, string given\n\
         bool(false)\n"
    );
}

/// `setcookie()` answers for the line it sends: trailing line breaks are dropped, so the cookie
/// goes out and the call returns `true`.
#[test]
fn test_setcookie_reports_the_cookie_it_sends() {
    let out = run(r#"<?php
var_export(setcookie('a', 'b', ['samesite' => "Lax\r\n"]));
"#);
    assert_eq!(out, "true");
}

/// A runtime `null` cookie argument is coerced as PHP's internal function does in coercive
/// mode, with a suppressible deprecation, instead of refused.
#[test]
fn test_setcookie_coerces_null_arguments() {
    let out = compile_and_run(
        r#"<?php
function clear(mixed $v): bool { return @setcookie('a', $v, null, null, null, null, null); }
$cleared = clear(null);
$raw = @setrawcookie('b', null);
var_export($cleared);
var_export($raw);
"#,
    );
    assert_eq!(out, "truetrue");
}

/// A `strict_types` file refuses `null` and a mistyped cookie argument with PHP's `TypeError`.
#[test]
fn test_setcookie_refuses_mistyped_arguments_under_strict_types() {
    let out = compile_and_run(
        r#"<?php
declare(strict_types=1);
function send(mixed $value, mixed $secure = false): void {
    try {
        var_export(setcookie('a', $value, secure: $secure));
    } catch (TypeError $error) {
        echo $error->getMessage();
    }
    echo "\n";
}
send(null);
send(true);
send('v', 1);
send('v');
"#,
    );
    assert_eq!(
        out,
        "setcookie(): Argument #2 ($value) must be of type string, null given\n\
         setcookie(): Argument #2 ($value) must be of type string, true given\n\
         setcookie(): Argument #6 ($secure) must be of type bool, int given\n\
         false\n"
    );
}

/// A `strict_types` fragment run by `eval()` refuses a `null` cookie argument too, while a
/// coercive fragment keeps PHP's conversion.
#[test]
fn test_eval_setcookie_follows_the_fragment_strict_types() {
    let out = compile_and_run(
        r#"<?php
$send = '@setcookie("a", null); @setrawcookie("b", null); echo "sent ";';
$code = $argc > 0 ? 'declare(strict_types=1);
try { setcookie("a", null); } catch (TypeError $e) { echo $e->getMessage(), "|"; }
try { setrawcookie("a", "v", secure: 1); } catch (TypeError $e) { echo $e->getMessage(), "|"; }' : '';
eval($code);
eval($argc > 0 ? $send : '');
"#,
    );
    assert_eq!(
        out,
        "setcookie(): Argument #2 ($value) must be of type string, null given|\
         setrawcookie(): Argument #6 ($secure) must be of type bool, int given|sent "
    );
}
