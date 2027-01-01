//! Purpose:
//! End-to-end coverage for the shared php_error_cb() path: the uncaught-exception report is
//! recorded for `error_get_last()`, `html_errors` follows run-time `ini_set()` for warnings and
//! the uncaught report (escaping fatal and internal-function messages like php), and
//! `log_errors` / `error_log` write php's `PHP <Category>:  ...` copy to stderr or to a
//! timestamped log file, which `open_basedir` confines at run time.
//!
//! Called from:
//! - `tests/codegen/runtime_gc.rs` in the codegen integration test suite.
//!
//! Key details:
//! - Every expected text below was captured from `php -n file.php` (php 8.5) on the same fixture;
//!   `{FILE}` stands for the fixture's absolute path. stdout and stderr are read separately.
//! - The log file's `[dd-Mon-yyyy hh:mm:ss UTC] ` prefix is checked by shape, not by value.

use crate::support::*;

/// Compiles `source` with the extra `--ini` options, runs it, and returns the fixture directory,
/// its raw stdout and stderr (with the fixture path replaced by `{FILE}`) and its exit code.
fn run_routed(prefix: &str, source: &str, ini: &[&str]) -> (TestDir, String, String, Option<i32>) {
    let dir = make_cli_test_dir(prefix);
    let php_path = dir.join("main.php");
    fs::write(&php_path, source).unwrap();
    let mut command = elephc_cli_command(&dir);
    for option in ini {
        command.args(["--ini", option]);
    }
    let compile = command.arg(&php_path).output().unwrap();
    assert!(compile.status.success(), "{}", String::from_utf8_lossy(&compile.stderr));
    let run = run_binary(&dir.join("main"), &dir);
    // The compiler reports the canonical path (`/private/var/...` for `/var/...` on macOS).
    let file = fs::canonicalize(&php_path).unwrap().to_string_lossy().into_owned();
    let clean = |bytes: &[u8]| String::from_utf8_lossy(bytes).replace(&file, "{FILE}");
    let (stdout, stderr) = (clean(&run.stdout), clean(&run.stderr));
    (dir, stdout, stderr, run.status.code())
}

/// An uncaught exception is recorded for error_get_last() as php's E_ERROR message: `Uncaught`,
/// the chain with its trace, and `\n  thrown`, at the thrown line (#2785).
#[test]
fn test_uncaught_exception_is_recorded_for_error_get_last() {
    let source = r#"<?php
register_shutdown_function(function () {
    $e = error_get_last();
    echo "[", $e['type'], "|", str_replace(__FILE__, "F", $e['message']), "|", $e['line'], "]\n";
});
echo "before\n";
throw new LogicException("x < y & \"z\"");
"#;
    let (_dir, stdout, stderr, code) = run_routed("elephc_error_routing_last", source, &[]);
    assert_eq!(code, Some(255), "{stdout:?} {stderr:?}");
    assert_eq!(
        stdout,
        "before\n\nFatal error: Uncaught LogicException: x < y & \"z\" in {FILE}:7\nStack trace:\n#0 {main}\n  thrown in {FILE} on line 7\n[1|Uncaught LogicException: x < y & \"z\" in F:7\nStack trace:\n#0 {main}\n  thrown|7]\n"
    );
    assert_eq!(stderr, "");
}

/// A run-time `ini_set('html_errors', ...)` switches built-in warnings, trigger_error() and the
/// uncaught report between the plain and HTML shapes; of these only the fatal uncaught message
/// is escaped (#2673).
#[test]
fn test_html_errors_follows_runtime_ini_set() {
    let source = r#"<?php
ini_set('html_errors', '1');
trigger_error("<b>user</b>", E_USER_WARNING);
echo $undefined_one;
ini_set('html_errors', '0');
echo $undefined_two;
ini_set('html_errors', 'On');
throw new Exception("a < b & 'c' \"d\"");
"#;
    let (_dir, stdout, stderr, code) = run_routed("elephc_error_routing_html", source, &[]);
    assert_eq!(code, Some(255), "{stdout:?} {stderr:?}");
    assert_eq!(
        stdout,
        concat!(
            "<br />\n<b>Warning</b>:  <b>user</b> in <b>{FILE}</b> on line <b>3</b><br />\n",
            "<br />\n<b>Warning</b>:  Undefined variable $undefined_one in <b>{FILE}</b> on line <b>4</b><br />\n",
            "\nWarning: Undefined variable $undefined_two in {FILE} on line 6\n",
            "<br />\n<b>Fatal error</b>:  Uncaught Exception: a &lt; b &amp; 'c' &quot;d&quot; in {FILE}:8\n",
            "Stack trace:\n#0 {main}\n  thrown in <b>{FILE}</b> on line <b>8</b><br />\n",
        )
    );
    assert_eq!(stderr, "");
}

