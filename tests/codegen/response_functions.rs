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

/// A line holding a line break or a NUL byte is refused with PHP's warning and changes nothing,
/// while a CLI build takes the status from accepted lines the way php-src does, with and without
/// the mbstring bridge.
#[test]
fn test_header_line_checks_and_cli_status() {
    let body = r#"
$log = "";
set_error_handler(function ($level, $message) use (&$log) { $log .= $message . "\n"; return true; });
header("X-A: a\nb", true, 404);
header("X-A: a\rb", true, 404);
header("X-A: a\0", true, 404);
header("HTTP/1.1 500 No\nLocation: /x");
$log .= var_export(http_response_code(), true) . "\n";
header("X-A: a\r\n ", true, 201);
$log .= var_export(http_response_code(), true) . "\n";
header("Location: /x");
$log .= var_export(http_response_code(), true) . "\n";
header("http/1.1  404 Not Found", true, 500);
$log .= var_export(http_response_code(), true) . "\n";
header("LOCATION: /x");
$log .= var_export(http_response_code(), true) . "\n";
header("Location: /y");
$log .= var_export(http_response_code(), true) . "\n";
header("Location: /y", true, 307);
$log .= var_export(http_response_code(), true) . "\n";
header("HTTP/2");
$log .= var_export(http_response_code(), true) . "\n";
header("", true, 418);
$log .= var_export(http_response_code(), true) . "\n";
echo $log;
"#;
    let refused = "Header may not contain more than a single header, new line detected\n";
    let expected = format!(
        "{refused}{refused}Header may not contain NUL bytes\n{refused}false\n\
         201\n201\n404\n302\n302\n307\n200\n200\n"
    );
    for prologue in ["<?php", "<?php mb_http_output(\"UTF-8\");"] {
        assert_eq!(run(&format!("{prologue}{body}")), expected, "{prologue}");
    }
}

