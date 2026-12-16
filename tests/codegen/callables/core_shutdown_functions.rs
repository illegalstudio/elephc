//! Purpose:
//! End-to-end tests for `register_shutdown_function()`.
//!
//! Called from:
//! - `cargo test --test codegen_tests_core test_core_shutdown_functions_`.
//!
//! Key details:
//! - Expected output was taken from PHP 8.6.0 (`php -n`). The uncaught-exception report is
//!   compared by its first line, because the fixture path comes from the test harness.
//! - php-src calls the queue after the script, `exit()` and uncaught exceptions, before
//!   destructors and the output-buffer flush; `exit()` inside a callback stops the rest.

use crate::support::*;

/// Verifies the order, the forwarded arguments, the registration-site scope, callbacks
/// registered while the queue runs, and destructors running after the queue, with a clean heap.
#[test]
fn test_core_shutdown_functions_run_in_order_with_their_arguments() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Logger {
    public function __construct(private string $name) {}
    public function flush(string $tag): void { echo "{$this->name} flush {$tag}\n"; }
    public function __destruct() { echo "destruct {$this->name}\n"; }
    private function secret(): void { echo "private method\n"; }
    public function registerSecret(): void { register_shutdown_function([$this, 'secret']); }
}
function first(int $n, string ...$rest): void {
    echo "first {$n} " . implode(",", $rest) . "\n";
    register_shutdown_function(function () { echo "registered during shutdown\n"; });
}
$logger = new Logger("main");
register_shutdown_function('first', 1, 'a', 'b');
register_shutdown_function([$logger, 'flush'], 'positional');
$logger->registerSecret();
$args = ['x', 'y'];
register_shutdown_function(fn(string ...$v) => print("spread " . implode("+", $v) . "\n"), ...$args);
register_shutdown_function('strtoupper', 'ignored return');
echo "end of script\n";
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "end of script\nfirst 1 a,b\nmain flush positional\nprivate method\nspread x+y\nregistered during shutdown\ndestruct main\n"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies that `exit()` inside a callback skips the remaining ones and keeps its status, and
/// that callback output still passes through an open output buffer.
#[test]
fn test_core_shutdown_functions_exit_in_a_callback_stops_the_queue() {
    let out = compile_and_run_capture_raw(
        r#"<?php
ob_start(fn($b) => strtoupper($b));
register_shutdown_function(function () { echo "one\n"; });
register_shutdown_function(function () { echo "two\n"; exit(3); });
register_shutdown_function(function () { echo "never\n"; });
echo "main\n";
"#,
    );
    assert_eq!(out.stdout, "MAIN\nONE\nTWO\n");
    assert_eq!(out.status.code(), Some(3), "{}", out.stderr);
}

/// Verifies that `exit()` runs the queue with its own status and skips `finally`, as in PHP.
#[test]
fn test_core_shutdown_functions_run_on_exit() {
    let out = compile_and_run_capture_raw(
        r#"<?php
register_shutdown_function(function () { echo "after exit\n"; });
try {
    exit(2);
} finally {
    echo "finally\n";
}
"#,
    );
    assert_eq!(out.stdout, "after exit\n");
    assert_eq!(out.status.code(), Some(2), "{}", out.stderr);
}

/// Verifies that an exception escaping a callback is reported as uncaught, ends the queue and
/// exits with status 255, and that a `try` around `exit()` does not catch it.
#[test]
fn test_core_shutdown_functions_uncaught_exception_ends_the_queue() {
    let out = compile_and_run_capture_raw(
        r#"<?php
register_shutdown_function(function () { echo "first\n"; throw new RuntimeException("boom"); });
register_shutdown_function(function () { echo "second\n"; });
try {
    echo "main\n";
    exit();
} catch (Throwable $e) {
    echo "caught\n";
}
"#,
    );
    assert!(
        out.stdout.starts_with("main\nfirst\n\nFatal error: Uncaught RuntimeException: boom in "),
        "{}",
        out.stdout
    );
    assert!(!out.stdout.contains("second") && !out.stdout.contains("\ncaught\n"), "{}", out.stdout);
    assert_eq!(out.status.code(), Some(255), "{}", out.stderr);
}

/// Verifies that the user exception handler receives an exception escaping a callback and the
/// remaining callbacks still run, with status 0.
#[test]
fn test_core_shutdown_functions_continue_after_the_exception_handler() {
    let out = compile_and_run_capture_raw(
        r#"<?php
set_exception_handler(function (Throwable $e) { echo "handler: ", $e->getMessage(), "\n"; });
register_shutdown_function(function () { echo "first\n"; throw new RuntimeException("boom"); });
register_shutdown_function(function () { echo "second\n"; });
echo "main\n";
"#,
    );
    assert_eq!(out.stdout, "main\nfirst\nhandler: boom\nsecond\n");
    assert_eq!(out.status.code(), Some(0), "{}", out.stderr);
}

/// Verifies that the queue runs after an uncaught exception in the script, after its report.
#[test]
fn test_core_shutdown_functions_run_after_an_uncaught_exception() {
    let out = compile_and_run_capture_raw(
        r#"<?php
register_shutdown_function(function () { echo "shutdown runs\n"; });
throw new LogicException("main boom");
"#,
    );
    assert!(
        out.stdout.starts_with("\nFatal error: Uncaught LogicException: main boom in "),
        "{}",
        out.stdout
    );
    assert!(out.stdout.ends_with("\nshutdown runs\n"), "{}", out.stdout);
    assert_eq!(out.status.code(), Some(255), "{}", out.stderr);
}

/// Verifies PHP's TypeError, with php-src's reason, for every shape of invalid callback, and the
/// error for a named argument after the callback that a string-keyed spread supplies; a
/// written-out one is a compile-time error, as for any builtin parameter it does not have.
#[test]
fn test_core_shutdown_functions_reject_invalid_callbacks_and_named_arguments() {
    let out = compile_and_run(
        r#"<?php
class Shut { public function run(): void {} }
function f(...$a) { echo count($a), "\n"; }
try {
    register_shutdown_function('no_such_function');
} catch (TypeError $e) {
    echo get_class($e), ": ", $e->getMessage(), "\n";
}
foreach (['Shut::nope', 'Nope::x', [1, 'x'], ['Shut', 2], [new Shut(), 'nope'], [1], ['a' => 1, 'b' => 2], 42, null] as $bad) {
    try {
        register_shutdown_function($bad);
    } catch (TypeError $e) {
        echo substr($e->getMessage(), 80), "\n";
    }
}
$named = ['k' => 1];
try {
    register_shutdown_function('f', ...$named);
} catch (Error $e) {
    echo get_class($e), ": ", $e->getMessage(), "\n";
}
register_shutdown_function(callback: 'f');
register_shutdown_function('f', ...[5 => 'a', 9 => 'b']);
echo "done\n";
"#,
    );
    assert_eq!(
        out,
        "TypeError: register_shutdown_function(): Argument #1 ($callback) must be a valid callback, function \"no_such_function\" not found or invalid function name\n\
class Shut does not have a method \"nope\"\n\
class \"Nope\" not found\n\
first array member is not a valid class name or object\n\
second array member is not a valid method\n\
class Shut does not have a method \"nope\"\n\
array callback must have exactly two members\n\
array callback has to contain indices 0 and 1\n\
no array or string given\n\
no array or string given\n\
ArgumentCountError: Internal function register_shutdown_function() does not accept named variadic arguments\n\
done\n0\n2\n"
    );
}