/// The source shared by the log_errors fixtures: reads the three directives, turns logging on,
/// raises two diagnostics, points error_log at a file for a third one, then restores it.
const LOG_SOURCE: &str = r#"<?php
var_dump(ini_get('log_errors'), ini_get('html_errors'), ini_get('error_log'));
var_dump(ini_set('log_errors', '1'), ini_get('log_errors'));
echo $undefined_one;
trigger_error("notice <x>", E_USER_NOTICE);
var_dump(ini_set('error_log', __DIR__ . '/php.log'));
echo $undefined_two;
ini_restore('error_log');
var_dump(ini_get('error_log'));
echo "done\n";
"#;

/// With `log_errors` on and no `error_log`, the CLI logs `PHP <Category>:  ...` to stderr while
/// the display copy stays on stdout; a set `error_log` sends the log line to that file with php's
/// timestamp prefix, and the log copy is never HTML (#2746).
#[test]
fn test_log_errors_writes_to_stderr_or_error_log_file() {
    let (dir, stdout, stderr, code) = run_routed("elephc_error_routing_log", LOG_SOURCE, &[]);
    assert_eq!(code, Some(0), "{stdout:?} {stderr:?}");
    assert_eq!(
        stdout,
        concat!(
            "string(1) \"0\"\nstring(1) \"0\"\nstring(0) \"\"\nstring(1) \"0\"\nstring(1) \"1\"\n",
            "\nWarning: Undefined variable $undefined_one in {FILE} on line 4\n",
            "\nNotice: notice <x> in {FILE} on line 5\n",
            "string(0) \"\"\n",
            "\nWarning: Undefined variable $undefined_two in {FILE} on line 7\n",
            "string(0) \"\"\ndone\n",
        )
    );
    assert_eq!(
        stderr,
        concat!(
            "PHP Warning:  Undefined variable $undefined_one in {FILE} on line 4\n",
            "PHP Notice:  notice <x> in {FILE} on line 5\n",
        )
    );
    let log = fs::read_to_string(dir.join("php.log")).expect("error_log file");
    let file = fs::canonicalize(dir.join("main.php")).unwrap().to_string_lossy().into_owned();
    let line = log.strip_suffix('\n').expect("one terminated log line");
    let (stamp, rest) = line.split_once("] ").expect("timestamp prefix");
    assert_eq!(rest.replace(&file, "{FILE}"), "PHP Warning:  Undefined variable $undefined_two in {FILE} on line 7");
    let stamp = stamp.strip_prefix('[').expect("opening bracket");
    let bytes = stamp.as_bytes();
    assert!(stamp.ends_with(" UTC") && bytes.len() == 24, "{stamp:?}");
    assert!(bytes[2] == b'-' && bytes[6] == b'-' && bytes[11] == b' ' && bytes[14] == b':', "{stamp:?}");
}

/// With `display_errors=stderr` the log line comes first, then the display copy without php's
/// leading blank line, both on stderr (php's CLI order).
#[test]
fn test_log_errors_precedes_stderr_display_copy() {
    let (_dir, stdout, stderr, code) =
        run_routed("elephc_error_routing_log_stderr", LOG_SOURCE, &["display_errors=stderr"]);
    assert_eq!(code, Some(0), "{stdout:?} {stderr:?}");
    assert_eq!(
        stdout,
        "string(1) \"0\"\nstring(1) \"0\"\nstring(0) \"\"\nstring(1) \"0\"\nstring(1) \"1\"\nstring(0) \"\"\nstring(0) \"\"\ndone\n"
    );
    assert_eq!(
        stderr,
        concat!(
            "PHP Warning:  Undefined variable $undefined_one in {FILE} on line 4\n",
            "Warning: Undefined variable $undefined_one in {FILE} on line 4\n",
            "PHP Notice:  notice <x> in {FILE} on line 5\n",
            "Notice: notice <x> in {FILE} on line 5\n",
            "Warning: Undefined variable $undefined_two in {FILE} on line 7\n",
        )
    );
}

/// A fatal the runtime raises itself (here printf's unknown conversion) is reported through the
/// same path: php's leading blank line and location, error_get_last() type 1, shutdown functions,
/// exit 255 (#2748).
#[test]
fn test_runtime_fatal_is_recorded_and_runs_shutdown_functions() {
    let source = r#"<?php
register_shutdown_function(function () {
    $e = error_get_last();
    echo "[", $e['type'], "|", $e['message'], "|", $e['line'], "]\n";
});
echo "before\n";
printf("%y", 1);
"#;
    let (_dir, stdout, stderr, code) = run_routed("elephc_error_routing_runtime_fatal", source, &[]);
    assert_eq!(code, Some(255), "{stdout:?} {stderr:?}");
    assert_eq!(
        stdout,
        "before\n\nFatal error: Uncaught ValueError: Unknown format specifier in {FILE} on line 7\n[1|Uncaught ValueError: Unknown format specifier|7]\n"
    );
    assert_eq!(stderr, "");
}

