//! Purpose:
//! End-to-end tests for the place, trace and nesting of exceptions that interpreted code creates.
//!
//! Called from:
//! - `cargo test --test codegen_tests_eval` through Rust's test harness.
//!
//! Key details:
//! - Every fragment depends on `$argc`, so the interpreter runs it instead of the compiler.
//! - Expected places follow PHP 8.5: the file is `<main>(<line of eval>) : eval()'d code`.

use super::eval_fragment_programs::*;
use crate::support::*;

/// Exceptions created by a fragment, by the engine for it, or by compiled code it calls, each name
/// the place that created them; so do `__FILE__`, `__LINE__` and a nested `eval()`.
#[test]
fn test_eval_exceptions_name_the_evaluated_line() {
    let out = evaluated(r##"function place(Throwable $e): void {
    echo $e->getMessage(), " @ ", str_replace(MAIN, "MAIN", $e->getFile()), ":", $e->getLine(), "\n";
}
function thrower() {
    throw new RuntimeException("function");
}
class Thrower {
    public function method() {
        throw new LogicException("method",
            7);
    }
    public static function create() { return new DomainException("static"); }
}
try { throw new Exception("top"); } catch (Exception $e) { place($e); }
try { thrower(); } catch (Exception $e) { place($e); }
try { (new Thrower)->method(); } catch (Exception $e) { place($e); echo $e->getCode(), "\n"; }
place(Thrower::create());
try {
    try {
        intdiv(1, 0);
    } catch (DivisionByZeroError $e) {
        throw new Exception("outer", 3, $e);
    }
} catch (Exception $e) {
    place($e);
    place($e->getPrevious());
}
class Custom extends Exception {
    public function __construct() { parent::__construct("custom"); }
}
place(new Custom);
try { missing(); } catch (Error $e) { place($e); }
try { new Missing; } catch (Error $e) { place($e); }
try { (new Thrower)->nothing(); } catch (Error $e) { place($e); }
try { compiled_thrower(); } catch (Exception $e) { place($e); }
echo str_replace(MAIN, "MAIN", __FILE__), ":", __LINE__, " ", __DIR__ === dirname(MAIN) ? "same" : "other", "\n";
eval('
place(new Exception("nested"));');
"##);
    assert_eq!(out, r##"top @ MAIN(51) : eval()'d code:14
function @ MAIN(51) : eval()'d code:5
method @ MAIN(51) : eval()'d code:9
7
static @ MAIN(51) : eval()'d code:12
outer @ MAIN(51) : eval()'d code:22
Division by zero @ MAIN(51) : eval()'d code:20
custom @ MAIN(51) : eval()'d code:31
Call to undefined function missing() @ MAIN(51) : eval()'d code:32
Class "Missing" not found @ MAIN(51) : eval()'d code:33
Call to undefined method Thrower::nothing() @ MAIN(51) : eval()'d code:34
compiled @ MAIN:7
MAIN(51) : eval()'d code:36 same
nested @ MAIN(51) : eval()'d code(37) : eval()'d code:2
"##);
}

/// The trace lists interpreted functions and methods with the line of each call.
#[test]
fn test_eval_exception_traces_name_interpreted_frames() {
    let out = evaluated(r##"function inner() {
    throw new Exception("deep");
}
class Caller {
    public function run() {
        inner();
    }
}
try {
    (new Caller)->run();
} catch (Exception $e) {
    echo str_replace(MAIN, "MAIN", $e->getTraceAsString()), "\n";
    echo gettype($e->getTrace()), "\n";
}
"##);
    assert_eq!(out, r##"#0 MAIN(27) : eval()'d code(6): inner()
#1 MAIN(27) : eval()'d code(10): Caller->run()
#2 MAIN(27): eval()
#3 {main}
array
"##);
}

/// An exception nobody catches ends the program with PHP's report of the evaluated place.
#[test]
fn test_eval_uncaught_exception_reports_the_evaluated_place() {
    let output = compile_and_run_capture_merged(r#"<?php
function compiled(): void {}
eval($argc > 0 ? '
function refuse(int $value) {}
echo "before\n";
refuse("text");
echo "after\n";
' : '');
"#);
    assert!(!output.success);
    let file = output.stdout.split_once("called in ").and_then(|(_, rest)| rest.split_once("(3) :")).expect(&output.stdout).0;
    let expected = format!("\
before

Fatal error: Uncaught TypeError: refuse(): Argument #1 ($value) must be of type int, string given, \
called in {file}(3) : eval()'d code on line 4 and defined in {file}(3) : eval()'d code:2
Stack trace:
#0 {file}(3) : eval()'d code(4): refuse('text')
#1 {file}(3): eval()
#2 {{main}}
  thrown in {file}(3) : eval()'d code on line 2
");
    assert_eq!(output.stdout.trim_start_matches("PHP "), expected);
}
