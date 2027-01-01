//! Purpose:
//! Web tests for session options and setters, version profiles with buffered output, nested error
//! handlers and `exit()`, each checked against the output of PHP's own server.
//!
//! Called from:
//! - `cargo test --test integration web_session_tests::options_and_handlers::`.
//!
//! Key details:
//! - Every test serves a compiled `--web` program; sessions use a private save path.

use super::*;

/// The same profile with the script's output held by `ob_start()`: php sends no head, so
/// `session_start()` reaches its option validation (the `TypeError` / `ValueError` / coercion
/// paths) instead of the late-start refusal the unbuffered profile hits.
fn assert_buffered_maintained_php_session_profile(version: &str, expected: &str) {
    assert_maintained_php_session_profile_with(version, expected, true);
}

/// The buffered profiles keep the option-validation coverage the late-start refusal hides from the
/// unbuffered ones: 8.2 and 8.3 coerce `'false'` leniently, 8.4 adds the long-prefix `ValueError`,
/// 8.5 throws `TypeError` for a non-bool `read_and_close` and `ValueError` for an integer key.
#[test]
fn maintained_php_session_profiles_with_buffered_output() {
    assert_buffered_maintained_php_session_profile("8.2", "6:absent:0:0:289:accepted:started");
    assert_buffered_maintained_php_session_profile("8.3", "6:absent:0:0:289:accepted:started");
    assert_buffered_maintained_php_session_profile("8.4", "6:absent:0:0:ValueError:accepted:started");
    assert_buffered_maintained_php_session_profile("8.5", "7:present:0:0:ValueError:TypeError:ValueError");
}

/// After output every session setter refuses with php's warning, answers false and leaves its
/// value alone. Reference output: `php -n -S` (output_buffering off) serving the same script
/// (php shows the warnings as HTML; the text, return values and values are the same).
#[test]
fn web_session_setters_after_output_match_php_server() {
    let dir = make_test_dir("sess_late_setters");
    let src = "<?php\necho \"x\\n\";\nvar_dump(session_name('X'));\nvar_dump(session_name());\nvar_dump(session_id('abc'));\nvar_dump(session_id());\nvar_dump(session_save_path('/tmp'));\nvar_dump(session_cache_limiter('private'));\nvar_dump(session_cache_limiter());\nvar_dump(session_cache_expire(10));\nvar_dump(session_cache_expire());\nvar_dump(headers_sent($f, $l), basename($f), $l);\nvar_dump(session_start());\nvar_dump(session_status());\n";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    let file = dir.join("app.php").canonicalize().unwrap();
    let f = file.display();
    let late = |func: &str, what: &str, line: u32| format!(
        "\nWarning: {func}(): {what} cannot be changed after headers have already been sent (sent from {f} on line 2) in {f} on line {line}\n"
    );
    let expected = format!(
        "x\n{}bool(false)\nstring(9) \"PHPSESSID\"\n{}bool(false)\nstring(0) \"\"\n{}bool(false)\n{}bool(false)\nstring(7) \"nocache\"\n{}bool(false)\nint(180)\nbool(true)\nstring(7) \"app.php\"\nint(2)\n\nWarning: session_start(): Session cannot be started after headers have already been sent (sent from {f} on line 2) in {f} on line 13\nbool(false)\nint(1)\n",
        late("session_name", "Session name", 3),
        late("session_id", "Session ID", 5),
        late("session_save_path", "Session save path", 7),
        late("session_cache_limiter", "Session cache limiter", 8),
        late("session_cache_expire", "Session cache expiration", 10),
    );
    assert!(resp.ends_with(&expected), "{resp:?}\nexpected {expected:?}");
}

/// Before any output `session_name()` still renames the session and `ini_get('session.name')`
/// follows it; the late setters keep the value and answer false, as under `php -n -S`.
#[test]
fn ini_get_session_name_tracks_session_name_before_output() {
    let dir = make_test_dir("ini_name_early");
    let src = "<?php $old = session_name('X'); $ini = ini_get('session.name'); var_dump(session_id('abc')); echo $old, '|', $ini, '|', session_name(), '|', session_id();";
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        resp.ends_with("string(0) \"\"\nPHPSESSID|X|X|abc"),
        "{:?}",
        resp
    );
}