/// After a stack overflow the report, the output buffer and the shutdown functions run on a
/// fresh guarded stack: a moderately recursive shutdown function completes, one that recurses
/// forever gets the clean fatal again (not a SIGSEGV), and later callbacks are skipped as php
/// skips them after a fatal in a shutdown function. php reports both overflows as fatals and
/// exits 255 the same way (its message names the byte limit instead).
#[test]
fn test_stack_overflow_runs_shutdown_functions_on_a_guarded_stack() {
    let source = r#"<?php
function depth($n) { return $n === 0 ? 0 : 1 + depth($n - 1); }
function forever($n) { return forever($n + 1) + 1; }
register_shutdown_function(function () { echo "shutdown ", depth(5000), "\n"; });
register_shutdown_function(function () { echo "again\n"; forever(0); });
register_shutdown_function(function () { echo "not reached\n"; });
ob_start();
echo "buffered\n";
forever(0);
"#;
    let (_dir, stdout, stderr, code) = run_routed("elephc_error_routing_overflow_shutdown", source, &[]);
    assert_eq!(code, Some(255), "{stdout:?} {stderr:?}");
    assert_eq!(
        stdout,
        concat!(
            "buffered\n\nFatal error: Maximum call stack size reached. Infinite recursion? in {FILE} on line 3\n",
            "shutdown 5000\nagain\n",
            "\nFatal error: Maximum call stack size reached. Infinite recursion? in {FILE} on line 3\n",
        )
    );
    assert_eq!(stderr, "");
}

/// Under html_errors an internal function's warning is HTML-escaped like php_verror does, while
/// an engine warning and trigger_error()'s message are printed as given (php 8.5 output).
#[test]
fn test_html_errors_escapes_internal_function_warnings() {
    let source = r#"<?php
ini_set('html_errors', '1');
iconv('<b>', 'UTF-8', 'x');
$a = []; echo $a["<b>k</b>"];
trigger_error("<i>user</i>", E_USER_WARNING);
echo "end\n";
"#;
    let (_dir, stdout, stderr, code) = run_routed("elephc_error_routing_html_docref", source, &[]);
    assert_eq!(code, Some(0), "{stdout:?} {stderr:?}");
    assert_eq!(
        stdout,
        concat!(
            "<br />\n<b>Warning</b>:  iconv(): Wrong encoding, conversion from &quot;&lt;b&gt;&quot; to &quot;UTF-8&quot; is not allowed in <b>{FILE}</b> on line <b>3</b><br />\n",
            "<br />\n<b>Warning</b>:  Undefined array key \"<b>k</b>\" in <b>{FILE}</b> on line <b>4</b><br />\n",
            "<br />\n<b>Warning</b>:  <i>user</i> in <b>{FILE}</b> on line <b>5</b><br />\n",
            "end\n",
        )
    );
    assert_eq!(stderr, "");
}

/// A run-time `error_log` outside `open_basedir` is refused with php's warning and `false`, so
/// the runtime never opens it; `syslog`, paths inside the root and the empty value are accepted
/// (php 8.5 output, run with `-d open_basedir=<dir>`).
#[test]
fn test_error_log_outside_open_basedir_is_refused() {
    let dir = make_cli_test_dir("elephc_error_routing_error_log_basedir");
    let root = fs::canonicalize(&*dir).unwrap().to_string_lossy().into_owned();
    let outside = std::env::temp_dir().join(format!("elephc_error_log_escape_{}.log", std::process::id()));
    let _ = fs::remove_file(&outside);
    let source = format!(
        r#"<?php
var_dump(ini_set('error_log', '{}'));
var_dump(ini_get('error_log'));
var_dump(ini_set('error_log', 'syslog'));
var_dump(ini_set('error_log', __DIR__ . '/in.log'));
var_dump(ini_set('error_log', __DIR__ . '/x/../in2.log'));
var_dump(ini_set('error_log', ''));
ini_set('log_errors', '1');
var_dump(ini_get('error_log'));
"#,
        outside.display()
    );
    let php_path = dir.join("main.php");
    fs::write(&php_path, source).unwrap();
    let basedir = format!("open_basedir={root}");
    let compile = elephc_cli_command(&dir).args(["--ini", &basedir]).arg(&php_path).output().unwrap();
    assert!(compile.status.success(), "{}", String::from_utf8_lossy(&compile.stderr));
    let run = run_binary(&dir.join("main"), &dir);
    let stdout = String::from_utf8_lossy(&run.stdout).replace(&root, "{DIR}");
    let outside = outside.display().to_string();
    assert_eq!(
        stdout,
        format!(
            concat!(
                "\nWarning: ini_set(): open_basedir restriction in effect. File({outside}) is not within the allowed path(s): ({{DIR}}) in {{DIR}}/main.php on line 2\n",
                "bool(false)\nstring(0) \"\"\nstring(0) \"\"\nstring(6) \"syslog\"\n",
                "string({a}) \"{{DIR}}/in.log\"\nstring({b}) \"{{DIR}}/x/../in2.log\"\nstring(0) \"\"\n",
            ),
            outside = outside,
            a = root.len() + 7,
            b = root.len() + 13,
        )
    );
    assert!(!std::path::Path::new(&outside).exists(), "the refused log file was created");
}