/// `ob_gzhandler()` compresses with the encoding the client accepts. Covers php-src's
/// `ext/zlib/tests/ob_004.phpt`, `gh7953.phpt`, `ob_gzhandler_legacy_002.phpt`, `bug61820.phpt`
/// and `tests/output/bug60282.phpt`.
#[test]
fn test_ob_gzhandler_compresses_for_the_client() {
    let source = r#"<?php
function served(callable $body, callable|string $handler = "ob_gzhandler"): string {
    ob_start();
    ob_start($handler);
    $body();
    ob_end_flush();
    return (string) ob_get_clean();
}
$once = served(function () { echo "hi\n"; });
$flushed = served(function () { ob_clean(); echo "dropped"; ob_clean(); echo "Hello "; ob_flush(); echo "World"; },
    // Only a buffer the engine does not drive through ob_gzhandler itself stays removable.
    function ($data, $flags) { return ob_gzhandler($data, $flags); });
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
ob_start(function ($data, $flags) { return ob_gzhandler($data, $flags); });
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

/// What an output handler returns reaches the client where the buffer was flushed, so
/// `headers_sent()` names the flush and not a line of the handler's body, as in PHP.
#[test]
fn test_output_handler_keeps_the_flush_position() {
    let source = r#"<?php
function shout(string $text): string {
    $loud = strtoupper($text);
    return $loud;
}
ob_start('shout');
echo "a";
ob_end_flush();
headers_sent($file, $line);
echo ":", $line;
"#;
    assert_eq!(compile_and_run(source), "A:8");
}

/// A file included at run time is named by its resolved path however the include spells it, as in
/// PHP, so a long-running worker keeps one name per file.
#[test]
fn test_eval_include_names_the_resolved_file() {
    let out = compile_and_run_files(
        &[
            (
                "main.php",
                r#"<?php
eval($argc > 0 ? 'include "./sub/.././inc.php"; include "inc.php";' : '');
"#,
            ),
            ("inc.php", r#"<?php echo str_contains(__FILE__, "/./") || __FILE__ !== realpath(__FILE__) ? "raw " : "resolved ";"#),
            ("sub/keep.txt", ""),
        ],
        "main.php",
    );
    assert_eq!(out, "resolved resolved ");
}

/// Once `ob_gzhandler()` has sent compressed output its buffer can no longer be cleaned or
/// removed, as in PHP, so nothing follows the stream uncompressed. A handler that only calls it
/// keeps its buffer removable.
#[test]
fn test_ob_gzhandler_cannot_be_discarded_once_it_compresses() {
    // The outermost handler swallows the compressed bytes and answers with the report.
    let source = r#"<?php
class Report { public static string $text = ""; }
ob_start(function (string $data): string { return Report::$text; });
ob_start(function ($data, $flags) { return ob_gzhandler($data, $flags); });
echo "c";
ob_flush();
$removed = ob_end_clean();
ob_start("ob_gzhandler");
echo "a";
ob_flush();
$refused = [ob_end_clean(), ob_clean(), ob_end_flush(), ob_get_level()];
Report::$text = json_encode([$refused, $removed, ob_get_status()["flags"] & 112]);
"#;
    for source in [source, &interpreted(source)] {
        let output = compile_and_run_capture_with_env(source, &[("HTTP_ACCEPT_ENCODING", "gzip".as_ref())]);
        assert!(output.success, "{}", output.stderr);
        assert_eq!(output.stdout, "[[false,false,false,2],true,32]", "{}", output.stderr);
    }
}

/// `headers_sent()` refuses extra arguments that only the run knows about before it writes its
/// references, as PHP's internal function does.
#[test]
fn test_headers_sent_refuses_extra_arguments_before_writing() {
    let out = compile_and_run(r#"<?php
$name = $argc > 0 ? "headers_sent" : "";
try { $name(1, 2, 3); echo "no"; }
catch (ArgumentCountError $e) { echo $e->getMessage(); }
"#);
    assert_eq!(out, "headers_sent() expects at most 2 arguments, 3 given");
}

/// A page sent in many parts costs the memory of one part, and its checksum still covers all of
/// them, in both formats. The parts are explicit flushes, then buffers written because they are full.
#[test]
fn test_ob_gzhandler_keeps_nothing_it_has_sent() {
    let source = r#"<?php
ob_start();
ob_start(function ($data, $flags) { return ob_gzhandler($data, $flags); }CHUNK);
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
    assert_eq!(out.matches("setcookie() expects at least 1 argument, 0 given").count(), 1, "{out}");
    assert_eq!(out.matches("setrawcookie() expects at least 1 argument, 0 given").count(), 1, "{out}");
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

/// A cookie function named only at run time, directly, through `call_user_func*()` or through a
/// declared `callable` parameter, still checks its arguments in a `strict_types` file.
#[test]
fn test_strict_cookie_names_resolved_at_run_time_check_argument_types() {
    let out = compile_and_run(r#"<?php
declare(strict_types=1);
function nothing() { return null; }
function send(callable $fn) { return $fn('v', nothing()); }
$name = $argc > 0 ? 'SetCookie' : 'x';
foreach ([0, 1, 2, 3, 4] as $case) {
    try {
        if ($case === 0) { $name('v', nothing()); }
        elseif ($case === 1) { call_user_func($name, 'v', nothing()); }
        elseif ($case === 2) { call_user_func_array($name, ['v', nothing()]); }
        elseif ($case === 3) { send('setcookie'); }
        else { send('setrawcookie'); }
        echo "no\n";
    } catch (TypeError $e) {
        echo $e->getMessage(), "\n";
    }
}
"#);
    let set = "setcookie(): Argument #2 ($value) must be of type string, null given\n";
    let raw = "setrawcookie(): Argument #2 ($value) must be of type string, null given\n";
    assert_eq!(out, format!("{set}{set}{set}{set}{raw}"));
}

/// A first-class cookie callable binds by the mode of the file that invokes it, not of the file
/// A callback an internal function invokes stays coercive after a strict call of the same cookie
/// callable, whether the callable is first-class or named at run time.
#[test]
fn test_internal_cookie_callbacks_stay_coercive_in_strict_files() {
    let out = run(r#"<?php
declare(strict_types=1);
function show(callable $call): void {
    try { echo json_encode($call()), "\n"; } catch (TypeError $e) { echo "refused\n"; }
}
ob_start();
$value = $argc > 0 ? 123 : "x";
$cookie = setcookie(...);
$named = $argc > 0 ? "setrawcookie" : "";
foreach ([$cookie, $named] as $call) {
    show(fn() => $call($value));
    show(fn() => array_map($call, [$value]));
}
// A literal callback over a literal array is unrolled: null still binds as PHP's coercive mode.
set_error_handler(function ($level, $message) { return true; });
foreach ([
    fn() => array_map('setcookie', [null]),
    fn() => array_map('setrawcookie', [null]),
    fn() => array_map(setcookie(...), [null]),
] as $call) {
    try { show($call); } catch (ValueError $e) { echo "empty name\n"; }
}
ob_end_flush();
"#);
    assert_eq!(out, "refused\n[true]\nrefused\n[true]\nempty name\nempty name\nempty name\n");
}

/// Every operand of an interpreted `unset()` reports the line of its statement, not the line of
/// the `eval()` call once an earlier operand has run.
#[test]
fn test_eval_unset_operands_keep_their_line() {
    let out = run(r#"<?php
$code = $argc > 0 ? 'set_error_handler(function ($level, $message, $file, $line) { echo $line, ":", $message, "\n"; return true; });
$a = [];
unset($a[0], $a[$missing]);' : '';
eval($code);
"#);
    assert_eq!(out, "3:Undefined variable $missing\n");
}

/// Output that converts an object reports the line of the output statement, not a line published
/// inside `__toString()`.
#[test]
fn test_first_output_of_a_stringable_object_keeps_the_statement_line() {
    let program = r#"<?php
function helper() { return "x"; }
class Text { function __toString(): string { return helper(); } }
$object = new Text();
$mixed = $argc > 0 ? new Text() : "y";
OUTPUT;
headers_sent($file, $line);
echo " ", $line;
"#;
    for output in ["echo $object", "echo $mixed", "print $object", "printf('%s', $mixed)", "vprintf('%s', [$object])"] {
        assert_eq!(run(&program.replace("OUTPUT", output)), "x 6", "{output}");
    }
}

/// A header function reached only through a callable still learns the line the output started on.
#[test]
fn test_late_header_through_a_callable_names_the_output_line() {
    let program = r#"<?php
function later(callable $send) {
    echo "x\n";
    $send("X-A: 1");
}
later(CALLABLE);
"#;
    for callable in ["$argc > 0 ? 'header' : 'strlen'", "header(...)", "'head' . 'er'"] {
        let out = run(&program.replace("CALLABLE", callable));
        assert!(out.contains("headers already sent by (output started at "), "{callable}: {out}");
        assert!(out.contains(".php:3)"), "{callable}: {out}");
    }
}

/// `ob_gzhandler()` binds `null` as an internal function does: deprecated and converted for
/// coercive callers, compiled or evaluated.
#[test]
fn test_ob_gzhandler_converts_null_for_coercive_callers() {
    // Messages are collected, so nothing is sent before the handler adds its headers.
    let out = run(r#"<?php
class Log { public static string $text = ""; }
set_error_handler(function ($level, $message) { Log::$text .= $message . "\n"; return true; });
function record(mixed $value): void { Log::$text .= json_encode($value) . "\n"; }
$data = $argc > 0 ? null : "x";
$flags = $argc > 0 ? null : 1;
record(ob_gzhandler($data, 9));
record(ob_gzhandler("x", $flags));
$code = $argc > 0 ? 'record(ob_gzhandler($data, 9));' : '';
eval($code);
echo Log::$text;
"#);
    let data = "ob_gzhandler(): Passing null to parameter #1 ($data) of type string is deprecated\nfalse\n";
    let flags = "ob_gzhandler(): Passing null to parameter #2 ($flags) of type int is deprecated\nfalse\n";
    assert_eq!(out, format!("{data}{flags}{data}"));
}

/// A `strict_types` caller of `ob_gzhandler()` gets PHP's `TypeError` for `null`, through a
/// direct call, a callable and `eval()`.
#[test]
fn test_ob_gzhandler_refuses_null_from_strict_callers() {
    let out = run(r#"<?php
declare(strict_types=1);
function show(callable $call): void {
    try { var_dump($call()); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
$data = $argc > 0 ? null : "x";
$named = $argc > 0 ? "ob_gzhandler" : "strlen";
show(fn() => ob_gzhandler($data, 9));
show(fn() => $named("x", $data));
$code = $argc > 0 ? 'declare(strict_types=1); return ob_gzhandler($data, 9);' : '';
show(function () use ($code, $data) { return eval($code); });
"#);
    let data = "ob_gzhandler(): Argument #1 ($data) must be of type string, null given\n";
    let flags = "ob_gzhandler(): Argument #2 ($flags) must be of type int, null given\n";
    assert_eq!(out, format!("{data}{flags}{data}"));
}

/// A runtime expiry value binds as PHP's coercive `array|int` parameter does.
#[test]
fn test_weak_cookie_expiry_is_checked_at_run_time() {
    let out = run(r#"<?php
set_error_handler(function ($level, $message) { global $log; $log .= $message . "\n"; return true; });
$log = "";
class Box {}
function send(string $function, mixed $expiry): string {
    try { return $function('a', 'b', $expiry) ? "sent" : "refused"; }
    catch (TypeError $e) { return $e->getMessage(); }
}
ob_start();
$seed = $argc > 0;
foreach (["setcookie", "setrawcookie"] as $function) {
    $line = send($function, $seed ? "garbage" : 0); $log .= $line . "\n";
    $line = send($function, $seed ? new Box() : 0); $log .= $line . "\n";
    $line = send($function, $seed ? INF : 0); $log .= $line . "\n";
}
foreach ([$seed ? "1.5" : 0, "20", 2.5, true, null] as $expiry) {
    $line = send("setcookie", $expiry); $log .= $line . "\n";
}
// The ends of the integer range bind: an integer string however spelled, and `-2**63` as a float.
foreach ([$seed ? "-9223372036854775808" : 0, $seed ? -9223372036854775808.0 : 0] as $expiry) {
    $line = send("setcookie", $expiry); $log .= $line . "\n";
}
foreach ([$seed ? "9223372036854775807" : 0, $seed ? " +09223372036854775807" : 0] as $expiry) {
    try { $line = send("setcookie", $expiry); } catch (ValueError $e) { $line = "bound"; }
    $log .= $line . "\n";
}
ob_end_flush();
echo $log;
"#);
    let refused = |function: &str| {
        ["string", "Box", "float"]
            .map(|given| format!("{function}(): Argument #3 ($expires_or_options) must be of type array|int, {given} given\n"))
            .concat()
    };
    let expected = format!(
        "{}{}Implicit conversion from float-string \"1.5\" to int loses precision\nsent\nsent\n\
         Implicit conversion from float 2.5 to int loses precision\nsent\nsent\n\
         setcookie(): Passing null to parameter #3 ($expires_or_options) of type array|int is deprecated\nsent\nsent\nsent\nbound\nbound\n",
        refused("setcookie"),
        refused("setrawcookie"),
    );
    assert_eq!(out, expected);
}

/// that created it, and an included `strict_types` file is strict for its direct calls.
#[test]
fn test_cookie_callables_follow_the_invoking_file() {
    let out = compile_and_run_files(
        &[
            (
                "lib.php",
                r#"<?php
declare(strict_types=1);
function strict_maker() { return setcookie(...); }
function strict_direct() {
    try { setcookie('v', null); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
function strict_invoke(callable $send) {
    try { $send('v', null); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
"#,
            ),
            (
                "main.php",
                r#"<?php
require 'lib.php';
function handler($no, $message) { if ($no === E_DEPRECATED) { echo $message, "\n"; } return true; }
set_error_handler('handler');
$send = strict_maker();
$send('v', null);
strict_direct();
strict_invoke(setrawcookie(...));
"#,
            ),
        ],
        "main.php",
    );
    assert_eq!(
        out,
        "setcookie(): Passing null to parameter #2 ($value) of type string is deprecated\n\
setcookie(): Argument #2 ($value) must be of type string, null given\n\
setrawcookie(): Argument #2 ($value) must be of type string, null given\n"
    );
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

/// `request_parse_body()` refuses an extra argument that only the run knows about, before it
/// looks at the request.
#[test]
fn test_request_parse_body_refuses_extra_arguments() {
    let out = compile_and_run(r#"<?php
$name = $argc > 0 ? "request_parse_body" : "";
try { $name(null, 1); echo "no"; }
catch (ArgumentCountError $e) { echo $e->getMessage(); }
"#);
    assert_eq!(out, "request_parse_body() expects at most 1 argument, 2 given");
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

/// A spread call with more than PHP's seven arguments throws before a cookie is sent, through
/// the direct call, the strict file's binding and the first-class callable.
#[test]
fn test_cookie_functions_refuse_an_eighth_spread_argument() {
    let out = compile_and_run_files(
        &[
            (
                "strict.php",
                r#"<?php
declare(strict_types=1);
function strict_send(array $args) {
    try { setrawcookie(...$args); } catch (ArgumentCountError $e) { echo $e->getMessage(), "\n"; }
}
"#,
            ),
            (
                "main.php",
                r#"<?php
require 'strict.php';
$args = ["a", "b", 0, "", "", false, false, $argc];
try { setcookie(...$args); } catch (ArgumentCountError $e) { echo $e->getMessage(), "\n"; }
strict_send($args);
$send = setcookie(...);
try { $send(...$args); } catch (ArgumentCountError $e) { echo $e->getMessage(), "\n"; }
echo count(headers_list());
"#,
            ),
        ],
        "main.php",
    );
    assert_eq!(
        out,
        "setcookie() expects at most 7 arguments, 8 given\n\
setrawcookie() expects at most 7 arguments, 8 given\n\
setcookie() expects at most 7 arguments, 8 given\n0"
    );
}

/// A spread call with more than two arguments throws before `ob_gzhandler()` does anything,
/// while the handler still runs as an output buffer callback.
#[test]
fn test_response_functions_refuse_extra_spread_arguments() {
    let out = compile_and_run(
        r#"<?php
$gzip = ["a", 1, $argc];
try { ob_gzhandler(...$gzip); } catch (ArgumentCountError $e) { echo $e->getMessage(), "\n"; }
var_dump(headers_sent($file, $line));
ob_start("ob_gzhandler");
echo "plain";
ob_end_flush();
"#,
    );
    assert_eq!(
        out,
        "ob_gzhandler() expects exactly 2 arguments, 3 given\n\
bool(true)\nplain"
    );
}

/// A `strict_types` fragment binds the cookie functions strictly through a variable call,
/// `call_user_func()`, `call_user_func_array()` and a first-class callable, while a callback
/// `array_map()` runs stays coercive, as in php.
#[test]
fn test_eval_strict_cookie_callbacks_check_argument_types() {
    let out = compile_and_run(
        r#"<?php
$code = $argc > 0 ? 'declare(strict_types=1);
$name = "setcookie";
$first = setcookie(...);
try { $name("a", null); echo "weak "; } catch (TypeError $e) { echo "strict "; }
try { $first("a", null); echo "weak "; } catch (TypeError $e) { echo "strict "; }
try { call_user_func("setcookie", "a", null); echo "weak "; } catch (TypeError $e) { echo "strict "; }
try { call_user_func_array("setcookie", ["a", null]); echo "weak "; } catch (TypeError $e) { echo "strict "; }
try { @array_map("setcookie", ["a"], [null]); echo "weak "; } catch (TypeError $e) { echo "strict "; }' : '';
eval($code);
"#,
    );
    assert_eq!(out, "strict strict strict strict weak ");
}
