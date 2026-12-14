//! Purpose:
//! End-to-end tests for PHP's execution time limit: `set_time_limit()`, the
//! `max_execution_time` directive behind the ini wrappers, and the CPU timer that ends a
//! program with PHP's fatal error when it expires.
//!
//! Called from:
//! - `cargo test --test codegen_tests_core test_core_time_limit_`.
//!
//! Key details:
//! - Expected output was taken from PHP 8.5.10 (`php -n`). The fatal error differs on purpose
//!   in its location: the signal handler cannot know the interrupted statement, so it reports
//!   `Unknown on line 0` as the allocator's fatal does, and PHP 8.5's `Stack trace:` block is
//!   not printed. Shutdown functions do not run after the timeout, where php-src runs them.
//! - The timeout fixtures burn real CPU time, one or two seconds each, because the limit counts
//!   CPU time and accepts whole seconds only. Their loops stop after twenty seconds of wall time
//!   and print `survived`, so a limit that never fires fails the test instead of hanging it.

use std::fs;

use crate::support::*;

/// The fatal error a one-second limit ends the program with.
const ONE_SECOND_FATAL: &str =
    "\nFatal error: Maximum execution time of 1 second exceeded in Unknown on line 0\n";

/// Verifies `set_time_limit()` and the `max_execution_time` arms of `ini_get()`, `ini_set()`,
/// `ini_alter()`, `ini_restore()`, `ini_get_all()` and `get_cfg_var()` against PHP 8.5.10:
/// the directive keeps its text as given (`abc`, ` 12x`, the empty string of `null`), the
/// seconds of `set_time_limit()` are written in decimal, and the dynamic call forms reach it.
#[test]
fn test_core_time_limit_directive_round_trips() {
    let out = compile_and_run(
        r##"<?php
var_dump(ini_get("max_execution_time"));
var_dump(set_time_limit(-3), ini_get("max_execution_time"));
var_dump(ini_set("max_execution_time", "abc"), ini_get("max_execution_time"));
var_dump(ini_set("max_execution_time", " 12x"), ini_get("max_execution_time"));
var_dump(ini_alter("max_execution_time", 40), ini_get("max_execution_time"));
var_dump(ini_set("max_execution_time", null), ini_get("max_execution_time"));
var_dump(set_time_limit(PHP_INT_MIN), ini_get("max_execution_time"));
var_dump(ini_restore("max_execution_time"), ini_get("max_execution_time"));
var_dump(ini_get_all()["max_execution_time"]);
set_time_limit(99999999999);
var_dump(ini_get_all("core", false)["max_execution_time"]);
$f = "set_time_limit";
var_dump($f(7), call_user_func("set_time_limit", 8), ini_get("max_execution_time"));
var_dump(set_time_limit(0), get_cfg_var("max_execution_time"));
"##,
    );
    assert_eq!(
        out,
        r##"string(1) "0"
bool(true)
string(2) "-3"
string(2) "-3"
string(3) "abc"
string(3) "abc"
string(4) " 12x"
string(4) " 12x"
string(2) "40"
string(2) "40"
string(0) ""
bool(true)
string(20) "-9223372036854775808"
NULL
string(1) "0"
array(3) {
  ["global_value"]=>
  string(1) "0"
  ["local_value"]=>
  string(1) "0"
  ["access"]=>
  int(7)
}
string(11) "99999999999"
bool(true)
bool(true)
string(1) "8"
bool(true)
string(1) "0"
"##
    );
}

/// Verifies `set_time_limit()` resolves case-insensitively and from a namespace through the
/// global fallback, as PHP 8.5.10 does.
#[test]
fn test_core_time_limit_name_resolves_from_a_namespace() {
    let out = compile_and_run(
        r#"<?php
namespace App;
var_dump(SET_TIME_LIMIT(3), \ini_get("max_execution_time"));
var_dump(Set_Time_Limit(seconds: 0), ini_get("max_execution_time"));
"#,
    );
    assert_eq!(out, "bool(true)\nstring(1) \"3\"\nbool(true)\nstring(1) \"0\"\n");
}