/// An open_basedir root is a directory, not a byte prefix: php 8 refuses a sibling that shares
/// the root's name (`<root>b/x.log`) and accepts the root itself, with or without a slash.
#[test]
fn test_error_log_open_basedir_root_is_a_directory() {
    let dir = make_cli_test_dir("elephc_error_routing_basedir_sibling");
    let root = fs::canonicalize(&*dir).unwrap().to_string_lossy().into_owned();
    let source = r#"<?php
var_dump(ini_set('error_log', __DIR__ . 'b/x.log'));
var_dump(ini_set('error_log', __DIR__));
var_dump(ini_set('error_log', __DIR__ . '/'));
var_dump(ini_get('error_log'));
"#;
    let php_path = dir.join("main.php");
    fs::write(&php_path, source).unwrap();
    let basedir = format!("open_basedir={root}");
    let compile = elephc_cli_command(&dir).args(["--ini", &basedir]).arg(&php_path).output().unwrap();
    assert!(compile.status.success(), "{}", String::from_utf8_lossy(&compile.stderr));
    let run = run_binary(&dir.join("main"), &dir);
    let stdout = String::from_utf8_lossy(&run.stdout).replace(&root, "{DIR}");
    assert_eq!(
        stdout,
        format!(
            concat!(
                "\nWarning: ini_set(): open_basedir restriction in effect. File({{DIR}}b/x.log) is not within the allowed path(s): ({{DIR}}) in {{DIR}}/main.php on line 2\n",
                "bool(false)\nstring(0) \"\"\nstring({a}) \"{{DIR}}\"\nstring({b}) \"{{DIR}}/\"\n",
            ),
            a = root.len(),
            b = root.len() + 1,
        )
    );
}

/// An escaped prelude message that spills out of a nearly full concat scratch into a heap block
/// is released after the diagnostic: three refused `ini_set('error_log')` calls leave the heap
/// clean under `--heap-debug`.
#[test]
fn test_escaped_internal_message_spill_is_released() {
    let dir = make_cli_test_dir("elephc_error_routing_docref_spill");
    let root = fs::canonicalize(&*dir).unwrap().to_string_lossy().into_owned();
    let source = r#"<?php
ini_set('html_errors', '1');
ini_set('display_errors', '0');
$p = '/nope/' . str_repeat('<', 400) . '.log';
$big = $argc * 1048000;
for ($i = 0; $i < 3; $i++) { ini_set(str_repeat('x', $big) === '' ? '' : 'error_log', $p); }
echo strlen(error_get_last()['message']), "\n";
"#;
    let php_path = dir.join("main.php");
    fs::write(&php_path, source).unwrap();
    let basedir = format!("open_basedir={root}");
    let compile = elephc_cli_command(&dir)
        .args(["--heap-debug", "--heap-size=1048576", "--ini", &basedir])
        .arg(&php_path)
        .output()
        .unwrap();
    assert!(compile.status.success(), "{}", String::from_utf8_lossy(&compile.stderr));
    let run = run_binary(&dir.join("main"), &dir);
    let stdout = String::from_utf8_lossy(&run.stdout);
    let stderr = String::from_utf8_lossy(&run.stderr);
    // `ini_set(): ... File(/nope/` + 400 `&lt;` + `.log) ... (<root>)`.
    let expected = "ini_set(): open_basedir restriction in effect. File(/nope/".len() + 400 * 4
        + ".log) is not within the allowed path(s): (".len() + root.len() + 1;
    assert_eq!(stdout, format!("{expected}\n"), "{stderr}");
    assert!(stderr.contains("HEAP DEBUG: leak summary: clean"), "{stderr}");
}

