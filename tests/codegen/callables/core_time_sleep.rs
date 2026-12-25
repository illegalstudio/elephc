//! Purpose:
//! End-to-end tests for ext/standard's `time_nanosleep()` and `time_sleep_until()`.
//!
//! Called from:
//! - `cargo test --test codegen_tests_core test_core_time_sleep_`.
//!
//! Key details:
//! - The binding, `ValueError` and warning expectations were taken from PHP 8.5.10 (`php -n`)
//!   on the same fixtures. Sleeps stay below half a second, except the signal fixture, which
//!   needs `pcntl_alarm()`'s one-second resolution.
//! - Elapsed times are checked against lower bounds only: a loaded machine can only make a
//!   sleep longer.

use crate::support::*;

/// Replaces the file path PHP and elephc print in an uncaught diagnostic with `%s`.
fn without_paths(out: &str) -> String {
    out.lines()
        .map(|line| match (line.find(" in /"), line.rfind(" on line ")) {
            (Some(start), Some(end)) if start < end => format!("{} in %s{}", &line[..start], &line[end..]),
            _ => line.to_string(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Verifies both builtins sleep for the time asked and answer `true`.
#[test]
fn test_core_time_sleep_sleeps_for_the_requested_time() {
    let out = compile_and_run(
        r##"<?php
$start = microtime(true);
var_dump(time_nanosleep(0, 200000000));
echo microtime(true) - $start >= 0.19 ? "slept" : "woke early", "\n";
$start = microtime(true);
var_dump(time_sleep_until($start + 0.3));
echo microtime(true) - $start >= 0.29 ? "slept" : "woke early", "\n";
"##,
    );
    assert_eq!(out, "bool(true)\nslept\nbool(true)\nslept\n");
}

/// Verifies `time_nanosleep()` binds both `int`s by PHP's coercive rules, raw and boxed, and throws
/// php-src's `ValueError`s: a negative value after both arguments bound, and `nanosleep()`'s
/// `EINVAL` for a nanosecond count past 999999999. PHP 8.5.10 prints this output.
#[test]
fn test_core_time_sleep_time_nanosleep_binds_like_php() {
    let out = compile_and_run(
        r##"<?php
set_error_handler(function (int $no, string $message): bool { echo $no, "|", $message, "\n"; return true; });
class Box {}
foreach ([[0, 0], ["0", "1"], [false, 1], [null, 1], [0, null], [0.5, 0], ["0.5", 0], [0, " 5"], [0, "1e3"],
    [0, 1000000000], [0, 1.0e9], [0, PHP_INT_MAX], [-1, 0], [0, -1], [-1, "x"], ["x", 0], [[], 0],
    [0, new Box()], [0, "5abc"]] as [$seconds, $nanoseconds]) {
    try { echo json_encode(time_nanosleep($seconds, $nanoseconds)), "\n"; }
    catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
}
$none = null;
var_dump(time_nanosleep(false, $none));
var_dump(time_nanosleep("0", 0.0));
try { time_nanosleep(new Box(), 0); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"##,
    );
    assert_eq!(
        out,
        r##"true
true
true
8192|time_nanosleep(): Passing null to parameter #1 ($seconds) of type int is deprecated
true
8192|time_nanosleep(): Passing null to parameter #2 ($nanoseconds) of type int is deprecated
true
8192|Implicit conversion from float 0.5 to int loses precision
true
8192|Implicit conversion from float-string "0.5" to int loses precision
true
true
true
ValueError: Nanoseconds was not in the range 0 to 999 999 999 or seconds was negative
ValueError: Nanoseconds was not in the range 0 to 999 999 999 or seconds was negative
ValueError: Nanoseconds was not in the range 0 to 999 999 999 or seconds was negative
ValueError: time_nanosleep(): Argument #1 ($seconds) must be greater than or equal to 0
ValueError: time_nanosleep(): Argument #2 ($nanoseconds) must be greater than or equal to 0
TypeError: time_nanosleep(): Argument #2 ($nanoseconds) must be of type int, string given
TypeError: time_nanosleep(): Argument #1 ($seconds) must be of type int, string given
TypeError: time_nanosleep(): Argument #1 ($seconds) must be of type int, array given
TypeError: time_nanosleep(): Argument #2 ($nanoseconds) must be of type int, Box given
TypeError: time_nanosleep(): Argument #2 ($nanoseconds) must be of type int, string given
8192|time_nanosleep(): Passing null to parameter #2 ($nanoseconds) of type int is deprecated
bool(true)
bool(true)
time_nanosleep(): Argument #1 ($seconds) must be of type int, Box given
"##
    );
}

/// Verifies `time_sleep_until()` binds its `float` by PHP's coercive rules, raw and boxed, objects
/// named by their runtime class, throws php-src's range `ValueError` (NaN and infinities
/// included) and warns for a past target. The shared call lowering used to widen a raw `null`
/// to 0.0 before the guard, dropping the deprecation. PHP 8.5.10 prints this output.
#[test]
fn test_core_time_sleep_time_sleep_until_binds_like_php() {
    let out = compile_and_run(
        r##"<?php
set_error_handler(function (int $no, string $message): bool { echo $no, "|", $message, "\n"; return true; });
class Box {}
class Base {}
class Child extends Base {}
enum Suit { case Hearts; }
function past(Base $item): void {
    try { time_sleep_until($item); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
foreach ([1, "1", "1.5", " 1", "1 ", "1e3", "1abc", "abc", true, false, null, 1.5, [], new Box(), NAN, INF, -INF,
    -1.0, "-1", -0.0, 18446744074.0, PHP_INT_MAX] as $timestamp) {
    try { echo json_encode(time_sleep_until($timestamp)), "\n"; }
    catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
}
$none = null;
var_dump(time_sleep_until($none));
var_dump(time_sleep_until(true));
var_dump(time_sleep_until(" 2 "));
var_dump(time_sleep_until(2.5));
try { time_sleep_until(PHP_INT_MAX); } catch (ValueError $e) { echo $e->getMessage(), "\n"; }
try { time_sleep_until(new Box()); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { time_sleep_until(Suit::Hearts); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
past(new Child());
"##,
    );
    assert_eq!(
        out,
        r##"2|time_sleep_until(): Argument #1 ($timestamp) must be greater than or equal to the current time
false
2|time_sleep_until(): Argument #1 ($timestamp) must be greater than or equal to the current time
false
2|time_sleep_until(): Argument #1 ($timestamp) must be greater than or equal to the current time
false
2|time_sleep_until(): Argument #1 ($timestamp) must be greater than or equal to the current time
false
2|time_sleep_until(): Argument #1 ($timestamp) must be greater than or equal to the current time
false
2|time_sleep_until(): Argument #1 ($timestamp) must be greater than or equal to the current time
false
TypeError: time_sleep_until(): Argument #1 ($timestamp) must be of type float, string given
TypeError: time_sleep_until(): Argument #1 ($timestamp) must be of type float, string given
2|time_sleep_until(): Argument #1 ($timestamp) must be greater than or equal to the current time
false
2|time_sleep_until(): Argument #1 ($timestamp) must be greater than or equal to the current time
false
8192|time_sleep_until(): Passing null to parameter #1 ($timestamp) of type float is deprecated
2|time_sleep_until(): Argument #1 ($timestamp) must be greater than or equal to the current time
false
2|time_sleep_until(): Argument #1 ($timestamp) must be greater than or equal to the current time
false
TypeError: time_sleep_until(): Argument #1 ($timestamp) must be of type float, array given
TypeError: time_sleep_until(): Argument #1 ($timestamp) must be of type float, Box given
ValueError: time_sleep_until(): Argument #1 ($timestamp) must be between 0 and 18446744073
ValueError: time_sleep_until(): Argument #1 ($timestamp) must be between 0 and 18446744073
ValueError: time_sleep_until(): Argument #1 ($timestamp) must be between 0 and 18446744073
ValueError: time_sleep_until(): Argument #1 ($timestamp) must be between 0 and 18446744073
ValueError: time_sleep_until(): Argument #1 ($timestamp) must be between 0 and 18446744073
2|time_sleep_until(): Argument #1 ($timestamp) must be greater than or equal to the current time
false
ValueError: time_sleep_until(): Argument #1 ($timestamp) must be between 0 and 18446744073
ValueError: time_sleep_until(): Argument #1 ($timestamp) must be between 0 and 18446744073
8192|time_sleep_until(): Passing null to parameter #1 ($timestamp) of type float is deprecated
2|time_sleep_until(): Argument #1 ($timestamp) must be greater than or equal to the current time
bool(false)
2|time_sleep_until(): Argument #1 ($timestamp) must be greater than or equal to the current time
bool(false)
2|time_sleep_until(): Argument #1 ($timestamp) must be greater than or equal to the current time
bool(false)
2|time_sleep_until(): Argument #1 ($timestamp) must be greater than or equal to the current time
bool(false)
time_sleep_until(): Argument #1 ($timestamp) must be between 0 and 18446744073
time_sleep_until(): Argument #1 ($timestamp) must be of type float, Box given
time_sleep_until(): Argument #1 ($timestamp) must be of type float, Suit given
time_sleep_until(): Argument #1 ($timestamp) must be of type float, Child given
"##
    );
}

/// Verifies a strict file refuses what PHP's strict mode refuses at both builtins, an int still
/// widening to the `float`, through direct calls, a run-time name and `call_user_func()`, and
/// that `@` silences the past-target warning. PHP 8.5.10 prints this output.
#[test]
fn test_core_time_sleep_strict_types_refuses_other_types() {
    let out = compile_and_run(
        r##"<?php
declare(strict_types=1);
set_error_handler(function (int $no, string $message): bool { echo $no, "|", $message, "\n"; return true; });
function pick(): string { $names = ["strlen", "time_sleep_until"]; return $names[random_int(1, 1)]; }
$until = pick();
$flag = $argc > 5;
$none = $argc > 5 ? 1.0 : null;
$text = $argc > 5 ? "1" : "2";
foreach ([1, 1.0, "1", true, null] as $timestamp) {
    try { echo json_encode(time_sleep_until($timestamp)), "\n"; }
    catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
}
foreach ([[0, 1], [0.0, 1], ["0", 1], [true, 1], [null, 1], [0, false], [0, 1.0], [-1, 0], [-1, "x"]] as [$seconds, $nanoseconds]) {
    try { echo json_encode(time_nanosleep($seconds, $nanoseconds)), "\n"; }
    catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
}
try { time_sleep_until($flag); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { time_sleep_until($none); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { time_sleep_until($text); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { time_sleep_until(false); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { time_nanosleep(0, true); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { $until(true); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { $until("2"); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { call_user_func("time_nanosleep", "0", 1); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
var_dump(@time_sleep_until(1), @$until(2));
"##,
    );
    assert_eq!(
        out,
        r##"2|time_sleep_until(): Argument #1 ($timestamp) must be greater than or equal to the current time
false
2|time_sleep_until(): Argument #1 ($timestamp) must be greater than or equal to the current time
false
TypeError: time_sleep_until(): Argument #1 ($timestamp) must be of type float, string given
TypeError: time_sleep_until(): Argument #1 ($timestamp) must be of type float, true given
TypeError: time_sleep_until(): Argument #1 ($timestamp) must be of type float, null given
true
TypeError: time_nanosleep(): Argument #1 ($seconds) must be of type int, float given
TypeError: time_nanosleep(): Argument #1 ($seconds) must be of type int, string given
TypeError: time_nanosleep(): Argument #1 ($seconds) must be of type int, true given
TypeError: time_nanosleep(): Argument #1 ($seconds) must be of type int, null given
TypeError: time_nanosleep(): Argument #2 ($nanoseconds) must be of type int, false given
TypeError: time_nanosleep(): Argument #2 ($nanoseconds) must be of type int, float given
ValueError: time_nanosleep(): Argument #1 ($seconds) must be greater than or equal to 0
TypeError: time_nanosleep(): Argument #2 ($nanoseconds) must be of type int, string given
time_sleep_until(): Argument #1 ($timestamp) must be of type float, false given
time_sleep_until(): Argument #1 ($timestamp) must be of type float, null given
time_sleep_until(): Argument #1 ($timestamp) must be of type float, string given
time_sleep_until(): Argument #1 ($timestamp) must be of type float, false given
time_nanosleep(): Argument #2 ($nanoseconds) must be of type int, true given
time_sleep_until(): Argument #1 ($timestamp) must be of type float, true given
time_sleep_until(): Argument #1 ($timestamp) must be of type float, string given
time_nanosleep(): Argument #1 ($seconds) must be of type int, string given
2|time_sleep_until(): Argument #1 ($timestamp) must be greater than or equal to the current time
2|time_sleep_until(): Argument #1 ($timestamp) must be greater than or equal to the current time
bool(false)
bool(false)
"##
    );
}

/// Verifies a signal handler interrupting `time_nanosleep()` makes it answer the time left, as
/// php-src builds it, while `time_sleep_until()` sleeps on to its target; the handlers run
/// at `pcntl_signal_dispatch()`. PHP 8.5.10 prints this output.
#[test]
fn test_core_time_sleep_signals_interrupt_and_resume() {
    let out = compile_and_run(
        r##"<?php
pcntl_signal(SIGALRM, function (int $signal): void { echo "handler ", $signal, "\n"; });
pcntl_alarm(1);
$left = time_nanosleep(3, 0);
echo gettype($left), " ", json_encode(array_keys($left)), "\n";
echo $left["seconds"] >= 1 && $left["seconds"] <= 2 ? "seconds left" : "bad seconds", "\n";
echo $left["nanoseconds"] >= 0 && $left["nanoseconds"] < 1000000000 ? "nanoseconds left" : "bad nanoseconds", "\n";
pcntl_signal_dispatch();
pcntl_alarm(1);
$start = microtime(true);
var_dump(time_sleep_until($start + 1.6));
echo microtime(true) - $start >= 1.55 ? "slept to the target" : "woke early", "\n";
pcntl_signal_dispatch();
"##,
    );
    assert_eq!(
        out,
        r##"array ["seconds","nanoseconds"]
seconds left
nanoseconds left
handler 14
bool(true)
slept to the target
handler 14
"##
    );
}

/// Verifies a first-class callable binds its arguments left to right, as PHP does: an object
/// whose class is known statically reaches the guard boxed, after the earlier arguments bound,
/// instead of a compile-time-typed check refusing it first.
#[test]
fn test_core_time_sleep_callables_bind_arguments_in_order() {
    let out = compile_and_run(
        r##"<?php
set_error_handler(function (int $no, string $msg): bool { echo "[$no] $msg\n"; return true; });
function pick(mixed $v): mixed { return $v; }
$f = time_nanosleep(...);
$o = new \stdClass();
try { $f(pick("x"), $o); } catch (\TypeError $e) { echo $e->getMessage(), "\n"; }
try { $f(null, $o); } catch (\TypeError $e) { echo $e->getMessage(), "\n"; }
$g = time_sleep_until(...);
try { $g($o); } catch (\TypeError $e) { echo $e->getMessage(), "\n"; }
"##,
    );
    assert_eq!(
        out,
        "time_nanosleep(): Argument #1 ($seconds) must be of type int, string given\n\
         [8192] time_nanosleep(): Passing null to parameter #1 ($seconds) of type int is deprecated\n\
         time_nanosleep(): Argument #2 ($nanoseconds) must be of type int, stdClass given\n\
         time_sleep_until(): Argument #1 ($timestamp) must be of type float, stdClass given\n"
    );
}

/// Verifies run-time names, first-class callables, `call_user_func_array()` with named entries,
/// a case-insensitive and a namespaced call, static and run-time spreads (a run-time list fills
/// both of `time_nanosleep()`'s parameters) and `eval()` reach the same routines. PHP 8.5.10
/// prints this output.
#[test]
fn test_core_time_sleep_callables_spreads_and_eval() {
    let out = compile_and_run(
        r##"<?php
namespace App;
set_error_handler(function (int $no, string $message): bool { echo $no, "|", $message, "\n"; return true; });
function pick(string $name): string { $names = ["strlen", $name]; return $names[random_int(1, 1)]; }
$until = pick("time_sleep_until");
$nano = pick("time_nanosleep");
var_dump($until("5"), $until(null), $nano("0", "1"));
try { $nano(pick("x"), 1); } catch (\TypeError $e) { echo $e->getMessage(), "\n"; }
try { $nano(0, 1000000000); } catch (\ValueError $e) { echo $e->getMessage(), "\n"; }
try { call_user_func("time_sleep_until", pick("x") === "x" ? [] : 1); } catch (\TypeError $e) { echo $e->getMessage(), "\n"; }
$first = time_nanosleep(...);
var_dump($first(nanoseconds: 5, seconds: 0), call_user_func_array("time_nanosleep", ["nanoseconds" => 1, "seconds" => 0]));
var_dump(TIME_SLEEP_UNTIL(1), \time_nanosleep(...[0, 2]), time_sleep_until(timestamp: 1));
$pair = [0, pick("x") === "x" ? 1 : 2];
$halves = ["0", pick("x") === "x" ? null : 1];
var_dump(time_nanosleep(...$pair), time_nanosleep(...$halves), time_sleep_until(...[$pair[1]]));
eval('var_dump(time_nanosleep(0, 3)); var_dump(time_sleep_until(2)); try { time_nanosleep(-1, 0); } catch (\ValueError $e) { echo $e->getMessage(), "\n"; }');
"##,
    );
    assert_eq!(
        out,
        r##"2|time_sleep_until(): Argument #1 ($timestamp) must be greater than or equal to the current time
8192|time_sleep_until(): Passing null to parameter #1 ($timestamp) of type float is deprecated
2|time_sleep_until(): Argument #1 ($timestamp) must be greater than or equal to the current time
bool(false)
bool(false)
bool(true)
time_nanosleep(): Argument #1 ($seconds) must be of type int, string given
Nanoseconds was not in the range 0 to 999 999 999 or seconds was negative
time_sleep_until(): Argument #1 ($timestamp) must be of type float, array given
bool(true)
bool(true)
2|time_sleep_until(): Argument #1 ($timestamp) must be greater than or equal to the current time
2|time_sleep_until(): Argument #1 ($timestamp) must be greater than or equal to the current time
bool(false)
bool(true)
bool(false)
8192|time_nanosleep(): Passing null to parameter #2 ($nanoseconds) of type int is deprecated
2|time_sleep_until(): Argument #1 ($timestamp) must be greater than or equal to the current time
bool(true)
bool(true)
bool(false)
bool(true)
2|time_sleep_until(): Argument #1 ($timestamp) must be greater than or equal to the current time
bool(false)
time_nanosleep(): Argument #1 ($seconds) must be greater than or equal to 0
"##
    );
}

/// Verifies an uncaught past-target warning and null deprecation name the call's file and line,
/// in PHP's wording, on the display surface the released binary prints.
#[test]
fn test_core_time_sleep_uncaught_diagnostics_name_the_call() {
    let output = compile_and_run_capture_raw(
        r##"<?php
time_sleep_until(1);
time_nanosleep(0, $argc > 5 ? 1 : null);
echo "end\n";
"##,
    );
    assert!(output.success, "{}", output.stderr);
    assert_eq!(
        without_paths(&output.stdout),
        "\nWarning: time_sleep_until(): Argument #1 ($timestamp) must be greater than or equal to the current time in %s on line 2\n\nDeprecated: time_nanosleep(): Passing null to parameter #2 ($nanoseconds) of type int is deprecated in %s on line 3\nend"
    );
}