/// Verifies `set_time_limit()` refuses at runtime what PHP's `int` parameter refuses, against
/// PHP 8.5.10: a non-numeric or out-of-range string held in a `string` variable, and a boxed
/// string, array or object, throw `TypeError` and leave the directive (and the timer) as it
/// was; numeric strings with blanks, exponents or a fraction bind as PHP binds them.
#[test]
fn test_core_time_limit_refuses_runtime_values_php_rejects() {
    let out = compile_and_run(
        r##"<?php
set_error_handler(function (int $no, string $message): bool { echo $no, "|", $message, "\n"; return true; });
function limit(string $s): void { set_time_limit($s); }
set_time_limit(5);
try { limit("abc"); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
echo ini_get("max_execution_time"), "\n";
limit(" 7 ");
echo ini_get("max_execution_time"), "\n";
limit("1e1");
echo ini_get("max_execution_time"), "\n";
try { limit("1e100"); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
limit("6.5");
echo ini_get("max_execution_time"), "\n";
$values = [3, "x", [2], new stdClass, "8", 2.0, true, "4 "];
foreach ($values as $v) {
    try { set_time_limit($v); echo ini_get("max_execution_time"), "\n"; }
    catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
set_time_limit(0);
echo ini_get("max_execution_time"), "\n";
"##,
    );
    assert_eq!(
        out,
        r##"set_time_limit(): Argument #1 ($seconds) must be of type int, string given
5
7
10
set_time_limit(): Argument #1 ($seconds) must be of type int, string given
8192|Implicit conversion from float-string "6.5" to int loses precision
6
3
set_time_limit(): Argument #1 ($seconds) must be of type int, string given
set_time_limit(): Argument #1 ($seconds) must be of type int, array given
set_time_limit(): Argument #1 ($seconds) must be of type int, stdClass given
8
2
1
4
0
"##
    );
}

/// Verifies a `strict_types=1` caller binds only an int to `set_time_limit()`, against PHP
/// 8.5.10: a literal, a typed variable, a boxed `mixed` value, an `int|null` result, a dynamic
/// name and `call_user_func()` throw `TypeError` for every other value (booleans named `true` or
/// `false`) and leave the directive as it was, so `false` cannot lift the limit.
#[test]
fn test_core_time_limit_strict_types_binds_only_an_int() {
    let out = compile_and_run(
        r##"<?php
declare(strict_types=1);
function maybe(int $x): ?int { return $x > 0 ? $x : null; }
function limit(mixed $v): void {
    try { set_time_limit($v); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
set_time_limit(5);
foreach ([false, true, "7", 6.0, 6.5, null, [1]] as $v) { limit($v); }
try { set_time_limit("7"); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { set_time_limit(6.0); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { set_time_limit(true); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { set_time_limit(null); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
$off = random_int(0, 0) === 1;
try { set_time_limit($off); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { set_time_limit(maybe(0)); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
$f = "set_time_limit";
try { $f(false); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { call_user_func("set_time_limit", "6"); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
echo ini_get("max_execution_time"), "\n";
limit(9);
echo ini_get("max_execution_time"), "\n";
set_time_limit(maybe(4));
echo ini_get("max_execution_time"), "\n";
set_time_limit(0);
"##,
    );
    let refused = |given: &str| format!("set_time_limit(): Argument #1 ($seconds) must be of type int, {given} given\n");
    let expected: String = [
        "false", "true", "string", "float", "float", "null", "array",
        "string", "float", "true", "null", "false", "null", "false", "string",
    ]
    .iter()
    .map(|given| refused(given))
    .collect::<String>()
        + "5\n9\n4\n";
    assert_eq!(out, expected);
}

/// Verifies a coercive `null` argument binds `set_time_limit()` to 0 after PHP 8.5.10's
/// null-argument deprecation, whether it is a literal, a boxed `mixed` value or an `int|null`
/// result, while a boxed bool still converts silently.
#[test]
fn test_core_time_limit_coercive_null_is_deprecated() {
    let out = compile_and_run(
        r##"<?php
set_error_handler(function (int $no, string $message): bool { echo $no, "|", $message, "\n"; return true; });
function maybe(int $x): ?int { return $x > 0 ? $x : null; }
function limit(mixed $v): void { set_time_limit($v); echo ini_get("max_execution_time"), "\n"; }
set_time_limit(5);
set_time_limit(null);
echo ini_get("max_execution_time"), "\n";
limit(7);
limit(null);
set_time_limit(5);
set_time_limit(maybe(0));
echo ini_get("max_execution_time"), "\n";
set_time_limit(maybe(4));
echo ini_get("max_execution_time"), "\n";
limit(true);
limit(false);
"##,
    );
    let deprecated = "8192|set_time_limit(): Passing null to parameter #1 ($seconds) of type int is deprecated\n";
    assert_eq!(out, format!("{deprecated}0\n7\n{deprecated}0\n{deprecated}0\n4\n1\n0\n"));
}

/// Verifies a `set_time_limit` callable chosen at run time binds by the invoking file's
/// `strict_types`, like PHP 8.5.10: a strict `$f(false)`, first-class callable,
/// `call_user_func()` or `call_user_func_array()` throws `TypeError` and keeps the limit. The
/// descriptor invoker used to cast the argument to `int` before the wrapper ran, so `false`
/// removed the limit.
#[test]
fn test_core_time_limit_strict_types_binds_runtime_selected_callables() {
    let out = compile_and_run(
        r##"<?php
declare(strict_types=1);
function pick(): string { $names = ["strlen", "set_time_limit"]; return $names[random_int(1, 1)]; }
$f = pick();
set_time_limit(5);
try { $f(false); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { $f("6"); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { $f(null); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
$g = set_time_limit(...);
try { $g(true); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { call_user_func($f, 6.0); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { call_user_func_array($f, ["8"]); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
echo ini_get("max_execution_time"), "\n";
$f(7);
echo ini_get("max_execution_time"), "\n";
set_time_limit(0);
"##,
    );
    let refused = |given: &str| format!("set_time_limit(): Argument #1 ($seconds) must be of type int, {given} given\n");
    let expected: String = ["false", "string", "null", "true", "float", "string"]
        .iter()
        .map(|given| refused(given))
        .collect::<String>()
        + "5\n7\n";
    assert_eq!(out, expected);
}

/// Verifies callbacks an internal function invokes bind `set_time_limit()` coercively, as
/// PHP 8.5.10 does whatever the file's `strict_types`, while a coercive runtime-selected call
/// applies PHP's own `int` binding: the `null` deprecation, the precision deprecation and the
/// `TypeError` for a non-numeric string or an array. The unrolled `array_map()` used to
/// inherit the file's strict mode, and the invoker cast `null` and `"abc"` to 0 silently.
#[test]
fn test_core_time_limit_internal_and_coercive_callbacks_bind_like_php() {
    let strict = compile_and_run(
        r##"<?php
declare(strict_types=1);
set_error_handler(function (int $no, string $message): bool { echo $no, "|", $message, "\n"; return true; });
function pick(): string { $names = ["strlen", "set_time_limit"]; return $names[random_int(1, 1)]; }
set_time_limit(5);
echo count(array_map("set_time_limit", [false])), ini_get("max_execution_time"), "\n";
echo count(array_map("set_time_limit", [null])), ini_get("max_execution_time"), "\n";
echo count(array_map(pick(), [9, 8.0])), ini_get("max_execution_time"), "\n";
set_time_limit(0);
"##,
    );
    let deprecated = "8192|set_time_limit(): Passing null to parameter #1 ($seconds) of type int is deprecated\n";
    assert_eq!(strict, format!("10\n{deprecated}10\n28\n"));
    let coercive = compile_and_run(
        r##"<?php
set_error_handler(function (int $no, string $message): bool { echo $no, "|", $message, "\n"; return true; });
function pick(): string { $names = ["strlen", "set_time_limit"]; return $names[random_int(1, 1)]; }
$f = pick();
set_time_limit(5);
$f(null); echo ini_get("max_execution_time"), "\n";
$f("7"); echo ini_get("max_execution_time"), "\n";
$f(6.5); echo ini_get("max_execution_time"), "\n";
$f(true); echo ini_get("max_execution_time"), "\n";
try { $f("abc"); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { $f([1]); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
echo ini_get("max_execution_time"), "\n";
call_user_func($f, false); echo ini_get("max_execution_time"), "\n";
set_time_limit(0);
"##,
    );
    let refused = |given: &str| format!("set_time_limit(): Argument #1 ($seconds) must be of type int, {given} given\n");
    assert_eq!(
        coercive,
        format!(
            "{deprecated}0\n7\n8192|Implicit conversion from float 6.5 to int loses precision\n6\n1\n{}{}1\n0\n",
            refused("string"),
            refused("array"),
        ),
    );
}

/// Verifies a fresh string or boxed array a runtime-selected `set_time_limit` callable refuses
/// under `strict_types=1` is released when its `TypeError` is caught.
#[test]
fn test_core_time_limit_refused_callable_arguments_are_released() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
declare(strict_types=1);
function pick(): string { $names = ["strlen", "set_time_limit"]; return $names[random_int(1, 1)]; }
function run(): int {
    $f = pick();
    $refused = 0;
    for ($i = 0; $i < 50; $i++) {
        try { $f(str_repeat("x", 1024 + $i) . "y"); } catch (TypeError $e) { $refused++; }
        try { $f(json_decode('["a","b"]')); } catch (TypeError $e) { $refused++; }
    }
    return $refused;
}
echo run(), "\n";
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "100\n", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies a refused temporary argument is released when its `TypeError` is caught: a fresh
/// string, a fresh boxed array and a fresh boxed string, refused over and over inside a
/// function, leave the heap clean. Without `MAY_THROW` on `set_time_limit()` the caller did not
/// pin its temporaries across the call and one of them leaked per refusal.
#[test]
fn test_core_time_limit_refused_temporaries_are_released() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function run(): int {
    $refused = 0;
    for ($i = 0; $i < 50; $i++) {
        try { set_time_limit(str_repeat("x", 1024 + $i) . "y"); } catch (TypeError $e) { $refused++; }
        try { set_time_limit(json_decode('["a","b"]')); } catch (TypeError $e) { $refused++; }
        try { set_time_limit(strtoupper(json_decode('"abc"'))); } catch (TypeError $e) { $refused++; }
    }
    return $refused;
}
echo run(), "\n";
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "150\n", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies an expired `set_time_limit(1)` ends a CPU-bound loop with PHP's fatal error on
/// stdout and status 255, after the output written before it and without the shutdown
/// function, which only php-src's unwinding would run.
#[test]
fn test_core_time_limit_expiry_is_a_fatal_error() {
    let output = compile_and_run_capture_raw(
        r#"<?php
register_shutdown_function(function () { echo "shutdown\n"; });
echo "start\n";
set_time_limit(1);
$start = hrtime(true);
$i = 0;
while (hrtime(true) - $start < 20000000000) {
    $i++;
}
echo "survived\n";
"#,
    );
    assert_eq!(output.status.code(), Some(255), "stdout: {}\nstderr: {}", output.stdout, output.stderr);
    assert_eq!(output.stdout, format!("start\n{ONE_SECOND_FATAL}"));
}

/// Verifies the startup `max_execution_time` from `--ini` arms the timer before the first
/// statement, reads back through `ini_get()` and `ini_get_all()`, reports plural seconds, and
/// follows `display_errors=stderr` like every other diagnostic.
#[test]
fn test_core_time_limit_startup_value_arms_the_timer() {
    let ini = [("max_execution_time", "2"), ("display_errors", "stderr")]
        .map(|(name, value)| (name.to_string(), value.to_string()));
    let output = compile_and_run_capture_with_ini(
        r#"<?php
echo ini_get("max_execution_time"), "|", ini_get_all("core")["max_execution_time"]["global_value"], "\n";
$start = hrtime(true);
$i = 0;
while (hrtime(true) - $start < 20000000000) {
    $i++;
}
echo "survived\n";
"#,
        &ini,
    );
    assert_eq!(output.status.code(), Some(255), "stdout: {}\nstderr: {}", output.stdout, output.stderr);
    assert_eq!(output.stdout, "2|2\n");
    assert_eq!(
        output.stderr,
        "\nFatal error: Maximum execution time of 2 seconds exceeded in Unknown on line 0\n"
    );
}

/// Verifies `set_time_limit(0)` lifts an armed limit: the loop outlives the second it set,
/// and no stale expiry ends the program afterwards. The loop runs two seconds of wall time,
/// so it still spends more than one second of CPU time on a runner that halves its share.
#[test]
fn test_core_time_limit_zero_lifts_the_limit() {
    let output = compile_and_run_capture_raw(
        r#"<?php
set_time_limit(1);
set_time_limit(0);
$start = hrtime(true);
$i = 0;
while (hrtime(true) - $start < 2000000000) {
    $i++;
}
echo "done\n";
"#,
    );
    assert!(output.success, "stdout: {}\nstderr: {}", output.stdout, output.stderr);
    assert_eq!(output.stdout, "done\n");
}

/// Verifies `set_time_limit()` runs inside `eval()` on the compiled routine and moves the
/// same directive the compiled program reads.
#[test]
fn test_core_time_limit_runs_inside_eval() {
    let out = compile_and_run(
        r#"<?php
eval('var_dump(set_time_limit(9));');
var_dump(ini_get("max_execution_time"));
set_time_limit(0);
"#,
    );
    assert_eq!(out, "bool(true)\nstring(1) \"9\"\n");
}

/// Verifies a `--with-monitoring` build, whose sampler owns `ITIMER_PROF`, keeps both clocks:
/// alone the binary ends on its one-second limit, and under `elephc monitor --live` the sampler
/// still collects samples while the armed two-second limit still ends the program. Sharing the
/// profiling timer would lose one of the two, so the fixture caps its loop at six seconds of
/// wall time and prints `survived` instead of hanging when the limit is the one lost.
#[test]
fn test_core_time_limit_survives_the_monitoring_sampler() {
    let dir = make_cli_test_dir("elephc_time_limit_monitoring");
    fs::write(
        dir.join("spin.php"),
        r#"<?php
function spin(int $n): int { return ($n * 31 + 7) % 1000003; }
$limit = (int) getenv("SPIN_LIMIT");
echo "start\n";
set_time_limit($limit);
$n = 0;
$start = hrtime(true);
while (hrtime(true) - $start < 6000000000) { $n = spin($n); }
echo "survived\n";
"#,
    )
    .expect("write the monitoring fixture");
    let compile = elephc_cli_command(&dir)
        .args(["--with-monitoring", "spin.php"])
        .output()
        .expect("run elephc build --with-monitoring");
    assert!(
        compile.status.success(),
        "compile failed\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&compile.stdout),
        String::from_utf8_lossy(&compile.stderr)
    );

    let alone = std::process::Command::new(dir.join("spin"))
        .env("SPIN_LIMIT", "1")
        .output()
        .expect("run the monitored binary");
    assert_eq!(
        alone.status.code(),
        Some(255),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&alone.stdout),
        String::from_utf8_lossy(&alone.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&alone.stdout), format!("start\n{ONE_SECOND_FATAL}"));

    let watched = elephc_root_command(&dir)
        .args(["monitor", "./spin", "--live", "--duration", "1"])
        .env("SPIN_LIMIT", "2")
        .output()
        .expect("run elephc monitor --live");
    let report = format!(
        "{}{}",
        String::from_utf8_lossy(&watched.stdout),
        String::from_utf8_lossy(&watched.stderr)
    );
    assert!(
        report.contains("Maximum execution time of 2 seconds exceeded") && !report.contains("survived"),
        "the sampled program must still end on its time limit:\n{report}"
    );
    let samples = report
        .lines()
        .find_map(|line| line.trim().strip_prefix("samples: "))
        .and_then(|count| count.trim().parse::<u64>().ok());
    assert!(
        samples.is_some_and(|count| count > 0),
        "the sampler must keep sampling while the limit is armed:\n{report}"
    );
    let _ = fs::remove_dir_all(&dir);
}