/// Under html_errors php_verror escapes an internal function's message once, so the user
/// handler, error_get_last() and the log line see the escaped text too, for a runtime
/// (`iconv()`) and a prelude (`ini_set()`) warning alike; matches php 8.5.
#[test]
fn test_html_errors_escapes_internal_messages_once() {
    let dir = make_cli_test_dir("elephc_error_routing_docref_once");
    let root = fs::canonicalize(&*dir).unwrap().to_string_lossy().into_owned();
    let source = r#"<?php
ini_set('html_errors', '1');
ini_set('log_errors', '1');
set_error_handler(function ($no, $str) { echo "[handler] ", $str, "\n"; return false; });
iconv('<b>', 'UTF-8', 'x');
echo "[last] ", error_get_last()['message'], "\n";
ini_set('error_log', '/nope/<i>.log');
echo "[last] ", error_get_last()['message'], "\n";
"#;
    let php_path = dir.join("main.php");
    fs::write(&php_path, source).unwrap();
    let basedir = format!("open_basedir={root}");
    let compile = elephc_cli_command(&dir).args(["--ini", &basedir]).arg(&php_path).output().unwrap();
    assert!(compile.status.success(), "{}", String::from_utf8_lossy(&compile.stderr));
    let run = run_binary(&dir.join("main"), &dir);
    let stdout = String::from_utf8_lossy(&run.stdout).replace(&root, "{DIR}");
    let stderr = String::from_utf8_lossy(&run.stderr).replace(&root, "{DIR}");
    let iconv = "iconv(): Wrong encoding, conversion from &quot;&lt;b&gt;&quot; to &quot;UTF-8&quot; is not allowed";
    let basedir = "ini_set(): open_basedir restriction in effect. File(/nope/&lt;i&gt;.log) is not within the allowed path(s): ({DIR})";
    assert_eq!(
        stdout,
        format!(
            concat!(
                "[handler] {iconv}\n<br />\n<b>Warning</b>:  {iconv} in <b>{{DIR}}/main.php</b> on line <b>5</b><br />\n[last] {iconv}\n",
                "[handler] {basedir}\n<br />\n<b>Warning</b>:  {basedir} in <b>{{DIR}}/main.php</b> on line <b>7</b><br />\n[last] {basedir}\n",
            ),
            iconv = iconv,
            basedir = basedir,
        )
    );
    assert_eq!(
        stderr,
        format!(
            "PHP Warning:  {iconv} in {{DIR}}/main.php on line 5\nPHP Warning:  {basedir} in {{DIR}}/main.php on line 7\n"
        )
    );
}

/// phpinfo() reports the live html_errors, not the compile-time one.
#[test]
fn test_phpinfo_reports_runtime_html_errors() {
    let source = r#"<?php
function row($t) { $i = strpos($t, "\nhtml_errors => "); return substr($t, $i + 1, strpos($t, "\n", $i + 1) - $i - 1); }
ob_start(); phpinfo(); $a = ob_get_clean();
ini_set('html_errors', '1');
ob_start(); phpinfo(); $b = ob_get_clean();
echo row($a), "\n", row($b), "\n";
"#;
    let (_dir, stdout, stderr, code) = run_routed("elephc_error_routing_phpinfo_html", source, &[]);
    assert_eq!(code, Some(0), "{stdout:?} {stderr:?}");
    assert_eq!(stdout, "html_errors => Off\nhtml_errors => On\n");
}

/// An uncaught exception whose report is raised with little heap left under memory_limit still
/// prints php's uncaught report: its error_get_last() copy is taken with the limit lifted, so
/// the report is not replaced by an `Allowed memory size` fatal.
#[test]
fn test_uncaught_report_near_memory_limit() {
    let source = r#"<?php
ini_set('memory_limit', '4M');
$fill = [];
while (memory_get_usage() < 4 * 1024 * 1024 - 200_000) {
    $fill[] = str_repeat('x', 1_000);
}
$message = str_repeat('y', 65_400);
throw new Exception($message);
"#;
    let (_dir, stdout, stderr, code) = run_routed("elephc_error_routing_memory_edge", source, &[]);
    assert_eq!(code, Some(255), "{stderr:?}");
    let expected = format!(
        "\nFatal error: Uncaught Exception: {} in {{FILE}}:8\nStack trace:\n#0 {{main}}\n  thrown in {{FILE}} on line 8\n",
        "y".repeat(65_400)
    );
    assert!(stdout == expected, "{}", &stdout[..stdout.len().min(200)]);
    assert_eq!(stderr, "");
}

/// The HTML escaping replaces each byte that does not start valid UTF-8 with U+FFFD and keeps
/// valid multibyte sequences, like php's ENT_SUBSTITUTE retry. The internal warning is the
/// open_basedir refusal of `ini_set('error_log')`, which echoes the path on every target
/// (iconv's rejection of an encoding name is libc-specific); bytes match php 8.6.
#[test]
fn test_html_errors_substitutes_invalid_utf8() {
    let dir = make_cli_test_dir("elephc_error_routing_html_utf8");
    let root = fs::canonicalize(&*dir).unwrap().to_string_lossy().into_owned();
    let source = "<?php\nini_set('html_errors', '1');\nini_set('error_log', \"/nope/<\\xfc\\xe2\\x82\\xac>.log\");\necho \"end\\n\";\n";
    let php_path = dir.join("main.php");
    fs::write(&php_path, source).unwrap();
    let basedir = format!("open_basedir={root}");
    let compile = elephc_cli_command(&dir).args(["--ini", &basedir]).arg(&php_path).output().unwrap();
    assert!(compile.status.success(), "{}", String::from_utf8_lossy(&compile.stderr));
    let run = run_binary(&dir.join("main"), &dir);
    assert_eq!(run.status.code(), Some(0), "{:?}", run);
    let stdout = String::from_utf8_lossy(&run.stdout).replace(&root, "{DIR}");
    assert_eq!(
        stdout,
        "<br />\n<b>Warning</b>:  ini_set(): open_basedir restriction in effect. File(/nope/&lt;\u{FFFD}\u{20AC}&gt;.log) is not within the allowed path(s): ({DIR}) in <b>{DIR}/main.php</b> on line <b>3</b><br />\nend\n"
    );
    assert_eq!(String::from_utf8_lossy(&run.stderr), "");
}