/// Verifies `exit()` completes only the current web request and leaves the worker available for
/// a subsequent request, matching PHP's request-scoped termination semantics.
#[test]
fn exit_completes_web_request_without_killing_worker() {
    let dir = make_test_dir("web_exit");
    let bin = compile_web(&dir, "<?php echo 'ready'; exit(0);", "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let first = http_get(&addr, "/");
    let second = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert!(first.ends_with("ready"), "unexpected first response: {first:?}");
    assert!(second.ends_with("ready"), "unexpected second response: {second:?}");
}

/// Verifies the web error-handler API exposes the current handler and restores nested handlers in
/// the same stack order as PHP.
#[test]
fn get_error_handler_tracks_nested_set_and_restore() {
    let dir = make_test_dir("geterrhandler");
    let src = r#"<?php
class ErrorHandlerProbe { public function handle(): bool { return true; } }
$first = new ErrorHandlerProbe();
$second = new ErrorHandlerProbe();
echo get_error_handler() === null ? 'N' : 'n';
echo set_error_handler([$first, 'handle']) === null ? 'N' : 'n';
$current = get_error_handler();
echo is_array($current) ? 'A' : 'a';
$previous = set_error_handler([$second, 'handle']);
echo is_array($previous) ? 'A' : 'a';
restore_error_handler();
$current = get_error_handler();
echo is_array($current) ? 'A' : 'a';
restore_error_handler();
echo get_error_handler() === null ? 'N' : 'n';
"#;
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    assert!(resp.ends_with("NNAAAN"), "unexpected handler stack: {resp:?}");
}

/// Verifies a warning raised by compiled code reaches the registered handler, which suppresses the
/// default display by returning true, and that `restore_error_handler()` gives the display back:
/// the next warning is printed in the response body, as PHP does with `display_errors` on.
#[test]
fn set_error_handler_receives_a_warning_raised_by_compiled_code() {
    let dir = make_test_dir("errhandler_invoked");
    let src = r#"<?php
set_error_handler(function (int $severity, string $message, string $file, int $line): bool {
    echo "HANDLER[$severity]:$message|";
    return true;
});
$a = ['k' => 'v'];
$first = $a['absent-one'];
restore_error_handler();
$second = $a['absent-two'];
echo 'body-after';
"#;
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    let body = resp.split_once("\r\n\r\n").map(|(_, body)| body).unwrap_or_default();
    assert!(
        body.starts_with("HANDLER[2]:Undefined array key \"absent-one\"|\nWarning: Undefined array key \"absent-two\" in ")
            && body.ends_with(" on line 9\nbody-after"),
        "{resp:?}"
    );
}

/// php keeps the string `ini_set()` was given for a boolean `session.*` directive and derives the
/// flag from it, so `false` reads back `""`, `"off"` stays `"off"` and `true` reads `"1"`; the
/// returned previous value is the stored text too. The expected text is the output of the same
/// script under `php -n` 8.5.10 (an output buffer keeps the deprecations away from the head).
#[test]
fn session_boolean_ini_set_keeps_the_string_php_stores() {
    let dir = make_test_dir("session_bool_ini_text");
    let src = r####"<?php
ob_start();
error_reporting(0);
$opts = ['session.use_strict_mode','session.cookie_httponly','session.cookie_secure','session.use_cookies','session.use_only_cookies','session.lazy_write','session.use_trans_sid'];
$vals = [false, "", "0", "off", true, "1", "on", 0, 1, "yes"];
$out = [];
foreach ($opts as $o) {
    $row = [];
    foreach ($vals as $v) {
        $old = ini_set($o, $v);
        $row[] = var_export($old, true) . '>' . var_export(ini_get($o), true);
    }
    $out[] = $o . ': ' . implode(' ', $row);
}
ob_end_clean();
echo implode("\n", $out), "\n";
"####;
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let response = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    let expected = r####"session.use_strict_mode: '0'>'' ''>'' ''>'0' '0'>'off' 'off'>'1' '1'>'1' '1'>'on' 'on'>'0' '0'>'1' '1'>'yes'
session.cookie_httponly: '0'>'' ''>'' ''>'0' '0'>'off' 'off'>'1' '1'>'1' '1'>'on' 'on'>'0' '0'>'1' '1'>'yes'
session.cookie_secure: '0'>'' ''>'' ''>'0' '0'>'off' 'off'>'1' '1'>'1' '1'>'on' 'on'>'0' '0'>'1' '1'>'yes'
session.use_cookies: '1'>'' ''>'' ''>'0' '0'>'off' 'off'>'1' '1'>'1' '1'>'on' 'on'>'0' '0'>'1' '1'>'yes'
session.use_only_cookies: '1'>'' ''>'' ''>'0' '0'>'off' 'off'>'1' '1'>'1' '1'>'on' 'on'>'0' '0'>'1' '1'>'yes'
session.lazy_write: '1'>'' ''>'' ''>'0' '0'>'off' 'off'>'1' '1'>'1' '1'>'on' 'on'>'0' '0'>'1' '1'>'yes'
session.use_trans_sid: '0'>'' ''>'' ''>'0' '0'>'off' 'off'>'1' '1'>'1' '1'>'on' 'on'>'0' '0'>'1' '1'>'yes'
"####;
    assert!(response.ends_with(expected), "boolean session ini text diverged from php: {response:?}");
}

/// `session_start(['x' => v])` goes through the same text store as `ini_set()`: `ini_get()` reads
/// back the string php stored (`false` is `""`, `"off"` stays `"off"`). The expected text is the
/// output of the same script under `php -n` 8.5.10.
#[test]
fn session_start_boolean_options_keep_the_string_php_stores() {
    let dir = make_test_dir("session_bool_start_text");
    let src = r####"<?php
ob_start();
error_reporting(0);
session_save_path(sys_get_temp_dir());
$opts = ['use_strict_mode','cookie_httponly','cookie_secure','use_cookies','use_only_cookies','lazy_write','use_trans_sid'];
$vals = [false, "", "0", "off", true, "1", "on", 0, 1, "yes"];
$out = [];
foreach ($opts as $o) {
    $row = [];
    foreach ($vals as $v) {
        session_start([$o => $v]);
        $row[] = var_export(ini_get('session.' . $o), true);
        session_write_close();
    }
    $out[] = 'session.' . $o . ': ' . implode(' ', $row);
}
ob_end_clean();
echo implode("\n", $out), "\n";
"####;
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let response = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    let expected = r####"session.use_strict_mode: '' '' '0' 'off' '1' '1' 'on' '0' '1' 'yes'
session.cookie_httponly: '' '' '0' 'off' '1' '1' 'on' '0' '1' 'yes'
session.cookie_secure: '' '' '0' 'off' '1' '1' 'on' '0' '1' 'yes'
session.use_cookies: '' '' '0' 'off' '1' '1' 'on' '0' '1' 'yes'
session.use_only_cookies: '' '' '0' 'off' '1' '1' 'on' '0' '1' 'yes'
session.lazy_write: '' '' '0' 'off' '1' '1' 'on' '0' '1' 'yes'
session.use_trans_sid: '' '' '0' 'off' '1' '1' 'on' '0' '1' 'yes'
"####;
    assert!(response.ends_with(expected), "session_start boolean option text diverged from php: {response:?}");
}

/// Serves the profile script for one PHP version, with its output held by `ob_start()` or not, and
/// checks the response body.
pub(super) fn assert_maintained_php_session_profile_with(version: &str, expected: &str, buffered: bool) {
    let source = r#"<?php
$params = session_get_cookie_params();
echo count($params) . ':';
echo ini_get('session.cookie_partitioned') === false ? 'absent:' : 'present:';
echo ini_get('session.cookie_httponly') . ':' . ini_get('session.use_strict_mode') . ':';
try {
    echo strlen(session_create_id(str_repeat('a', 257)));
} catch (ValueError $e) {
    echo 'ValueError';
}
echo ':';
try {
    session_start(['read_and_close' => 'false']);
    echo 'accepted';
    session_write_close();
} catch (TypeError $e) {
    echo 'TypeError';
}
echo ':';
try {
    session_start([0 => 'false']);
    echo 'started';
} catch (ValueError $e) {
    echo 'ValueError';
}
"#;
    let source = if buffered { source.replacen("<?php\n", "<?php\nob_start();\n", 1) } else { source.to_string() };
    let source = source.as_str();
    let dir = make_test_dir(&format!("sess_php_{}{}", version.replace('.', "_"), if buffered { "_buffered" } else { "" }));
    let version_flag = format!("--php-version={version}");
    let bin = compile_web_with_flags(&dir, source, "app", &[&version_flag]);
    let port = free_port();
    let addr = format!("127.0.0.1:{port}");
    let mut child = spawn_server(&bin, &addr, "1");
    let response = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    // The script echoes before it calls `session_start()`, so PHP refuses both calls; PHP 8.5
    // started to say where the output began.
    let file = dir.join("app.php").canonicalize().unwrap();
    let file = file.display();
    let origin = if version == "8.5" { format!(" (sent from {file} on line 3)") } else { String::new() };
    let late = |line: u32| format!(
        "\nWarning: session_start(): Session cannot be started after headers have already been sent{origin} in {file} on line {line}\n"
    );
    let expected = if buffered {
        expected.to_string()
    } else {
        expected.replace(":accepted:started", &format!(":{}accepted:{}started", late(13), late(21)))
    };
    assert!(
        response.ends_with(&expected),
        "PHP {version} session profile mismatch: {response:?}"
    );
}

/// Every lookup that can see `SID` answers with the request's value, compiled or interpreted:
/// nothing before `session_start()`, then PHP's `name=id` when ids may travel in URLs.
#[test]
fn every_sid_lookup_reads_the_request_value() {
    let dir = make_test_dir("sid_lookups");
    let src = r#"<?php
error_reporting(E_ALL & ~E_DEPRECATED);
ob_start();
function probe(string $name): string {
    $flat = get_defined_constants();
    $grouped = get_defined_constants(true);
    $out = (defined('SID') ? 'y' : 'n') . (isset($flat['SID']) ? 'y' : 'n')
        . (isset($grouped['Core']['SID']) ? 'y' : 'n') . (isset($grouped['session']['SID']) ? 'y' : 'n');
    $code = 'return (defined("SID") ? "y" : "n") . (isset(get_defined_constants()["SID"]) ? "y" : "n");';
    $out .= eval($name === 'SID' ? $code : '');
    try { constant('SID'); $out .= 'y'; } catch (Error $e) { $out .= 'n'; }
    try { constant($name); $out .= 'y'; } catch (Error $e) { $out .= 'n'; }
    return $out;
}
$name = $_GET['name'] ?? 'SID';
echo probe($name), "\n";
session_start(['use_only_cookies' => 0]);
echo probe($name), "\n";
$want = session_name() . '=' . session_id();
$read = 'return SID . "," . constant("SID") . "," . get_defined_constants()["SID"];';
var_dump(SID === $want, constant('SID') === $want, constant($name) === $want);
var_dump(get_defined_constants(true)['session']['SID'] === $want);
var_dump(eval($name === 'SID' ? $read : '') === "$want,$want,$want");
"#;
    let bin = compile_web(&dir, src, "app");
    let port = free_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut child = spawn_server(&bin, &addr, "1");
    let resp = http_get(&addr, "/");
    let _ = child.kill();
    let _ = child.wait();
    let expected = format!("nnnnnnnn\nyynyyyyy\n{}", "bool(true)\n".repeat(5));
    assert!(resp.ends_with(&expected), "{resp:?}");
}