/// An ill-formed UTF-8 sequence becomes ONE U+FFFD, as php's `php_next_utf8_char` consumes it:
/// a truncated sequence, an overlong form and a bad continuation each swallow their non-lead
/// bytes, while a byte that cannot start a sequence is replaced alone (php 8.5 bytes).
#[test]
fn test_html_errors_substitutes_one_replacement_per_ill_formed_sequence() {
    let dir = make_cli_test_dir("elephc_error_routing_html_utf8_sequences");
    let php_path = dir.join("main.php");
    let source = "<?php\nini_set('html_errors', '1');\nthrow new Exception(\"a\\xE2\\x82b|\\xE0\\x80\\x80z|\\xC2\\xFF\\x41|\\xF5\\x80|a\\xE2\\x82\");\n";
    fs::write(&php_path, source).unwrap();
    let compile = elephc_cli_command(&dir).arg(&php_path).output().unwrap();
    assert!(compile.status.success(), "{}", String::from_utf8_lossy(&compile.stderr));
    let run = run_binary(&dir.join("main"), &dir);
    let file = fs::canonicalize(&php_path).unwrap().to_string_lossy().into_owned();
    let mut expected = b"<br />\n<b>Fatal error</b>:  Uncaught Exception: ".to_vec();
    expected.extend_from_slice("a\u{FFFD}b|\u{FFFD}z|\u{FFFD}A|\u{FFFD}\u{FFFD}|a\u{FFFD}".as_bytes());
    expected.extend_from_slice(format!(" in {file}:3\nStack trace:\n#0 {{main}}\n  thrown in <b>{file}</b> on line <b>3</b><br />\n").as_bytes());
    assert_eq!(String::from_utf8_lossy(&run.stdout), String::from_utf8_lossy(&expected));
    assert_eq!(run.stdout, expected);
}

/// php prints a known site as given: line 0 stays `on line 0`, and an uncaught throwable whose
/// file is empty is reported `thrown in Unknown` (zend_exception_error passes it as NULL).
#[test]
fn test_uncaught_location_prints_line_zero_and_unknown_file() {
    let source = "<?php\nthrow new ErrorException(\"m\", 0, 1, \"f.php\", 0);\n";
    let (_dir, stdout, stderr, code) = run_routed("elephc_error_routing_line_zero", source, &[]);
    assert_eq!(code, Some(255), "{stdout:?} {stderr:?}");
    assert_eq!(stdout, "\nFatal error: Uncaught ErrorException: m in f.php:0\nStack trace:\n#0 {main}\n  thrown in f.php on line 0\n");
    let source = "<?php\nthrow new ErrorException(\"m\", 0, 1, \"\", 5);\n";
    let (_dir, stdout, stderr, code) = run_routed("elephc_error_routing_empty_file", source, &[]);
    assert_eq!(code, Some(255), "{stdout:?} {stderr:?}");
    assert_eq!(stdout, "\nFatal error: Uncaught ErrorException: m in :5\nStack trace:\n#0 {main}\n  thrown in Unknown on line 5\n");
}

/// A diagnostic with an empty file but a real line keeps its location suffix: the tokenizer
/// reports overflow inside the tokenized source as ` in  on line N` (php names the calling
/// script and line there instead; elephc keeps the tokenized line its handlers receive).
#[test]
fn test_empty_file_diagnostic_keeps_its_line() {
    let source = "<?php\ntoken_get_all(\"<?php \\$a = \\\"\\\\400\\\";\");\n";
    let (_dir, stdout, stderr, code) = run_routed("elephc_error_routing_empty_file_warning", source, &[]);
    assert_eq!(code, Some(0), "{stdout:?} {stderr:?}");
    assert_eq!(stdout, "\nWarning: Octal escape sequence overflow \\400 is greater than \\377 in  on line 1\n");
}

/// A single-file program publishes an allocation site as a line alone (null file): the warning
/// still names the entry file and line, like php 8.6, instead of dropping the location or
/// overrunning a line buffer sized without it.
#[test]
fn test_line_only_site_names_the_entry_file() {
    let source = "<?php\necho [1, 2, 3];\n";
    let (_dir, stdout, stderr, code) = run_routed("elephc_error_routing_line_only_site", source, &[]);
    assert_eq!(code, Some(0), "{stdout:?} {stderr:?}");
    assert_eq!(stdout, "\nWarning: Array to string conversion in {FILE} on line 2\nArray");
    assert_eq!(stderr, "");
}

/// The eval bridge reports the same tokenizer warning with its line too: it used to publish a
/// null file, which dropped the whole ` in  on line 1` suffix.
#[test]
fn test_eval_empty_file_diagnostic_keeps_its_line() {
    let source = r#"<?php
eval('token_get_all("<?php \$a = \"\\\\400\";");');
"#;
    let (_dir, stdout, stderr, code) = run_routed("elephc_error_routing_eval_empty_file_warning", source, &[]);
    assert_eq!(code, Some(0), "{stdout:?} {stderr:?}");
    assert_eq!(stdout, "\nWarning: Octal escape sequence overflow \\400 is greater than \\377 in  on line 1\n");
}

/// The `Warning: Uncaught` flavour (an exception escaping `__debugInfo()`) is an E_WARNING, so
/// under html_errors php prints its message unescaped while the closing fatal is escaped; the
/// report matches php 8.5's lines apart from the trace frames.
#[test]
fn test_html_errors_leaves_warning_uncaught_message_as_php_does() {
    let source = r#"<?php
ini_set('html_errors', '1');
class A { public function __debugInfo() { throw new Exception("<b>dbg</b> & \"q\""); } }
var_dump(new A);
"#;
    let (_dir, stdout, stderr, code) = run_routed("elephc_error_routing_html_warning_uncaught", source, &[]);
    assert_eq!(code, Some(255), "{stdout:?} {stderr:?}");
    assert!(
        stdout.starts_with("<br />\n<b>Warning</b>:  Uncaught Exception: <b>dbg</b> & \"q\" in {FILE}:3\nStack trace:\n"),
        "{stdout}"
    );
    assert!(stdout.contains("  thrown in <b>{FILE}</b> on line <b>3</b><br />\n<br />\n<b>Fatal error</b>:  "), "{stdout}");
    assert_eq!(stderr, "");
}

/// An internal warning raised by injected prelude code (`ini_set()`'s open_basedir refusal) is
/// HTML-escaped under html_errors like any internal function's message (php 8.5 output, run
/// with `-d open_basedir=<dir>`).
#[test]
fn test_html_errors_escapes_prelude_internal_warnings() {
    let dir = make_cli_test_dir("elephc_error_routing_prelude_html");
    let root = fs::canonicalize(&*dir).unwrap().to_string_lossy().into_owned();
    let php_path = dir.join("main.php");
    fs::write(&php_path, "<?php\nini_set('html_errors', '1');\nvar_dump(ini_set('error_log', '/nope/<b>\"x\"</b>.log'));\n").unwrap();
    let basedir = format!("open_basedir={root}");
    let compile = elephc_cli_command(&dir).args(["--ini", &basedir]).arg(&php_path).output().unwrap();
    assert!(compile.status.success(), "{}", String::from_utf8_lossy(&compile.stderr));
    let run = run_binary(&dir.join("main"), &dir);
    let stdout = String::from_utf8_lossy(&run.stdout).replace(&root, "{DIR}");
    assert_eq!(
        stdout,
        "<br />\n<b>Warning</b>:  ini_set(): open_basedir restriction in effect. File(/nope/&lt;b&gt;&quot;x&quot;&lt;/b&gt;.log) is not within the allowed path(s): ({DIR}) in <b>{DIR}/main.php</b> on line <b>3</b><br />\nbool(false)\n"
    );
}

/// A compiled `log_errors=foo` is off, as php's zend_ini_parse_bool reads it: the warning is
/// displayed but not logged (php 8.5 with `-d log_errors=foo`).
#[test]
fn test_compiled_log_errors_parses_like_php() {
    let source = "<?php\necho $u;\n";
    let (_dir, stdout, stderr, code) = run_routed("elephc_error_routing_log_foo", source, &["log_errors=foo"]);
    assert_eq!(code, Some(0), "{stdout:?} {stderr:?}");
    assert_eq!(stdout, "\nWarning: Undefined variable $u in {FILE} on line 2\n");
    assert_eq!(stderr, "");
}

/// A quoted compiled `error_log` loses its INI quotes like php: `error_log=''` logs to stderr
/// without creating a file named `''`, and `error_log='<dir>/a.log'` appends to `a.log`. (The
/// CLI already strips double quotes; single ones reach the compiled value.)
#[test]
fn test_compiled_error_log_is_unquoted() {
    let source = "<?php\nvar_dump(ini_get('error_log'));\ntrigger_error('x');\n";
    let (dir, stdout, stderr, code) =
        run_routed("elephc_error_routing_log_empty_quotes", source, &["log_errors=1", "error_log=''"]);
    assert_eq!(code, Some(0), "{stdout:?} {stderr:?}");
    assert_eq!(stdout, "string(0) \"\"\n\nNotice: x in {FILE} on line 3\n");
    assert_eq!(stderr, "PHP Notice:  x in {FILE} on line 3\n");
    assert!(!dir.join("''").exists(), "a file named '' was created");
    let log_dir = make_cli_test_dir("elephc_error_routing_log_quoted_dir");
    let log = fs::canonicalize(&*log_dir).unwrap().join("a.log");
    let quoted = format!("error_log='{}'", log.display());
    let (_dir, stdout, stderr, code) =
        run_routed("elephc_error_routing_log_quoted", source, &["log_errors=1", &quoted]);
    assert_eq!(code, Some(0), "{stdout:?} {stderr:?}");
    assert_eq!(stdout, format!("string({}) \"{}\"\n\nNotice: x in {{FILE}} on line 3\n", log.display().to_string().len(), log.display()));
    assert_eq!(stderr, "");
    let written = fs::read_to_string(&log).expect("the unquoted error_log path was written");
    assert!(written.contains(" UTC] PHP Notice:  x in ") && written.ends_with(" on line 3\n"), "{written:?}");
}

/// A runtime fatal raised inside an ob_start() handler fails that handler: as in php, the
/// buffered bytes pass through raw and the report follows on stdout, exit 255. php's text for
/// this sprintf() error is `3 arguments are required, 2 given` with a stack trace; elephc's
/// runtime fatal keeps its own wording.
#[test]
fn test_runtime_fatal_inside_output_handler_is_reported() {
    let source = r#"<?php
ob_start(function ($b) { return sprintf('%d %d', 1); });
echo 'x';
ob_end_flush();
"#;
    let (_dir, stdout, stderr, code) = run_routed("elephc_error_routing_handler_fatal", source, &[]);
    assert_eq!(code, Some(255), "{stdout:?} {stderr:?}");
    assert_eq!(
        stdout,
        "x\nFatal error: Uncaught ArgumentCountError: sprintf(): too few arguments in {FILE} on line 2\n"
    );
    assert_eq!(stderr, "");
}

/// A runtime fatal bails out past every try block, as php's zend_bailout does: an output
/// handler that throws while the fatal flushes the buffers must not resume the catch that was
/// active at the fatal (it used to print `resumed` and carry on). php 8.5 exits 255 here.
#[test]
fn test_runtime_fatal_does_not_resume_an_active_catch() {
    let source = r#"<?php
try {
    ob_start(function ($b) { throw new Exception('h'); });
    printf('%d %d', 1);
} catch (Exception $e) { echo "resumed\n"; }
echo "after\n";
"#;
    let (_dir, stdout, stderr, code) = run_routed("elephc_error_routing_fatal_no_resume", source, &[]);
    assert_eq!(code, Some(255), "{stdout:?} {stderr:?}");
    assert!(!stdout.contains("resumed") && !stdout.contains("after"), "{stdout:?}");
}

/// A chunked output handler (`ob_start($cb, 1)`) runs while the fatal report itself is written:
/// its exception must not resume the `try` that was active at the fatal (bailout clears the
/// handler chain first). php 8.6 exits 255 without resuming here.
#[test]
fn test_runtime_fatal_report_through_chunked_handler_does_not_resume() {
    let source = r#"<?php
ob_start(function ($b) { throw new Exception('h'); }, 1);
try { printf('%d %d', 1); } catch (Exception $e) { echo 'resumed'; }
echo "after\n";
"#;
    let (_dir, stdout, stderr, code) = run_routed("elephc_error_routing_fatal_chunked_no_resume", source, &[]);
    assert_eq!(code, Some(255), "{stdout:?} {stderr:?}");
    assert!(stdout.starts_with("\nFatal error: "), "{stdout:?}");
    assert!(!stdout.contains("resumed") && !stdout.contains("after"), "{stdout:?}");
}

/// php's fatal for a buffer started inside an output handler carries its `Stack trace:` block
/// after the location in the log copy, leaves it out under html_errors, and records only the
/// message for error_get_last(). elephc's trace lists no frame here (see `output_buffering.rs`).
#[test]
fn test_buffer_in_handler_fatal_trace_follows_each_channel() {
    for (call, name) in [("ob_start()", "ob_start"), ("highlight_string('<?php 1;', true)", "highlight_string")] {
        let source = format!(
            r#"<?php
register_shutdown_function(function () {{ $e = error_get_last(); echo "[", $e['type'], "|", $e['message'], "|", $e['line'], "]\n"; }});
ob_start(function ($b) {{ {call}; return $b; }});
echo "lost";
ob_end_flush();
"#
        );
        let message = format!("{name}(): Cannot use output buffering in output buffering display handlers");
        let recorded = format!("[1|{message}|3]\n");
        let logged = run_routed("elephc_error_routing_ob_fatal_log", &source, &["display_errors=0", "log_errors=1"]);
        assert_eq!(logged.3, Some(255), "{:?} {:?}", logged.1, logged.2);
        assert_eq!(logged.1, recorded);
        assert_eq!(logged.2, format!("PHP Fatal error:  {message} in {{FILE}} on line 3\nStack trace:\n#0 {{main}}\n"));
        let html = run_routed("elephc_error_routing_ob_fatal_html", &source, &["html_errors=1"]);
        assert_eq!(html.3, Some(255), "{:?} {:?}", html.1, html.2);
        assert_eq!(
            html.1,
            format!("<br />\n<b>Fatal error</b>:  {message} in <b>{{FILE}}</b> on line <b>3</b><br />\n{recorded}")
        );
        assert_eq!(html.2, "");
    }
}
