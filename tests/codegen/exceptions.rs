//! Purpose:
//! Integration or regression tests for end-to-end codegen coverage of exceptions, including exception try catch same function, builtin exception try catch, and builtin exception message api.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP fixtures compile to native binaries while malformed or fatal cases assert captured failures.

use crate::support::*;

/// Descendants preserve properties and custom constructor behavior inherited through user parents.
#[test]
fn test_throwable_grandchildren_preserve_inherited_storage_and_constructor() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class StoredException extends Exception { public int $marker = 42; }
class LeafStoredException extends StoredException {}
class ConstructedException extends Exception {
    public function __construct(string $message) { parent::__construct("custom:" . $message); }
}
class LeafConstructedException extends ConstructedException {}
$stored = new LeafStoredException("outer", 7, new Error("inner"));
echo $stored->marker, ":", $stored->getMessage(), ":", $stored->getPrevious()->getMessage(), "|";
$constructed = new LeafConstructedException("leaf");
echo $constructed->getMessage();
unset($stored, $constructed);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "42:outer:inner|custom:leaf", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Reinitializing a builtin constructor releases displaced owners while preserving a shared previous.
#[test]
fn test_throwable_constructor_reinitialization_preserves_compact_and_ordinary_owners() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class ReinitializedException extends Exception { public int $marker = 13; }
$previous = new Error("inner");
$compact = new Exception("old", 1, $previous);
$ordinary = new ReinitializedException("old", 1, $previous);
$compact->__construct("compact", 2, $compact->getPrevious());
$ordinary->__construct("ordinary", 3, $ordinary->getPrevious());
unset($previous);
echo $compact->getMessage(), ":", $compact->getCode(), ":", $compact->getPrevious()->getMessage(), "|";
echo $ordinary->getMessage(), ":", $ordinary->getCode(), ":", $ordinary->getPrevious()->getMessage(), ":", $ordinary->marker;
unset($compact, $ordinary);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "compact:2:inner|ordinary:3:inner:13", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies a Throwable owns a dynamically concatenated message after the source
/// temporary is released and unrelated catch-block strings reuse scratch storage.
#[test]
fn test_dynamic_exception_message_is_persisted() {
    let out = compile_and_run(
        r#"<?php
$suffix = "payload";
try {
    throw new Error("dynamic:" . $suffix);
} catch (Throwable $e) {
    echo get_class($e) . "|" . $e->getMessage();
}
"#,
    );
    assert_eq!(out, "Error|dynamic:payload");
}

/// Verifies PHP's internal Exception fields remain constructible through ReflectionProperty.
#[test]
fn test_exception_reflection_declares_internal_properties() {
    let out = compile_and_run(
        r#"<?php
$trace = new ReflectionProperty(Exception::class, 'trace');
$previous = new ReflectionProperty(Exception::class, 'previous');
$message = new ReflectionProperty(Exception::class, 'message');
echo $trace->getName(), '|', $previous->getName(), '|', $message->getName();
"#,
    );
    assert_eq!(out, "trace|previous|message");
}

/// Verifies a compact builtin Throwable still exposes an array through `getTrace()`.
#[test]
fn test_exception_get_trace_returns_array_after_internal_property_metadata() {
    let out = compile_and_run(
        r#"<?php
try {
    throw new Exception('trace probe');
} catch (Exception $exception) {
    echo gettype($exception->getTrace());
}
"#,
    );
    assert_eq!(out, "array");
}

/// Verifies exception try catch same function.
#[test]
fn test_exception_try_catch_same_function() {
    // Compiles a custom exception class, throws it, and catches it within the
    // same function scope. Verifies the catch branch executes and the exception
    // variable is in scope.
    let out = compile_and_run(
        "<?php class MyException extends Exception {} try { throw new MyException(); } catch (MyException $e) { echo 42; }",
    );
    assert_eq!(out, "42");
}

/// Verifies throwing a direct construction whose class is unavailable at AOT time preserves
/// PHP's runtime ordering: class lookup raises a catchable `Error` before the throw consumes it.
#[test]
fn test_throw_runtime_only_class_reports_class_not_found_error() {
    let out = compile_and_run(
        r#"<?php
function fail_at_runtime(): void {
    throw new RuntimeOnlyFailure();
}

try {
    fail_at_runtime();
} catch (Error $error) {
    echo get_class($error), ":", $error->getMessage();
}
"#,
    );
    assert_eq!(out, "Error:Class \"RuntimeOnlyFailure\" not found");
}

/// Verifies builtin exception try catch.
#[test]
fn test_builtin_exception_try_catch() {
    // Catches a builtin Exception with a catch clause that has no variable (PHP 8+).
    // Confirms the catch block executes without reading the exception.
    let out =
        compile_and_run("<?php try { throw new Exception(); } catch (Exception $e) { echo 11; }");
    assert_eq!(out, "11");
}

/// Verifies builtin error try catch.
#[test]
fn test_builtin_error_try_catch() {
    // Throws a builtin Error and catches it, verifying getMessage() returns the
    // string passed to the constructor.
    let out = compile_and_run(
        "<?php try { throw new Error(\"boom\"); } catch (Error $e) { echo $e->getMessage(); }",
    );
    assert_eq!(out, "boom");
}

/// Verifies Error and Exception are distinct hierarchies — an Error is NOT
/// caught by catch (Exception), confirming the separate catch ordering.
#[test]
fn test_builtin_error_is_not_caught_by_exception() {
    let out = compile_and_run(
        "<?php try { throw new Error(\"boom\"); } catch (Exception $e) { echo \"exception\"; } catch (Error $e) { echo \"error\"; }",
    );
    assert_eq!(out, "error");
}

/// Checks that the public `$message` property and getMessage() both return the
/// constructor argument, verifying the Exception property surface.
#[test]
fn test_builtin_exception_message_api() {
    let out = compile_and_run(
        "<?php class Boom extends Exception { public function raw(): string { return $this->message; } } \
         $e = new Boom(\"boom\"); echo $e->raw(); echo \":\"; echo $e->getMessage();",
    );
    // php: `message` is protected, so reading it from outside a subclass is a fatal error; a
    // subclass reads it through `$this->message`.
    assert_eq!(out, "boom:boom");
}

/// Verifies `getMessage()` returns a caller-owned string without consuming the
/// builtin Throwable payload used by later reads and `__toString()`.
#[test]
fn test_builtin_exception_get_message_does_not_consume_payload() {
    let out = compile_and_run(
        "<?php $e = new Exception(\"boom\"); echo $e->getMessage(); echo \":\"; echo $e->getMessage(); echo \":\"; echo $e->__toString();",
    );
    // `__toString()` is php's full rendering, which starts with the class and the message.
    assert!(
        out.starts_with("boom:boom:Exception: boom in ") && out.ends_with("\nStack trace:\n#0 {main}"),
        "unexpected getMessage/__toString output: {out:?}"
    );
}

/// Checks that Exception messages built from temporary string results survive the throw.
#[test]
fn test_builtin_exception_message_persists_concatenated_temporary() {
    let out = compile_and_run(
        r#"<?php
$name = "dynamic";
try {
    throw new Exception($name . " boom");
} catch (Exception $e) {
    echo $e->getMessage();
}
"#,
    );
    assert_eq!(out, "dynamic boom");
}

/// Verifies builtin throwable catches exception.
#[test]
fn test_builtin_throwable_catches_exception() {
    // Throwable (the root interface) catches a builtin Exception.
    let out =
        compile_and_run("<?php try { throw new Exception(); } catch (Throwable $e) { echo 12; }");
    assert_eq!(out, "12");
}

/// Verifies builtin throwable catches error.
#[test]
fn test_builtin_throwable_catches_error() {
    // Throwable (the root interface) catches a builtin Error.
    let out = compile_and_run("<?php try { throw new Error(); } catch (Throwable $e) { echo 13; }");
    assert_eq!(out, "13");
}

/// Verifies that getMessage() is called correctly on both Exception and Error
/// when caught via Throwable, confirming virtual dispatch to the right subclass.
#[test]
fn test_builtin_throwable_catch_dispatches_get_message() {
    let out = compile_and_run(
        "<?php try { throw new Exception(\"caught\"); } catch (Throwable $e) { echo $e->getMessage(); } try { throw new Error(\"core\"); } catch (Throwable $e) { echo \":\" . $e->getMessage(); }",
    );
    assert_eq!(out, "caught:core");
}

/// Verifies a caught exception keeps its concrete runtime class for class-name lookups.
#[test]
fn test_caught_exception_get_class_preserves_concrete_runtime_class() {
    let out = compile_and_run(
        r#"<?php
try {
    throw new RuntimeException("x");
} catch (Throwable $e) {
    echo get_class($e), ":", get_parent_class($e), ":", $e->getMessage();
}

try {
    throw new RuntimeException("y");
} catch (LogicException | RuntimeException $e) {
    echo ":", get_class($e), ":", $e->getMessage();
}
"#,
    );
    assert_eq!(out, "RuntimeException:Exception:x:RuntimeException:y");
}

/// Verifies the full Throwable API surface on a caught Exception: getMessage,
/// getCode, getFile, getLine, getTrace, getTraceAsString, getPrevious, and
/// __toString all return expected values.
///
/// `getFile()` is compared against `__FILE__` rather than to a literal: both resolve through the
/// same canonicalization, and the test's script lives in a temp directory whose name changes on
/// every run. `getLine()` is `1` because the whole probe is one line — and it is the line of the
/// `new`, which is what PHP records; the two coincide here only because they are the same line.
///
/// Oracle: `php -n` 8.5 — a top-level exception has no trace frame, `getTraceAsString()` is
/// `#0 {main}`, and `__toString()` is `Exception: caught in FILE:1`, `Stack trace:` and that
/// listing. elephc used to answer an empty listing and the bare message.
#[test]
fn test_builtin_throwable_catch_exposes_standard_api() {
    let out = compile_and_run(
        "<?php try { throw new Exception(\"caught\", 42); } catch (Throwable $e) { echo $e->getMessage(); echo \":\"; echo $e->getCode(); echo \":\"; echo $e->getFile() === __FILE__ ? \"file\" : \"BAD(\" . $e->getFile() . \")\"; echo \":\"; echo $e->getLine(); echo \":\"; echo count($e->getTrace()); echo \":\"; echo $e->getTraceAsString(); echo \":\"; echo $e->getPrevious() === null ? \"none\" : \"some\"; echo \":\"; echo $e->__toString(); }",
    );
    assert!(
        out.starts_with("caught:42:file:1:0:#0 {main}:none:Exception: caught in ")
            && out.ends_with("test.php:1\nStack trace:\n#0 {main}"),
        "unexpected Throwable API output: {out:?}"
    );
}

/// A user subclass that forwards to `parent::__construct`, and an `ErrorException` built with an
/// explicit file and line, report the same location through getFile/getLine as a builtin throwable.
/// Every Throwable keeps its creation line in the declared `line` slot, whatever its heap kind.
#[test]
fn test_user_subclass_and_error_exception_report_file_and_line() {
    let out = compile_and_run(
        "<?php\nclass MyEx extends RuntimeException {\n    public function __construct(string $m) { parent::__construct($m, 7); }\n}\n$a = new MyEx('x');\necho $a->getFile() === __FILE__ ? 'file' : 'BAD(' . $a->getFile() . ')', '|', $a->getLine(), '|', $a->getCode(), \"\\n\";\n$b = new ErrorException('err', 1, E_WARNING, 'some/file.php', 42);\necho $b->getFile(), '|', $b->getLine(), \"\\n\";\ntry { throw new MyEx('y'); } catch (MyEx $e) { echo $e->getLine(), \"\\n\"; }\n",
    );
    assert_eq!(out, "file|5|7\nsome/file.php|42\n9\n");
}

/// Tests a user-defined interface (AppThrowable) that extends Throwable and an
/// Exception implementing it (AppException). Verifies that catching as the
/// interface type correctly dispatches getMessage() and getCode().
#[test]
fn test_user_throwable_interface_extending_builtin_throwable_dispatches_methods() {
    let out = compile_and_run(
        r#"<?php
interface AppThrowable extends Throwable {}
class AppException extends Exception implements AppThrowable {}

try {
    throw new AppException("custom", 7);
} catch (Throwable $e) {
    echo $e->getMessage() . ":" . $e->getCode();
}

try {
    throw new AppException("iface", 9);
} catch (AppThrowable $e) {
    echo ":" . $e->getMessage() . ":" . $e->getCode();
}
"#,
    );
    assert_eq!(out, "custom:7:iface:9");
}

/// Verifies exception throw during concat resets concat cursor.
#[test]
fn test_exception_throw_during_concat_resets_concat_cursor() {
    // Throws an exception mid-concatenation operand. Verifies the left-hand side
    // of the concatenation is not leaked and the catch handler runs to completion.
    let out = compile_and_run(
        "<?php function boom() { throw new Exception(); } try { echo \"left-\" . boom(); } catch (Exception $e) { echo json_encode([\"ok\"]); }",
    );
    assert_eq!(out, "[\"ok\"]");
}

/// Verifies the error diagnostic for control restores runtime warnings after exception.
#[test]
fn test_error_control_restores_runtime_warnings_after_exception() {
    // Uses @ to suppress a warning in a function that throws, then after the try/catch
    // invokes a builtin that produces a warning. Verifies the @ suppression is
    // fully unwound and subsequent runtime warnings are emitted normally.
    let out = compile_and_run_capture(
        r#"<?php
function boom() {
    throw new Exception();
}

try {
    echo @boom();
} catch (Exception) {
    file_get_contents("missing.txt");
}
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "");
    assert!(
        out.stderr.contains("Warning: file_get_contents(missing.txt): Failed to open stream: No such file or directory"),
        "expected runtime warning after unwinding @ scope, got stderr={}",
        out.stderr
    );
}

/// Verifies PHP multi-catch (AException | BException) branches to the handler
/// for the thrown type, testing the union-type catch dispatch logic.
#[test]
fn test_exception_multi_catch_matches_each_type() {
    let out = compile_and_run(
        "<?php class AException extends Exception {} class BException extends Exception {} function boom($flag) { if ($flag) { throw new AException(); } throw new BException(); } try { boom(true); } catch (AException | BException $e) { echo 1; } try { boom(false); } catch (AException | BException $e) { echo 2; }",
    );
    assert_eq!(out, "12");
}

/// Verifies an unresolved catch type never matches and later known handlers still receive errors.
#[test]
fn test_exception_unresolved_catch_type_is_a_non_matching_arm() {
    let out = compile_and_run(
        r#"<?php
function describeThrowable(Throwable $e): string {
    return $e->getMessage();
}

try {
    echo "try:";
    throw new Exception("ok");
} catch (MissingRuntimeException $e) {
    echo describeThrowable($e);
    throw $e;
} catch (Exception $e) {
    echo $e->getMessage();
}
"#,
    );
    assert_eq!(out, "try:ok");
}

/// Verifies exception catch without variable.
#[test]
fn test_exception_catch_without_variable() {
    // Catches an exception without binding it to a variable (PHP 8+ short syntax).
    // The catch block should still execute.
    let out =
        compile_and_run("<?php try { throw new Exception(); } catch (Exception) { echo 21; }");
    assert_eq!(out, "21");
}

/// Verifies exception catch can read builtin message.
#[test]
fn test_exception_catch_can_read_builtin_message() {
    // Catches a builtin Exception and reads getMessage() to confirm the exception
    // object is fully functional inside the catch handler.
    let out = compile_and_run(
        "<?php try { throw new Exception(\"caught\"); } catch (Exception $e) { echo $e->getMessage(); }",
    );
    assert_eq!(out, "caught");
}

/// Tests throw as a right-hand side expression in ?? (null coalescing operator).
/// Verifies that when the left side is null, the exception is thrown and caught,
/// and when the left side is non-null, the exception is not thrown.
#[test]
fn test_throw_expression_in_null_coalesce() {
    let out = compile_and_run(
        "<?php $value = 42; echo $value ?? throw new Exception(); try { $missing = null; echo $missing ?? throw new Exception(); } catch (Exception) { echo 22; }",
    );
    assert_eq!(out, "4222");
}

/// Tests throw as the false branch of a ternary expression. The exception is
/// thrown and caught, confirming throw can appear in expression contexts.
#[test]
fn test_throw_expression_in_ternary() {
    let out = compile_and_run(
        "<?php try { echo false ? 1 : throw new Exception(); } catch (Exception) { echo 23; }",
    );
    assert_eq!(out, "23");
}

/// Verifies a terminating operand of logical negation does not emit a dead condition branch.
#[test]
fn test_throw_expression_under_not_in_if_condition() {
    let out = compile_and_run(
        r#"<?php
try {
    if (!(throw new Exception("stop"))) {
        echo "unreachable";
    }
} catch (Exception $error) {
    echo $error->getMessage();
}
"#,
    );
    assert_eq!(out, "stop");
}

/// Verifies a terminating assignment receiver inside `return` does not emit a stale result load.
///
/// The operand that terminates is a `throw` in the receiver call's argument: these three tests
/// used `newInstanceArgs()` on a run-time array, which lowered to a fatal until it became an
/// ordinary call. Any expression that ends the block exercises the same guard.
#[test]
fn test_terminating_returned_assignment_receiver_stops_lowering() {
    let out = compile_and_run(
        r#"<?php
class AssignedAfterTermination {
    public int $value = 0;
}

function receiver(mixed $unused): AssignedAfterTermination {
    return new AssignedAfterTermination();
}

function assign_after_termination(): int {
    return receiver(throw new Exception("receiver"))->value = 1;
}

try {
    assign_after_termination();
} catch (Exception $error) {
    echo $error->getMessage(), "\n";
}
"#,
    );
    assert_eq!(out, "receiver\n");
}

/// Verifies a terminating foreach source does not emit an iterator in the dead block.
#[test]
fn test_terminating_foreach_source_stops_lowering() {
    let out = compile_and_run(
        r#"<?php
function iterate_after_termination(): void {
    foreach ((throw new Exception("source")) as $value) {
        echo $value;
    }
}

try {
    iterate_after_termination();
} catch (Exception $error) {
    echo $error->getMessage(), "\n";
}
"#,
    );
    assert_eq!(out, "source\n");
}

/// Verifies a terminating property RHS does not emit the property store in the dead block.
#[test]
fn test_terminating_property_assignment_value_stops_lowering() {
    let out = compile_and_run(
        r#"<?php
class PropertyValueAfterTermination {
    public mixed $value = null;
}

function write_after_termination(): void {
    $target = new PropertyValueAfterTermination();
    $target->value = throw new Exception("value");
}

try {
    write_after_termination();
} catch (Exception $error) {
    echo $error->getMessage(), "\n";
}
"#,
    );
    assert_eq!(out, "value\n");
}

/// Throws a custom exception from a callee and catches it in the caller.
/// Verifies the unwind across function boundaries and that the catch runs.
#[test]
fn test_exception_try_catch_cross_function() {
    let out = compile_and_run(
        "<?php class MyException extends Exception {} function boom() { throw new MyException(); } try { boom(); } catch (MyException $e) { echo 7; }",
    );
    assert_eq!(out, "7");
}

/// Verifies protected returns and loop exits unlink their handler before a later outer throw.
///
/// A handler record lives in its owner's native frame. Returning, breaking, or continuing out of
/// a protected block must therefore restore the previous record; otherwise a subsequent throw
/// can longjmp into a frame that has already been reused.
#[test]
fn test_try_handler_unlinks_on_return_break_and_continue_exits() {
    let out = compile_and_run(
        r#"<?php
function leaveByReturn(): string {
    try {
        return 'return';
    } catch (RuntimeException $exception) {
        return 'wrong-return-catch';
    }
}

function leaveConditionalTry(bool $early): string {
    try {
        if ($early) {
            return 'if-return';
        }
        return 'else-return';
    } catch (RuntimeException $exception) {
        return 'wrong-conditional-catch';
    }
}

function leaveLoopTry(bool $run): string {
    try {
        while ($run) {
            return 'loop-return';
        }
        return 'after-loop';
    } catch (RuntimeException $exception) {
        return 'wrong-loop-catch';
    }
}

function leaveByBreak(): void {
    while (true) {
        try {
            break;
        } catch (RuntimeException $exception) {
            echo 'wrong-break-catch';
        }
    }
}

function leaveByContinue(): void {
    $iteration = 0;
    while ($iteration++ === 0) {
        try {
            continue;
        } catch (RuntimeException $exception) {
            echo 'wrong-continue-catch';
        }
    }
}

function breakInnerLoopInsideTry(): string {
    try {
        while (true) {
            break;
        }
        throw new RuntimeException('inside');
    } catch (RuntimeException $exception) {
        return 'inner-break-kept-handler:' . $exception->getMessage();
    }
}

echo leaveByReturn(), '|';
echo leaveConditionalTry(true), ':', leaveConditionalTry(false), '|';
echo leaveLoopTry(true), ':', leaveLoopTry(false), '|';
leaveByBreak();
leaveByContinue();
echo breakInnerLoopInsideTry(), '|';
try {
    throw new RuntimeException('outer');
} catch (RuntimeException $exception) {
    echo 'outer-catch:', $exception->getMessage();
}
"#,
    );
    assert_eq!(
        out,
        "return|if-return:else-return|loop-return:after-loop|inner-break-kept-handler:inside|outer-catch:outer"
    );
}

/// Verifies nested try-catch where the inner catch handles InnerException and
/// the outer catch only runs for other exception types. Tests correct dispatch
/// to the innermost matching catch.
#[test]
fn test_exception_nested_try_catch() {
    let out = compile_and_run(
        "<?php class InnerException extends Exception {} try { try { throw new InnerException(); } catch (InnerException $e) { echo 31; } } catch (Exception $e) { echo 99; }",
    );
    assert_eq!(out, "31");
}

/// Verifies exception throw in catch rethrows.
#[test]
fn test_exception_throw_in_catch_rethrows() {
    // Throws a second exception from within a catch block. The first exception is
    // handled (prints 32), then the second propagates to an outer catch (prints 33).
    let out = compile_and_run(
        "<?php class FirstException extends Exception {} class SecondException extends Exception {} try { try { throw new FirstException(); } catch (FirstException $e) { echo 32; throw new SecondException(); } } catch (SecondException $e) { echo 33; }",
    );
    assert_eq!(out, "3233");
}

/// Verifies exception throw in finally overrides prior exception.
#[test]
fn test_exception_throw_in_finally_overrides_prior_exception() {
    // Throws from a finally block after a prior exception is already unwinding.
    // Confirms the second exception replaces the first rather than nesting,
    // matching PHP behavior where only one exception propagates outward.
    let out = compile_and_run(
        "<?php class FirstException extends Exception {} class FinalException extends Exception {} try { try { throw new FirstException(); } finally { throw new FinalException(); } } catch (FinalException $e) { echo 34; }",
    );
    assert_eq!(out, "34");
}

/// Verifies exception uncaught reports fatal error.
#[test]
fn test_exception_uncaught_reports_fatal_error() {
    // Throws an exception with no enclosing try-catch. The diagnostic names the CLASS, and
    // carries no `": "` because the message is empty — reference PHP 8.5.6 prints exactly
    // `Fatal error: Uncaught Exception in <file>:<line>` here, and elephc emits everything up
    // to that suffix (there is no throw-site origin to report; see issue #660).
    let err = compile_and_run_expect_failure("<?php throw new Exception();");
    assert!(err.contains("Fatal error: Uncaught Exception"), "{err}");
}

/// Verifies exception with properties.
#[test]
fn test_exception_with_properties() {
    // Catches a user-defined exception subclass with a public property set in
    // the constructor. Verifies the property is accessible on the caught variable.
    let out = compile_and_run(
        "<?php class HttpException extends Exception { public $status; public function __construct() { $this->status = 404; } } try { throw new HttpException(); } catch (HttpException $e) { echo $e->status; }",
    );
    assert_eq!(out, "404");
}

/// Verifies that a try-catch nested inside a loop correctly catches exceptions
/// thrown from within that iteration, and that loop state is preserved across
/// iterations. The exception is thrown at $i==1 and caught, then the loop
/// continues to completion.
#[test]
fn test_exception_try_catch_inside_loop() {
    let out = compile_and_run(
        "<?php class LoopException extends Exception {} for ($i = 0; $i < 3; $i++) { try { if ($i == 1) { throw new LoopException(); } echo $i; } catch (LoopException $e) { echo 9; } }",
    );
    assert_eq!(out, "092");
}

/// Regression test: verifies that exiting the top-level script scope does not
/// leak owned local variables. Compiles an empty baseline and a script with a
/// local array, parses GC allocation/free counts from stderr, and asserts they
/// are balanced (allocs == frees). This guards against cleanup paths that drop
/// owned values without freeing them.
#[test]
fn test_gc_main_scope_cleanup_releases_owned_locals_on_exit() {
    let baseline = compile_and_run_with_gc_stats("<?php");
    let out = compile_and_run_with_gc_stats("<?php $items = [1, 2, 3];");
    assert!(
        baseline.success,
        "baseline program failed: {}",
        baseline.stderr
    );
    assert!(out.success, "program failed: {}", out.stderr);
    let (baseline_allocs, baseline_frees) = parse_gc_stats(&baseline.stderr);
    let (allocs, frees) = parse_gc_stats(&out.stderr);
    assert_eq!(
        allocs - baseline_allocs,
        frees - baseline_frees,
        "{}",
        out.stderr
    );
}

/// Verifies that finally blocks execute even when the try body exits via return,
/// break, or continue. Checks: return value is 5 but finally prints 1 first,
/// break exits a try inside a for and finally prints 3, and continue in a for
/// runs finally (prints 9) before the next iteration.
#[test]
fn test_exception_finally_runs_on_return_break_continue() {
    let out = compile_and_run(
        "<?php function f() { try { return 5; } finally { echo 1; } } echo f(); for ($i = 0; $i < 1; $i++) { try { echo 2; break; } finally { echo 3; } } for ($j = 0; $j < 2; $j++) { try { echo $j; continue; } finally { echo 9; } }",
    );
    assert_eq!(out, "15230919");
}

/// Verifies that finally blocks run before returns from both try and catch bodies.
/// Issue #301: catch-body returns must route through the same pending finally state as try-body returns.
#[test]
fn test_exception_finally_runs_on_try_and_catch_return() {
    let out = compile_and_run(
        r#"<?php
function from_try() {
    try {
        return "t";
    } catch (Exception $e) {
        return "x";
    } finally {
        echo "F";
    }
}

function from_catch() {
    try {
        throw new Exception();
    } catch (Exception $e) {
        return "c";
    } finally {
        echo "f";
    }
}

echo from_try();
echo from_catch();
"#,
    );
    assert_eq!(out, "Ftfc");
}

/// A break inside a finally block exits the while loop that encloses the try.
/// The finally block itself runs, then break transfers control out of the loop.
/// Verifies the loop is entered, the try body prints 1, and finally runs the
/// break that terminates the loop before echo 4 executes.
#[test]
fn test_exception_finally_allows_local_loop_break() {
    let out = compile_and_run(
        "<?php try { echo 1; } finally { while (1) { echo 2; break; } echo 3; } echo 4;",
    );
    assert_eq!(out, "1234");
}

/// Regression: a `try`/`catch` whose body calls a function that can throw, nested inside a
/// `foreach` loop, must compile and run. The catch handler is reachable only through an implicit
/// exception edge; without modelling that edge in the IR validator's predecessor graph the
/// handler looked unreachable, and the foreach back-edge then stripped the entry block out of the
/// loop header's dominators, so the iterator value (defined in the entry block) was rejected with
/// a spurious `UseNotDominated` error at compile time. Each iteration must observe whether its
/// element threw.
#[test]
fn test_try_catch_in_foreach_with_throwing_callee() {
    let out = compile_and_run(
        r#"<?php
function mayThrow($s) {
    if ($s === "bad") { throw new Exception("boom"); }
    return $s;
}
$log = "";
foreach (["ok", "bad", "ok"] as $item) {
    try { mayThrow($item); $log .= "0"; }
    catch (Exception $e) { $log .= "1"; }
}
echo $log;
"#,
    );
    assert_eq!(out, "010");
}

/// Regression companion: the same implicit-handler-edge fix must keep a `try`/`catch` that catches
/// a thrown exception inside a `while` loop working, with the catch body mutating a loop-carried
/// accumulator. Confirms the dominator fix is not specific to `foreach`'s iterator lowering.
#[test]
fn test_try_catch_in_while_loop_accumulates() {
    let out = compile_and_run(
        r#"<?php
function check($n) {
    if ($n % 2 === 0) { throw new Exception("even"); }
    return $n;
}
$out = "";
$i = 0;
while ($i < 4) {
    try { check($i); $out .= "o"; }
    catch (Exception $e) { $out .= "x"; }
    $i++;
}
echo $out;
"#,
    );
    assert_eq!(out, "xoxo");
}

/// Regression for a DCE tail-sinking blowup: many sequential `try`/`catch`
/// blocks (each with a may-throw method call in the try body and a
/// fall-through, empty catch body) in one function used to make the optimizer
/// clone the tail into every fall-through path, compounding exponentially
/// (2^n copies) so that ~8 such blocks overflowed the AArch64 conditional-
/// branch range and the assembler was killed (`fixup value out of range`).
/// After the fix the tail is kept as a sibling (lowered into a single shared
/// after-block), so the emitted code grows linearly. This compiles 16 of them
/// and checks the fall-through continuation runs exactly once, which would not
/// assemble before the fix.
#[test]
fn test_sequential_try_catch_does_not_blow_up_codegen() {
    let mut php = String::from("<?php class G { public function f($n) { echo $n; } } $g = new G(); ");
    let mut expected = String::new();
    for i in 1..=16 {
        php.push_str("try { $g->f(");
        php.push_str(&i.to_string());
        php.push_str("); } catch (Exception $e) {} ");
        expected.push_str(&i.to_string());
    }
    php.push_str("echo \"Z\";");
    expected.push('Z');
    let out = compile_and_run(&php);
    assert_eq!(out, expected);
}

/// Verifies that a private method call from an inaccessible scope raises a
/// catchable `Error` at runtime (issue #383). PHP prints `err`, not `no`.
#[test]
fn test_private_method_access_is_catchable_error() {
    let out = compile_and_run(
        "<?php class C { private function secret() {} } $c = new C(); try { $c->secret(); echo 'no'; } catch (Error $e) { echo 'err'; }",
    );
    assert_eq!(out, "err");
}

/// Verifies that a protected method call from an inaccessible scope raises a
/// catchable `Error` at runtime (issue #383).
#[test]
fn test_protected_method_access_is_catchable_error() {
    let out = compile_and_run(
        "<?php class C { protected function secret() {} } $c = new C(); try { $c->secret(); echo 'no'; } catch (Error $e) { echo 'err'; }",
    );
    assert_eq!(out, "err");
}

/// Verifies that a readonly property write outside the declaring constructor
/// raises a catchable `Error` at runtime (issue #383). PHP prints `err`.
#[test]
fn test_readonly_property_write_is_catchable_error() {
    let out = compile_and_run(
        "<?php class Box { public readonly int $x; public function __construct() { $this->x = 1; } } try { $b = new Box(); $b->x = 2; echo 'no'; } catch (Error $e) { echo 'err'; }",
    );
    assert_eq!(out, "err");
}

/// Verifies that a readonly class's implicitly-readonly property write outside
/// the constructor raises a catchable `Error` at runtime (issue #383).
#[test]
fn test_readonly_class_property_write_is_catchable_error() {
    let out = compile_and_run(
        "<?php readonly class User { public int $id; public function __construct($id) { $this->id = $id; } } try { $u = new User(1); $u->id = 2; echo 'no'; } catch (Error $e) { echo 'err'; }",
    );
    assert_eq!(out, "err");
}

/// Verifies that an uncaught private method call produces a fatal exit (issue #383).
#[test]
fn test_private_method_access_uncaught_is_fatal() {
    let output = compile_and_run_capture_php_stdout(
        "<?php class C { private function secret() {} } $c = new C(); $c->secret();",
    );
    assert!(!output.success, "expected a fatal exit");
    // Byte-identical to reference PHP 8.5.6 up to its ` in <file>:<line>` suffix.
    // STDOUT: PHP writes its uncaught report there, and elephc now matches — measured by capturing
    // the two streams into separate files, where stderr came back empty.
    assert!(
        output
            .stdout
            .contains("Fatal error: Uncaught Error: Call to private method C::secret() from global scope"),
        "expected a fatal diagnostic naming the class and message, got: {}",
        output.stdout
    );
}

/// Verifies that an uncaught readonly property write produces a fatal exit (issue #383).
#[test]
fn test_readonly_property_write_uncaught_is_fatal() {
    let output = compile_and_run_capture_php_stdout(
        "<?php class Box { public readonly int $x; public function __construct() { $this->x = 1; } } $b = new Box(); $b->x = 2;",
    );
    assert!(!output.success, "expected a fatal exit");
    // Byte-identical to reference PHP 8.5.6 up to its ` in <file>:<line>` suffix.
    // See above: the report is on stdout.
    assert!(
        output
            .stdout
            .contains("Fatal error: Uncaught Error: Cannot modify readonly property Box::$x"),
        "expected a fatal diagnostic naming the class and message, got: {}",
        output.stdout
    );
}

/// Verifies that `getMessage()` on a caught private-method `Error` returns the
/// PHP error message (issue #383).
#[test]
fn test_private_method_access_error_message() {
    let out = compile_and_run(
        "<?php class C { private function secret() {} } $c = new C(); try { $c->secret(); } catch (Error $e) { echo $e->getMessage(); }",
    );
    assert_eq!(out, "Call to private method C::secret() from global scope");
}

/// Regression: private-method access must evaluate the receiver expression
/// before raising the catchable `Error`, matching PHP's observable side effects.
#[test]
fn test_private_method_access_evaluates_receiver_before_error() {
    let out = compile_and_run(
        r#"<?php
class C { private function secret() {} }
function make_c() {
    echo "make|";
    return new C();
}
try { make_c()->secret(); echo "no"; } catch (Error $e) { echo "err"; }
"#,
    );
    assert_eq!(out, "make|err");
}

/// Verifies that `getMessage()` on a caught readonly-write `Error` returns the
/// PHP error message (issue #383).
#[test]
fn test_readonly_property_write_error_message() {
    let out = compile_and_run(
        "<?php class Box { public readonly int $x; public function __construct() { $this->x = 1; } } try { $b = new Box(); $b->x = 2; } catch (Error $e) { echo $e->getMessage(); }",
    );
    assert_eq!(out, "Cannot modify readonly property Box::$x");
}

/// Regression: readonly-property writes must evaluate the right-hand side
/// before raising the catchable `Error`, matching PHP's observable side effects.
#[test]
fn test_readonly_property_write_evaluates_rhs_before_error() {
    let out = compile_and_run(
        r#"<?php
class Box {
    public readonly int $x;
    public function __construct() { $this->x = 1; }
}
function side() {
    echo "side|";
    return 2;
}
$b = new Box();
try { $b->x = side(); echo "no"; } catch (Error $e) { echo "err|"; }
echo $b->x;
"#,
    );
    assert_eq!(out, "side|err|1");
}

/// Verifies that calling a protected method from outside the class hierarchy
/// raises a catchable `Error` at runtime (issue #383).
#[test]
fn test_protected_method_access_outside_class_is_catchable_error() {
    let out = compile_and_run(
        "<?php class Secret { protected function hidden() { return 7; } } $s = new Secret(); try { echo $s->hidden(); echo 'no'; } catch (Error $e) { echo 'err'; }",
    );
    assert_eq!(out, "err");
}

/// Verifies that calling a protected trait method from outside the class
/// hierarchy raises a catchable `Error` at runtime (issue #383).
#[test]
fn test_protected_trait_method_access_is_catchable_error() {
    let out = compile_and_run(
        r#"<?php
trait A { public function foo() { return 1; } }
class C { use A { A::foo as protected; } }
$c = new C();
try { echo $c->foo(); echo 'no'; } catch (Error $e) { echo 'err'; }
"#,
    );
    assert_eq!(out, "err");
}

/// An object-returning function whose `try` and every `catch` terminate must leave the dead
/// `try.after` join unreachable instead of synthesizing a typed fall-through return.
#[test]
fn test_object_return_dead_try_after_is_unreachable() {
    let out = compile_and_run(
        r#"<?php
final class Conn { public function __construct(public string $dsn) {} }
final class Factory {
    public function create(string $dsn): Conn {
        try { return new Conn($dsn); }
        catch (\Throwable $e) { throw new \RuntimeException('fail'); }
    }
}
echo (new Factory())->create('pg')->dsn;
"#,
    );
    assert_eq!(out, "pg");
}

/// An array-returning function with `finally` must also mark `try.after` unreachable when neither
/// the `try` nor any `catch` can fall through the finalizer into the join.
#[test]
fn test_array_return_dead_try_after_with_finally_is_unreachable() {
    let out = compile_and_run(
        r#"<?php
function values(): array {
    try { return [1, 2]; }
    catch (\Throwable $e) { throw new \RuntimeException('fail'); }
    finally { $cleanup = true; }
}
$values = values();
echo $values[0] . ',' . $values[1];
"#,
    );
    assert_eq!(out, "1,2");
}

/// The builtin exception constructors accept PHP's third `$previous` parameter (positional or
/// the `previous:` named argument), store it on the Throwable payload, and expose it through
/// `getPrevious()`. Byte-parity vs PHP 8.5 for message/code/`getPrevious()` round-trips.
#[test]
fn test_exception_constructor_accepts_previous() {
    let out = compile_and_run(
        "<?php function f(): string { try { try { throw new \\ValueError('inner'); } catch (\\ValueError $e) { throw new \\InvalidArgumentException('outer: ' . $e->getMessage(), $e->getCode(), previous: $e); } } catch (\\InvalidArgumentException $x) { $prev = $x->getPrevious(); return $x->getMessage() . '/' . $x->getCode() . '/' . ($prev === null ? 'none' : $prev->getMessage()); } } echo f();",
    );
    assert_eq!(out, "outer: inner/0/inner");
}

/// `getPrevious()` returns `?Throwable`; method calls on that nullable interface type must use
/// compact Throwable intrinsics (the interface vtable slots stay empty for builtins).
#[test]
fn test_nullable_throwable_get_message_via_previous() {
    let out = compile_and_run(
        "<?php function show(?Throwable $t): string { return $t === null ? 'null' : $t->getMessage(); } $inner = new ValueError('inner'); $outer = new Exception('outer', 0, $inner); echo show($outer->getPrevious());",
    );
    assert_eq!(out, "inner");
}

/// Compact and ordinary Throwable subclasses expose the same nullable chain and retain returned links.
#[test]
fn test_exception_previous_uses_concrete_payload_layout() {
    let out = compile_and_run(r#"<?php
class OrdinaryPreviousException extends Exception { public int $marker = 7; }
class OrdinaryPreviousError extends Error { public string $marker = "kept"; }
function readPrevious(Throwable $error): ?Throwable { return $error->getPrevious(); }
$inner = new Exception("inner");
$ordinary = new OrdinaryPreviousException("ordinary", 0, $inner);
$outer = new OrdinaryPreviousError("outer", 0, $ordinary);
echo readPrevious(new OrdinaryPreviousException()) === null ? "null|" : "bad|";
$saved = readPrevious($outer);
unset($outer, $ordinary, $inner);
if ($saved !== null) {
    echo get_class($saved), ":", $saved->getMessage(), ":", readPrevious($saved)->getMessage();
} else {
    echo "lost-previous";
}
"#);
    assert_eq!(out, "null|OrdinaryPreviousException:ordinary:inner");
}

/// Verifies exception edges preserve register-allocated values that remain live
/// into a catch block under enough pressure to require spills.
#[test]
fn test_exception_catch_preserves_live_values_after_register_allocation() {
    let out = compile_and_run(
        r#"<?php
function throw_under_pressure(int $value): int {
    if ($value > 0) { throw new Exception("expected"); }
    return $value;
}
function preserve_live_values(int $seed): int {
    $v01 = $seed + 1;  $v02 = $seed + 2;
    $v03 = $seed + 3;  $v04 = $seed + 4;
    $v05 = $seed + 5;  $v06 = $seed + 6;
    $v07 = $seed + 7;  $v08 = $seed + 8;
    $v09 = $seed + 9;  $v10 = $seed + 10;
    $v11 = $seed + 11; $v12 = $seed + 12;
    $v13 = $seed + 13; $v14 = $seed + 14;
    $v15 = $seed + 15; $v16 = $seed + 16;
    $v17 = $seed + 17; $v18 = $seed + 18;
    $v19 = $seed + 19; $v20 = $seed + 20;
    $caught = 0;
    try { throw_under_pressure($seed); }
    catch (Exception $error) { $caught = 1; }
    return $v01 + $v02 + $v03 + $v04 + $v05 + $v06 + $v07 + $v08 + $v09 + $v10
        + $v11 + $v12 + $v13 + $v14 + $v15 + $v16 + $v17 + $v18 + $v19 + $v20
        + $caught;
}
echo preserve_live_values($argc);
"#,
    );
    assert_eq!(out, "231");
}

// --- PHP 8 arithmetic errors (`DivisionByZeroError` / `ArithmeticError`) ---

/// Verifies `%` by zero throws a catchable `DivisionByZeroError` with php-src's wording.
///
/// elephc used to return `0`, so no `catch` clause could ever observe the error. The divisor
/// comes from `$argc - 1` so the constant folders cannot evaluate it at compile time.
#[test]
fn test_modulo_by_zero_throws_division_by_zero_error() {
    let out = compile_and_run(
        r#"<?php
$z = $argc - 1;
try { echo 1 % $z; } catch (DivisionByZeroError $e) { echo get_class($e), ':', $e->getMessage(); }
echo '|';
$a = 7;
try { $a %= $z; } catch (DivisionByZeroError $e) { echo 'compound:', $e->getMessage(); }
"#,
    );
    assert_eq!(
        out,
        "DivisionByZeroError:Modulo by zero|compound:Modulo by zero"
    );
}

/// Verifies `/` by zero throws a catchable `DivisionByZeroError` for int and float operands.
///
/// PHP throws for `1/0`, `1.0/0`, `1/0.0`, `0/0`, and `-1.0/0.0` alike — the IEEE `INF`/`NaN`
/// result is only reachable through `fdiv()`. elephc used to hand back `INF`.
#[test]
fn test_division_by_zero_throws_for_int_and_float_operands() {
    let out = compile_and_run(
        r#"<?php
$z = $argc - 1;
$zf = 0.0 * $argc;
try { echo 1 / $z; } catch (DivisionByZeroError $e) { echo 'i:', $e->getMessage(); }
echo '|';
try { echo 1.0 / $zf; } catch (DivisionByZeroError $e) { echo 'f:', $e->getMessage(); }
echo '|';
try { echo 1 / $zf; } catch (DivisionByZeroError $e) { echo 'if:', $e->getMessage(); }
echo '|';
try { echo $zf / $zf; } catch (DivisionByZeroError $e) { echo 'ff:', $e->getMessage(); }
echo '|';
try { echo -1.0 / $zf; } catch (DivisionByZeroError $e) { echo 'nf:', $e->getMessage(); }
echo '|';
$b = 7;
try { $b /= $z; } catch (DivisionByZeroError $e) { echo 'compound:', $e->getMessage(); }
"#,
    );
    assert_eq!(
        out,
        "i:Division by zero|f:Division by zero|if:Division by zero|\
         ff:Division by zero|nf:Division by zero|compound:Division by zero"
    );
}

/// Verifies the arithmetic `DivisionByZeroError` is a real `ArithmeticError`/`Throwable`.
#[test]
fn test_division_by_zero_error_matches_parent_handlers() {
    let out = compile_and_run(
        r#"<?php
$z = $argc - 1;
try { echo 1 % $z; } catch (ArithmeticError $e) { echo 'arithmetic'; }
echo '|';
try { echo 1 / $z; } catch (Error $e) { echo 'error'; }
echo '|';
try { echo 1 % $z; } catch (Throwable $e) { echo get_class($e); }
echo '|';
try { echo intdiv(1, $z); } catch (DivisionByZeroError $e) { echo 'intdiv:', $e->getMessage(); }
"#,
    );
    assert_eq!(
        out,
        "arithmetic|error|DivisionByZeroError|intdiv:Division by zero"
    );
}

/// Verifies a negative shift count throws a catchable `ArithmeticError` for `<<` and `>>`.
///
/// The hardware shift masks the count, so `1 << -1` used to evaluate to `PHP_INT_MIN`.
#[test]
fn test_negative_shift_count_throws_arithmetic_error() {
    let out = compile_and_run(
        r#"<?php
$neg = -1 * $argc;
try { echo (1 * $argc) << $neg; } catch (ArithmeticError $e) { echo get_class($e), ':', $e->getMessage(); }
echo '|';
try { echo (1 * $argc) >> $neg; } catch (ArithmeticError $e) { echo 'shr:', $e->getMessage(); }
echo '|';
$c = 5;
try { $c <<= $neg; } catch (ArithmeticError $e) { echo 'compound:', $e->getMessage(); }
echo '|';
try { echo (1 * $argc) << $neg; } catch (Throwable $e) { echo get_class($e); }
"#,
    );
    assert_eq!(
        out,
        "ArithmeticError:Bit shift by negative number|\
         shr:Bit shift by negative number|\
         compound:Bit shift by negative number|ArithmeticError"
    );
}

/// Verifies non-zero divisors and non-negative shift counts keep working after the guards.
#[test]
fn test_arithmetic_guards_do_not_disturb_normal_operands() {
    let out = compile_and_run(
        r#"<?php
$n = $argc;
echo 7 % 3, '|', (7 * $n) % (3 * $n), '|', 8 / 2, '|', (7.5 * $n) / (2.5 * $n);
echo '|', intdiv(7, 2), '|', fdiv(1, 0), '|', (1 * $n) << (3 * $n), '|', (-8 * $n) >> (1 * $n);
"#,
    );
    assert_eq!(out, "1|1|4|3|3|INF|8|-4");
}

/// Verifies a Throwable subclass with additional instance storage keeps the general object layout
/// while its inherited builtin constructor initializes the canonical message, code, and previous
/// slots consumed by the Throwable intrinsics.
#[test]
fn test_inherited_builtin_exception_constructor_with_own_property() {
    let out = compile_and_run(
        r#"<?php
class DetailedException extends RuntimeException {
    public string $path = "unset";
}
$previous = new Exception("cause");
$error = new DetailedException("boom", 17, $previous);
$error->path = "config";
echo $error->getMessage(), ":", $error->getCode(), ":", $error->path, ":", $error->getPrevious()->getMessage();
"#,
    );
    assert_eq!(out, "boom:17:config:cause");
}

/// Verifies an otherwise-empty Throwable subclass with a user-defined parent constructor and
/// storage reaches the general object backend instead of the compact builtin Throwable path.
#[test]
fn test_throwable_child_inherits_user_constructor_and_property_layout() {
    let out = compile_and_run(
        r#"<?php
class ContextError extends Error {
    public array $context;

    public function __construct(
        string $message,
        array $context,
        int $code = 0,
        ?Throwable $previous = null,
    ) {
        parent::__construct($message, $code, $previous);
        $this->context = $context;
    }
}

class ChildContextError extends ContextError {}

$error = new ChildContextError("boom", ["source" => "child"]);
echo $error->getMessage(), ":", $error->context["source"];
"#,
    );
    assert_eq!(out, "boom:child");
}

/// Verifies gradual `mixed` throws transfer valid Throwables and raise PHP's dynamic Errors for
/// scalar or non-Throwable object payloads.
#[test]
fn test_throw_mixed_runtime_validation() {
    let out = compile_and_run(
        r#"<?php
function throw_mixed(mixed $value): void { throw $value; }

try {
    throw_mixed(new RuntimeException("ok"));
} catch (Throwable $error) {
    echo $error->getMessage();
}

try {
    throw_mixed(42);
} catch (Error $error) {
    echo ":", $error->getMessage();
}

class NotThrowable {}
try {
    throw_mixed(new NotThrowable());
} catch (Error $error) {
    echo ":", $error->getMessage();
}
"#,
    );
    assert_eq!(
        out,
        "ok:Can only throw objects:Cannot throw objects that do not implement Throwable"
    );
}

/// Verifies builtin throwable construction applies ordinary weak string coercion to gradual messages.
#[test]
fn test_builtin_throwable_coerces_mixed_message() {
    let out = compile_and_run(
        r#"<?php
function fail_with(mixed $message): void {
    throw new RuntimeException($message);
}
try {
    fail_with(42);
} catch (RuntimeException $error) {
    echo $error->getMessage();
}
"#,
    );
    assert_eq!(out, "42");
}

/// The caught exception shadows whatever its name held before the `try`.
///
/// A catch binds its variable from the handler's first statement. The constant
/// environment the handler is walked in is derived from the try body's writes,
/// so a body that never touches that name left the incoming value standing — and
/// the handler then read the Throwable as that value. Substituting a string for
/// an exception does not even reach a wrong answer: it stops the compile at
/// `method call receiver for PHP type Str`.
///
/// The exit-path simulation had always removed the binding. Two walks over the
/// same block that disagree about what is live in it can only be right in one.
#[test]
fn test_a_catch_binding_shadows_the_name_it_reuses() {
    let out = compile_and_run(
        r#"<?php
function shadowed(): string {
    $e = 'stale';
    try { throw new RuntimeException('fresh'); }
    catch (RuntimeException $e) { return $e->getMessage(); }
}
function untouched(): string {
    $keep = 'kept';
    try { throw new RuntimeException('x'); }
    catch (RuntimeException $e) { return $keep; }
}
echo shadowed(), '|', untouched();
"#,
    );
    // The second half is the other direction: a name the try body cannot write
    // and the catch does not bind still folds, so the fix stays a rule about the
    // BINDING rather than a blanket clear of the handler's environment.
    assert_eq!(out, "fresh|kept");
}

/// A value written inside a `try` survives into the `catch`.
///
/// It did not. Every write the try body made was discarded the moment the
/// exception was caught, and the catch — and everything after the statement —
/// read what the variable held BEFORE the `try`. Silently: no diagnostic, no
/// crash, just an answer PHP disagrees with, in one of the most ordinary shapes
/// there is (accumulate in a try, adjust in the catch).
///
/// Two independent causes, both about a catch being entered from the MIDDLE of
/// the try body: the AST constant propagation walked the catch in the
/// environment from before the `try`, and the exit environment merged that same
/// stale path out past the whole statement.
#[test]
fn test_a_write_inside_a_try_survives_the_catch() {
    let out = compile_and_run(
        r#"<?php
function accumulate(): int {
    $t = 0;
    try {
        $t += 5;
        throw new RuntimeException('x');
    } catch (RuntimeException $e) {
        $t += 7;
    }
    return $t;
}
function read_in_catch(): int {
    $t = 0;
    try { $t = 5; throw new RuntimeException('x'); }
    catch (RuntimeException $e) { return $t; }
    return -1;
}
function read_after(): string {
    $s = 'a';
    try { $s = 'bb'; throw new RuntimeException('x'); }
    catch (RuntimeException $e) { }
    return $s;
}
echo accumulate(), '|', read_in_catch(), '|', read_after();
"#,
    );
    assert_eq!(out, "12|5|bb");
}

/// A store made before a throwing CALL is not dead because a later store
/// overwrites it.
///
/// Dead-store elimination walks a CFG built from terminators, and a `may_throw`
/// instruction is not one — so the block that throws out of the middle of a
/// `try` looked like it reached only the block its `br` named, and `$t = 9`
/// looked like it overwrote `$t = 5` on the only path there was. Both earlier
/// stores were neutralized to `nop`, and the catch fell through to a load of a
/// slot nothing had written: the function returned a different value on every
/// run, being whatever the frame's stack happened to hold.
///
/// The string case is here because it was RIGHT while the int case was wrong —
/// refcounted locals are zero-initialized and scalars are not, so the same
/// defect surfaced as a stale value in one and as an address in the other.
#[test]
fn test_a_store_before_a_throwing_call_is_not_dead() {
    let out = compile_and_run(
        r#"<?php
function boom(): void { throw new RuntimeException('x'); }
function overwritten_after_the_call(): int {
    $t = 0;
    try { $t = 5; boom(); $t = 9; }
    catch (RuntimeException $e) { }
    return $t;
}
function overwritten_after_a_literal_throw(): int {
    $t = 0;
    try { $t = 5; $z = 1; throw new RuntimeException('x'); $t = 9; }
    catch (RuntimeException $e) { }
    return $t;
}
function strings_too(): string {
    $t = 'before';
    try { $t = 'inside'; boom(); $t = 'after'; }
    catch (RuntimeException $e) { }
    return $t;
}
echo overwritten_after_the_call(), '|', overwritten_after_a_literal_throw(), '|', strings_too();
"#,
    );
    assert_eq!(out, "5|5|inside");
}

/// The try body's stores stay dead when nothing in it can throw.
///
/// The guard that keeps the two above correct must not become "never eliminate a
/// store in a function with a `try`". A block that cannot reach a handler still
/// gets the ordinary treatment, which is what says the fix is a rule about
/// exception edges rather than a switch that turns the pass off.
#[test]
fn test_a_try_that_cannot_throw_still_allows_dead_stores() {
    let out = compile_and_run(
        r#"<?php
function boom(): void { throw new RuntimeException('x'); }
function overwritten(): int {
    $t = 0;
    $t = 5;
    $t = 9;
    try { boom(); }
    catch (RuntimeException $e) { }
    return $t;
}
echo overwritten();
"#,
    );
    assert_eq!(out, "9");
}

/// A module that throws and catches but never reads a trace used to emit print-only frame
/// readers while `new` still asked every reader to materialize its frame (print index -1), so
/// each caught exception wrote `#-1 file(line): fn(args)` lines to stdout. php prints nothing.
#[test]
fn test_a_caught_exception_writes_nothing_to_stdout_when_no_trace_is_read() {
    let out = compile_and_run(
        r#"<?php
function inner(string $h, string $n, int $o = 0): int { throw new RuntimeException('x'); }
function outer(string $h): int { return inner($h, 'c'); }
try { outer('abc'); } catch (RuntimeException $e) { echo "caught"; }
"#,
    );
    assert_eq!(out, "caught");
}

/// A function bound under `if (!function_exists(...))` is compiled under an internal variant
/// symbol; its trace frame must show the public name, and (like php) omit a defaulted argument
/// the caller did not pass. The expected text is what `php -n` printed for this program.
#[test]
fn test_a_conditionally_declared_function_shows_its_public_name_in_a_trace() {
    let out = compile_and_run(
        r#"<?php
if (!function_exists('gpos')) {
    function gpos(string $h, string $n, int $o = 0): string {
        throw new RuntimeException('x');
    }
}
function plain(string $h, string $n, int $o = 0): string { return gpos($h, $n); }
try { plain('abc', 'c'); } catch (RuntimeException $e) {
    echo str_replace(__FILE__, 'F', $e->getTraceAsString()), "\n";
}
"#,
    );
    assert_eq!(
        out,
        "#0 F(7): gpos('abc', 'c')\n#1 F(8): plain('abc', 'c')\n#2 {main}\n"
    );
}

/// A `continue`/`break` that stays inside a `try` must not run its `finally`, and every exit
/// that does leave it must. Each jump used to inline the innermost finalizer whatever loop it
/// targeted, then drop the frame for the rest of the protected body: Symfony's
/// `InlineServiceDefinitionsPass` nulled its graph on the first skipped definition, and a later
/// `break` out of a `try` skipped the finalizer entirely.
#[test]
fn test_loop_jumps_run_finally_only_when_they_leave_the_try() {
    let out = compile_and_run(
        r#"<?php
final class P {
    private ?string $graph = null;
    public function inside(): void {
        try {
            $this->graph = 'g';
            foreach (['a' => 1, 'b' => 2, 'c' => 3] as $id => $v) {
                if ($v === 1) { continue; }
                if ($v === 3) { break; }
                echo $id, ':', $this->graph ?? 'null', "\n";
            }
        } finally {
            $this->graph = null;
            echo "fin\n";
        }
    }
    public function outside(): void {
        foreach ([1, 2, 3] as $v) {
            try {
                if ($v === 1) { continue; }
                if ($v === 3) { break; }
                echo "o$v\n";
            } finally {
                echo "f$v\n";
            }
        }
    }
}
$p = new P();
$p->inside();
$p->outside();
"#,
    );
    assert_eq!(out, "b:g\nfin\nf1\no2\nf2\nf3\n");
}

/// Exception's seven accessors are final, while its constructor and string conversion stay overridable.
#[test]
fn test_exception_method_finality_matches_php() {
    let out = compile_and_run(r#"<?php
echo (new ReflectionMethod(Exception::class, 'getMessage'))->isFinal() ? '1|' : '0|';
echo (new ReflectionMethod(Exception::class, 'getCode'))->isFinal() ? '1|' : '0|';
echo (new ReflectionMethod(Exception::class, 'getFile'))->isFinal() ? '1|' : '0|';
echo (new ReflectionMethod(Exception::class, 'getLine'))->isFinal() ? '1|' : '0|';
echo (new ReflectionMethod(Exception::class, 'getTrace'))->isFinal() ? '1|' : '0|';
echo (new ReflectionMethod(Exception::class, 'getTraceAsString'))->isFinal() ? '1|' : '0|';
echo (new ReflectionMethod(Exception::class, 'getPrevious'))->isFinal() ? '1|' : '0|';
echo (new ReflectionMethod(Exception::class, '__toString'))->isFinal() ? '1|' : '0|';
echo (new ReflectionMethod(Exception::class, '__construct'))->isFinal() ? '1|' : '0|';
"#);
    assert_eq!(out, "1|1|1|1|1|1|1|0|0|");
}

/// Finality and declaring class survive inheritance, including PDOException's getCode override.
#[test]
fn test_inherited_exception_reflection_keeps_finality_and_declaring_class() {
    let out = compile_and_run(r#"<?php
$runtime = new ReflectionMethod(RuntimeException::class, 'getMessage');
$code = new ReflectionMethod(PDOException::class, 'getCode');
$previous = new ReflectionMethod(PDOException::class, 'getPrevious');
foreach ([$runtime, $code, $previous] as $method) {
    echo $method->isFinal() ? 'final:' : 'open:';
    echo $method->getDeclaringClass()->getName(), '|';
}
"#);
    assert_eq!(out, "final:Exception|final:Exception|final:Exception|");
}

/// Eval reflection reports the same declaring class as AOT for PDOException's inherited final
/// `getCode()`: the prelude's SQLSTATE body does not make `PDOException` its declarer (#1440).
#[test]
fn test_eval_reflection_keeps_pdo_exception_get_code_declaring_class() {
    let out = compile_and_run(r#"<?php
$aot = new ReflectionMethod(PDOException::class, 'getCode');
echo "aot:", $aot->getDeclaringClass()->getName(), "|";
eval('$code = new ReflectionMethod("PDOException", "getCode");
echo "eval:", $code->getDeclaringClass()->getName(), ":", $code->isFinal() ? "final" : "open", "|";
$previous = new ReflectionMethod("PDOException", "getPrevious");
echo "previous:", $previous->getDeclaringClass()->getName(), "|";');
"#);
    assert_eq!(out, "aot:Exception|eval:Exception:final|previous:Exception|");
}

/// Every exit that leaves a `try`/`catch` without `finally` pops its handler; none that stays does.
///
/// A `break`, `continue` or `return` out of such a `try` left its handler active, so a later
/// throw landed in the abandoned `catch` and execution resumed after it. The PR #968 review's
/// include reproducer printed `AFTER WRONG-INNER:outside AFTER OUTER:outside` for reference's
/// `AFTER OUTER:outside`, and a `return` carried the stale handler into the CALLER.
///
/// Two details keep this test able to fail, and both were found by it passing with the fix
/// removed. The condition is a call INSIDE each `try`: with a precomputed flag the body cannot
/// throw, the optimizer drops the `try` and its handler, and there is nothing left to leak. And
/// each throw happens in the function that holds the stale handler, not in a caller the frame
/// already returned to. With the fix removed, nine of these twelve lines print `WRONG-…`.
///
/// Every line was MEASURED on reference PHP 8.5.10. A loop opened INSIDE the `try` pins the
/// other direction: its `break` stays in the `try`, so the handler must still catch.
#[test]
fn test_every_exit_leaving_a_bare_try_pops_its_handler() {
    let out = compile_and_run(
        r#"<?php
// Each shape throws in the SAME function as the try the exit left, after the exit.
// The condition is a call INSIDE each try, so the try body can throw and keeps its handler.
function go(): bool { return getenv("ELEPHC_UNSET_PROBE") === false; }

try {
    foreach ([1, 2] as $x) {
        try { if (go()) { break; } } catch (Exception $e) { echo "WRONG-break\n"; }
    }
    throw new Exception("break");
} catch (Exception $e) { echo "OUTER:", $e->getMessage(), "\n"; }

try {
    foreach ([1, 2] as $x) {
        try { if (go()) { continue; } } catch (Exception $e) { echo "WRONG-continue\n"; }
    }
    throw new Exception("continue");
} catch (Exception $e) { echo "OUTER:", $e->getMessage(), "\n"; }

try {
    foreach ([1] as $o) {
        foreach ([1] as $i) {
            try { if (go()) { break 2; } } catch (Exception $e) { echo "WRONG-break2\n"; }
        }
    }
    throw new Exception("break2");
} catch (Exception $e) { echo "OUTER:", $e->getMessage(), "\n"; }

try {
    while (true) {
        try {
            try { if (go()) { break; } } catch (RuntimeException $e) { echo "WRONG-inner\n"; }
        } catch (Exception $e) { echo "WRONG-outer\n"; }
        break;
    }
    throw new Exception("nested");
} catch (Exception $e) { echo "OUTER:", $e->getMessage(), "\n"; }

try {
    switch (1) {
        case 1:
            try { if (go()) { break; } } catch (Exception $e) { echo "WRONG-switch\n"; }
    }
    throw new Exception("switch");
} catch (Exception $e) { echo "OUTER:", $e->getMessage(), "\n"; }

try {
    foreach ([1] as $x) {
        try {
            try { if (go()) { break; } } catch (Exception $e) { echo "WRONG-in-finally\n"; }
        } finally { echo "F "; }
    }
    throw new Exception("in-finally");
} catch (Exception $e) { echo "OUTER:", $e->getMessage(), "\n"; }

try {
    foreach ([1] as $x) {
        try {
            try { throw new Exception("x"); } catch (Exception $e) { if (go()) { break; } }
        } catch (Exception $e) { echo "WRONG-from-catch\n"; }
    }
    throw new Exception("from-catch");
} catch (Exception $e) { echo "OUTER:", $e->getMessage(), "\n"; }

function returns_out_of_try(): int {
    try { if (go()) { return 1; } } catch (Exception $e) { echo "WRONG-return\n"; }
    return 0;
}
try {
    returns_out_of_try();
    throw new Exception("return");
} catch (Exception $e) { echo "OUTER:", $e->getMessage(), "\n"; }

function returns_then_throws(): void {
    foreach ([1] as $x) {
        try { if (go()) { break; } } catch (Exception $e) { echo "WRONG-fn\n"; }
    }
    throw new Exception("fn");
}
try {
    returns_then_throws();
} catch (Exception $e) { echo "OUTER:", $e->getMessage(), "\n"; }

try {
    foreach ([1, 2] as $x) { if (go()) { break; } }
    throw new Exception("inside");
} catch (Exception $e) { echo "inner-loop CAUGHT:", $e->getMessage(), "\n"; }

$n = 0;
foreach ([1, 2, 3] as $x) {
    try {
        foreach ([1] as $y) {
            try { if (go()) { break; } } catch (Exception $e) { echo "WRONG-iter\n"; }
        }
        if ($x === 2) { throw new Exception("iter$x"); }
    } catch (Exception $e) {
        echo "iter CAUGHT:", $e->getMessage(), "\n";
    }
    $n++;
}
echo "n=$n\n";
"#,
    );
    assert_eq!(
        out,
        "OUTER:break\n\
         OUTER:continue\n\
         OUTER:break2\n\
         OUTER:nested\n\
         OUTER:switch\n\
         F OUTER:in-finally\n\
         OUTER:from-catch\n\
         OUTER:return\n\
         OUTER:fn\n\
         inner-loop CAUGHT:inside\n\
         iter CAUGHT:iter2\n\
         n=3\n"
    );
}

/// A subclass writing `$this->message` from a value of another type keeps `getMessage()` working.
///
/// The builtin Throwable payload holds `message` as a raw string. One subclass assigning an
/// untyped value (Twig's `Error::updateRepr()` copies its untyped `rawMessage`) widened the
/// untyped slot to `mixed` for the whole hierarchy: writes were boxed while the native
/// constructor and `getMessage()` kept the raw shape, so every subclass reported "" -- Twig's
/// "Unable to find template" reached the log as an empty LoaderError.
#[test]
fn test_subclass_message_writes_keep_the_builtin_message_slot() {
    let out = compile_and_run(
        r#"<?php
class A extends Exception {
    public function __construct(string $m) { parent::__construct(''); $this->message = $m; }
}
class B extends Exception {
    public function __construct(string $m) { parent::__construct(''); $this->set($m); }
    private function set(string $m): void { $this->message = $m; }
}
class C extends Exception {
    public function __construct(string $m) { $this->message = $m; }
}
class D extends Exception {
    private $raw;
    public function __construct(string $m) { parent::__construct(''); $this->raw = $m; $this->message = $this->raw; }
}
foreach ([new A('a'), new B('b'), new C('c'), new D('d')] as $e) {
    echo get_class($e), '=[', $e->getMessage(), '] ';
}
echo "\n";
"#,
    );
    assert_eq!(out, "A=[a] B=[b] C=[c] D=[d] \n");
}

/// A frame's trace `args` list a variadic's surplus arguments after the fixed ones, as php does:
/// `collect(1, 2, 3)` reports `[1,2,3]`. The surplus used to be left out, which also let the
/// objects passed through `...$rest` die before a same-frame catch instead of living in the trace.
/// Output captured from php 8.5.
#[test]
fn test_native_trace_args_include_the_variadic_surplus() {
    let out = compile_and_run(
        r#"<?php
function collect(int $first, ...$rest) { return (new Exception("x"))->getTrace()[0]["args"]; }
echo json_encode(collect(1, 2, 3)), json_encode(collect(1)), "\n";
"#,
    );
    assert_eq!(out, "[1,2,3][1]\n");
}

/// A declared return type the body can fall off the end of is php's run-time `TypeError`, not a
/// compile error: php compiles all of these and raises only when a call really falls off.
/// Symfony's `TagAwareAdapter::getItem(): CacheItem` returns from inside a `foreach` with nothing
/// after it, and the compile-time refusal kept the cache component out of the build.
#[test]
fn test_falling_off_a_declared_return_type_throws_type_error() {
    let out = compile_and_run(
        r#"<?php
class C { public function first(array $xs): ?C { foreach ($xs as $x) { return $x; } } }
function g(bool $ok): int { if ($ok) { return 1; } }
function h(): string|int {}
foreach ([fn() => (new C)->first([]), fn() => g(false), fn() => h()] as $call) {
    try { $call(); echo "no|"; } catch (TypeError $e) { echo $e->getMessage(), "|"; }
}
echo g(true), " ", get_class((new C)->first([new C])), "\n";
"#,
    );
    assert_eq!(
        out,
        "C::first(): Return value must be of type ?C, none returned|g(): Return value must be of type int, none returned|h(): Return value must be of type string|int, none returned|1 C\n"
    );
}

/// A method call whose receiver is an owning temporary (`(new X())->m()`) and whose callee lets an
/// exception propagate used to strand the receiver: its release followed the call in SSA, which a
/// throw never reaches, so the object and everything it held leaked once per caught throw.
#[test]
fn test_exception_out_of_method_on_temporary_receiver_leaves_a_clean_heap() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Thrower {
    public function __construct(protected array $items = []) {}
    public function boom(callable $f): int { $x = array_map($f, $this->items); throw new LogicException('no'); }
    public function plain(): int { throw new LogicException('plain'); }
}
for ($i = 0; $i < 10; $i++) {
    try {
        (new Thrower(['a', 'b']))->boom(fn($x) => $x);
    } catch (LogicException $e) {
        $m = $e->getMessage();
    }
    try {
        (new Thrower(['c']))->plain();
    } catch (LogicException $e) {
        $m .= $e->getMessage();
    }
}
echo $m, "\n";
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "noplain\n", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// The receiver is also pinned while the ARGUMENTS are evaluated, and on the chained, nullable and
/// nullsafe call paths, which each release their temporary receiver after the call.
#[test]
fn test_exception_from_argument_or_chained_call_releases_temporary_receiver() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Thrower {
    public function __construct(protected array $items = []) {}
    public function boom(): int { throw new LogicException('boom'); }
    public function me(): static { return $this; }
    public function other(): Thrower { return new Thrower(['q', 'r']); }
    public function maybe(): ?Thrower { return new Thrower(['q']); }
    public function take(int $v): int { return $v; }
}
function bad(): int { throw new LogicException('bad'); }
$m = '';
for ($i = 0; $i < 10; $i++) {
    try { (new Thrower(['a', 'b']))->take(bad()); } catch (LogicException $e) { $m = $e->getMessage(); }
    try { (new Thrower(['a']))->other()->boom(); } catch (LogicException $e) { $m = $e->getMessage(); }
    try { (new Thrower(['a']))->maybe()->boom(); } catch (LogicException $e) { $m = $e->getMessage(); }
    try { (new Thrower(['a']))->maybe()?->boom(); } catch (LogicException $e) { $m = $e->getMessage(); }
    try { (new Thrower(['a']))?->me()->boom(); } catch (LogicException $e) { $m = $e->getMessage(); }
}
echo $m, (new Thrower([1]))->other()->me()->take(3), "\n";
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "boom3\n", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// An array or hash literal is the only owner of the elements already stored in it, so an element
/// expression that throws mid-construction must release the half-built container.
#[test]
fn test_exception_while_building_array_literal_leaves_a_clean_heap() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function bad(): int { throw new LogicException('no'); }
$m = '';
for ($i = 0; $i < 10; $i++) {
    try { $r = ['a' . $i, ['n' . $i], bad()]; } catch (LogicException $e) { $m = $e->getMessage(); }
    try { $r = [1, bad()]; } catch (LogicException $e) { $m = $e->getMessage(); }
    try { $r = ['k' => 'a' . $i, 'j' => bad()]; } catch (LogicException $e) { $m = $e->getMessage(); }
}
echo $m, "\n";
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "no\n", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// An exception thrown by a method reached through a spread call
/// (`static function (...$args) use (&$listener) { return $listener(...$args); }`, how Symfony's
/// event dispatcher calls a lazy listener) with more arguments than the method declares. The
/// surplus collector arrives as a HASH: the trace builder read it as packed boxed slots (a
/// segfault, then `0, 12` as arguments) and read the leading optional-argument count from hash
/// metadata, slicing the list past its end. Symfony's 404 page died rendering that trace.
/// Arguments and rendering are php's; the heap stays clean.
#[test]
fn test_trace_of_a_method_reached_through_a_spread_call_lists_its_arguments() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Listener {
    public function exact(object $event): void { throw new RuntimeException("exact"); }
    public function optional(object $event, string $name = 'none'): void { throw new RuntimeException("optional " . $name); }
}
$l = new Listener();
foreach (['exact', 'optional'] as $method) {
    $listener = [$l, $method];
    $wrapped = static function (...$args) use (&$listener) { return $listener(...$args); };
    foreach ([[new stdClass()], [new stdClass(), 'kernel.request', 42]] as $args) {
        try {
            $wrapped(...$args);
        } catch (RuntimeException $e) {
            $frame = $e->getTrace()[0];
            echo $e->getMessage(), ":", count($frame['args']), ":";
            echo strstr(strstr($e->getTraceAsString(), 'Listener->'), "\n", true), "|";
        }
    }
}
if ($argc > 5) { eval('echo 1;'); }
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "exact:1:Listener->exact(Object(stdClass))|\
         exact:3:Listener->exact(Object(stdClass), 'kernel.request', 42)|\
         optional none:1:Listener->optional(Object(stdClass))|\
         optional kernel.request:3:Listener->optional(Object(stdClass), 'kernel.request', 42)|"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Regression for elephc-k542: an uncaught builtin or operator error reaches the uncaught-exception
/// renderer, which prints `Stack trace:` and `thrown in` through the Throwable string helpers, even
/// when the source spells no throwable type. The helpers were only rooted for a program that named
/// one, so `1 % 0` printed the `Fatal error` line alone.
///
/// Oracle: `php -n` prints the line, `Stack trace:`, `#0 {main}` and `  thrown in FILE on line 2`.
#[test]
fn test_uncaught_modulo_by_zero_prints_trace_without_spelling_a_throwable() {
    let err = compile_and_run_expect_failure("<?php\n$x = 1 % 0;\n");
    assert!(
        err.contains("Fatal error: Uncaught DivisionByZeroError: Modulo by zero in "),
        "missing fatal line: {err:?}"
    );
    assert!(
        err.contains("\nStack trace:\n#0 {main}\n  thrown in ") && err.contains(" on line 2"),
        "missing Stack trace / thrown lines: {err:?}"
    );
}

/// Same for `intdiv()`. Its internal-function frame (`#0 FILE(3): intdiv(1, 0)`) is a separate
/// gap (bead elephc-9d0); the trailer is asserted here.
#[test]
fn test_uncaught_intdiv_by_zero_prints_trace_without_spelling_a_throwable() {
    let err = compile_and_run_expect_failure("<?php\n\necho intdiv(1, 0);\n");
    assert!(
        err.contains("Fatal error: Uncaught DivisionByZeroError: Division by zero in "),
        "missing fatal line: {err:?}"
    );
    assert!(
        err.contains("\nStack trace:\n#") && err.contains("{main}\n  thrown in ") && err.contains(" on line 3"),
        "missing Stack trace / thrown lines: {err:?}"
    );
}

/// An uncaught `ValueError` from a builtin, again with no throwable type in the source.
#[test]
fn test_uncaught_builtin_error_prints_trace_without_spelling_a_throwable() {
    let err = compile_and_run_expect_failure("<?php\necho str_repeat(\"a\", -1);\n");
    assert!(
        err.contains("Fatal error: Uncaught ValueError: str_repeat(): Argument #2 ($times) must be greater than or equal to 0 in "),
        "missing fatal line: {err:?}"
    );
    assert!(
        err.contains("\nStack trace:\n#") && err.contains("{main}\n  thrown in ") && err.contains(" on line 2"),
        "missing Stack trace / thrown lines: {err:?}"
    );
}

/// The size win of b9a7b231d0 that the fix must keep: a program that cannot raise does not root the
/// Throwable helpers, so `echo 1;` lowers only a handful of functions.
#[test]
fn test_program_that_cannot_raise_does_not_root_throwable_helpers() {
    let dir = make_cli_test_dir("elephc_k542_ir");
    let php_path = dir.join("main.php");
    fs::write(&php_path, "<?php echo 1;").expect("write fixture");
    let output = elephc_cli_command(&dir)
        .arg("--emit-ir")
        .arg(&php_path)
        .output()
        .expect("run elephc --emit-ir");
    assert!(output.status.success(), "emit-ir failed");
    let text = String::from_utf8(output.stdout).expect("EIR is UTF-8");
    let functions = text.lines().filter(|line| line.starts_with("  function ")).count();
    let _ = fs::remove_dir_all(dir);
    assert!(functions <= 20, "echo 1; lowered {functions} functions");
    assert!(!text.contains("__elephc_throwable_to_string"), "helpers rooted for echo 1;");
}

/// Under `strict_types`, the `TypeError` for a scalar argument of a user or built-in constructor
/// (and a function, method, static method) is catchable, including from a nested try and a try
/// with a `finally`. Expected output taken from `php -n`.
#[test]
fn test_strict_types_constructor_type_errors_are_catchable() {
    let out = compile_and_run(
        r#"<?php
declare(strict_types=1);
function f(string $m) { return $m; }
class A { function __construct(string $m = "", public int $c = 0) {} function meth(int $x) {} static function mk(string $s) {} }
function short(Throwable $t) { return explode(", called in", $t->getMessage())[0]; }
try { f(12345); echo "no\n"; } catch (TypeError $t) { echo "fn: ", short($t), "\n"; }
try { $e = new A(12345); echo "no\n"; } catch (TypeError $t) { echo "ctor: ", get_class($t), "|", short($t), "\n"; }
try { $e = new A("x", "7"); echo "no\n"; } catch (TypeError $t) { echo "ctor2: ", short($t), "\n"; }
try { (new A)->meth("s"); } catch (TypeError $t) { echo "meth: ", short($t), "\n"; }
try { A::mk(1); } catch (TypeError $t) { echo "static: ", short($t), "\n"; }
try { try { $e = new Exception(12345); } finally { echo "finally\n"; } } catch (TypeError $t) { echo "exc: ", short($t), "\n"; }
try { try { $e = new RuntimeException("m", "7"); } catch (LogicException $l) { echo "wrong\n"; } } catch (TypeError $t) { echo "nested: ", short($t), "|", $t->getLine(), "\n"; }
function g() { return new A(1.5); }
try { g(); } catch (Error $t) { echo "infn: ", short($t), "\n"; }
$e = new Exception("ok", 5);
echo $e->getMessage(), $e->getCode(), "\n";
echo "end\n";
"#,
    );
    assert_eq!(
        out,
        "fn: f(): Argument #1 ($m) must be of type string, int given\n\
         ctor: TypeError|A::__construct(): Argument #1 ($m) must be of type string, int given\n\
         ctor2: A::__construct(): Argument #2 ($c) must be of type int, string given\n\
         meth: A::meth(): Argument #1 ($x) must be of type int, string given\n\
         static: A::mk(): Argument #1 ($s) must be of type string, int given\n\
         finally\n\
         exc: Exception::__construct(): Argument #1 ($message) must be of type string, int given\n\
         nested: Exception::__construct(): Argument #2 ($code) must be of type int, string given|12\n\
         infn: A::__construct(): Argument #1 ($m) must be of type string, float given\n\
         ok5\nend\n"
    );
}

/// Outside `strict_types`, the scalar bindings php still rejects (a non-numeric string at `int`,
/// an array at `string`, for functions and for user and built-in constructors) raise a catchable
/// `TypeError`, while the coercions it accepts (`"12"` at `int`, `5` at `string`) bind. Expected
/// output taken from `php -n`.
#[test]
fn test_coercive_mode_scalar_binding_type_errors_are_catchable() {
    let out = compile_and_run(
        r#"<?php
function fi(int $n) { return $n; }
function fs(string $s) { return $s; }
class A { function __construct(int $c = 0) {} }
function short(Throwable $t) { return explode(", called in", $t->getMessage())[0]; }
try { fi("abc"); echo "no\n"; } catch (TypeError $t) { echo "str->int: ", short($t), "\n"; }
try { fs([1]); echo "no\n"; } catch (TypeError $t) { echo "arr->str: ", short($t), "\n"; }
try { $e = new A("abc"); echo "no\n"; } catch (TypeError $t) { echo "ctor: ", short($t), "\n"; }
try { $e = new Exception([1]); echo "no\n"; } catch (TypeError $t) { echo "exc arr: ", short($t), "\n"; }
try { echo fi("12"), fs(5), "\n"; } catch (TypeError $t) { echo "bad\n"; }
echo "end\n";
"#,
    );
    assert_eq!(
        out,
        "str->int: fi(): Argument #1 ($n) must be of type int, string given\n\
         arr->str: fs(): Argument #1 ($s) must be of type string, array given\n\
         ctor: A::__construct(): Argument #1 ($c) must be of type int, string given\n\
         exc arr: Exception::__construct(): Argument #1 ($message) must be of type string, array given\n\
         125\nend\n"
    );
}

/// Outside `strict_types`, a built-in Throwable constructor coerces a scalar `$message` / `$code`
/// the way php's coercive binding does (`new Exception(12345)` stores "12345"); it is no
/// compile-time refusal. Expected output taken from `php -n`.
#[test]
fn test_throwable_constructor_coerces_scalar_arguments_like_php() {
    let out = compile_and_run(
        r#"<?php
class MyEx extends RuntimeException {}
$e = new Exception(12345, "7");
var_dump($e->getMessage(), $e->getCode());
$e = new RuntimeException(1.5, 3.0);
var_dump($e->getMessage(), $e->getCode());
$e = new ErrorException(true, 2.0, 1, "f", 4);
var_dump($e->getMessage(), $e->getCode());
$e = new MyEx(99);
var_dump($e->getMessage());
$e = new TypeError(5, 6);
var_dump($e->getMessage(), $e->getCode());
"#,
    );
    assert_eq!(
        out,
        "string(5) \"12345\"\nint(7)\nstring(3) \"1.5\"\nint(3)\nstring(1) \"1\"\nint(2)\nstring(2) \"99\"\nstring(1) \"5\"\nint(6)\n"
    );
}

/// A boxed value (`mixed`, a union local) bound to a declared `int` or `float` parameter in
/// coercive mode binds by its runtime tag as php does: numeric strings (padded, float-form,
/// exponent) convert, and a non-numeric or leading-numeric string, `""`, an array, an object or
/// null raise the callee's catchable `TypeError` instead of the silent cast; deprecations for
/// fractional values print. Expected output taken from `php -n`.
#[test]
fn test_boxed_value_binds_to_scalar_parameter_like_php() {
    let out = compile_and_run(
        r#"<?php
function fi(int $n) { return $n; }
function ff(float $x) { return $x; }
function fis(int|string $n) { return $n; }
class K { function __construct(public int $c = 0) {} function m(float $f) { return $f; } }
set_error_handler(function ($no, $msg) { echo "[", $msg, "]"; return true; });
function show(callable $f) {
    try { var_dump($f()); } catch (TypeError $t) { echo "TypeError ", explode(", called in", $t->getMessage())[0], "\n"; }
}
$vals = ["12", "zzz", " 12", "12 ", "12abc", "1.5", "1e3", "", true, false, 3.0, 3.5, null, [1], "0x1A", ".5", "  ", "-7", "+3", new stdClass];
foreach ($vals as $i => $v) {
    $m = $argc > 50 ? 1 : $v;
    echo "--- #$i\n";
    echo "fi: "; show(fn() => fi($m));
    echo "ff: "; show(fn() => ff($m));
    echo "fis: "; if (is_string($m) || is_int($m)) { show(fn() => fis($m)); } else { echo "skip\n"; }
    echo "K: "; show(fn() => (new K($m))->c);
    echo "m: "; show(fn() => (new K)->m($m));
}
"#,
    );
    assert_eq!(out, "--- #0\nfi: int(12)\nff: float(12)\nfis: string(2) \"12\"\nK: int(12)\nm: float(12)\n--- #1\nfi: TypeError fi(): Argument #1 ($n) must be of type int, string given\nff: TypeError ff(): Argument #1 ($x) must be of type float, string given\nfis: string(3) \"zzz\"\nK: TypeError K::__construct(): Argument #1 ($c) must be of type int, string given\nm: TypeError K::m(): Argument #1 ($f) must be of type float, string given\n--- #2\nfi: int(12)\nff: float(12)\nfis: string(3) \" 12\"\nK: int(12)\nm: float(12)\n--- #3\nfi: int(12)\nff: float(12)\nfis: string(3) \"12 \"\nK: int(12)\nm: float(12)\n--- #4\nfi: TypeError fi(): Argument #1 ($n) must be of type int, string given\nff: TypeError ff(): Argument #1 ($x) must be of type float, string given\nfis: string(5) \"12abc\"\nK: TypeError K::__construct(): Argument #1 ($c) must be of type int, string given\nm: TypeError K::m(): Argument #1 ($f) must be of type float, string given\n--- #5\nfi: [Implicit conversion from float-string \"1.5\" to int loses precision]int(1)\nff: float(1.5)\nfis: string(3) \"1.5\"\nK: [Implicit conversion from float-string \"1.5\" to int loses precision]int(1)\nm: float(1.5)\n--- #6\nfi: int(1000)\nff: float(1000)\nfis: string(3) \"1e3\"\nK: int(1000)\nm: float(1000)\n--- #7\nfi: TypeError fi(): Argument #1 ($n) must be of type int, string given\nff: TypeError ff(): Argument #1 ($x) must be of type float, string given\nfis: string(0) \"\"\nK: TypeError K::__construct(): Argument #1 ($c) must be of type int, string given\nm: TypeError K::m(): Argument #1 ($f) must be of type float, string given\n--- #8\nfi: int(1)\nff: float(1)\nfis: skip\nK: int(1)\nm: float(1)\n--- #9\nfi: int(0)\nff: float(0)\nfis: skip\nK: int(0)\nm: float(0)\n--- #10\nfi: int(3)\nff: float(3)\nfis: skip\nK: int(3)\nm: float(3)\n--- #11\nfi: [Implicit conversion from float 3.5 to int loses precision]int(3)\nff: float(3.5)\nfis: skip\nK: [Implicit conversion from float 3.5 to int loses precision]int(3)\nm: float(3.5)\n--- #12\nfi: TypeError fi(): Argument #1 ($n) must be of type int, null given\nff: TypeError ff(): Argument #1 ($x) must be of type float, null given\nfis: skip\nK: TypeError K::__construct(): Argument #1 ($c) must be of type int, null given\nm: TypeError K::m(): Argument #1 ($f) must be of type float, null given\n--- #13\nfi: TypeError fi(): Argument #1 ($n) must be of type int, array given\nff: TypeError ff(): Argument #1 ($x) must be of type float, array given\nfis: skip\nK: TypeError K::__construct(): Argument #1 ($c) must be of type int, array given\nm: TypeError K::m(): Argument #1 ($f) must be of type float, array given\n--- #14\nfi: TypeError fi(): Argument #1 ($n) must be of type int, string given\nff: TypeError ff(): Argument #1 ($x) must be of type float, string given\nfis: string(4) \"0x1A\"\nK: TypeError K::__construct(): Argument #1 ($c) must be of type int, string given\nm: TypeError K::m(): Argument #1 ($f) must be of type float, string given\n--- #15\nfi: [Implicit conversion from float-string \".5\" to int loses precision]int(0)\nff: float(0.5)\nfis: string(2) \".5\"\nK: [Implicit conversion from float-string \".5\" to int loses precision]int(0)\nm: float(0.5)\n--- #16\nfi: TypeError fi(): Argument #1 ($n) must be of type int, string given\nff: TypeError ff(): Argument #1 ($x) must be of type float, string given\nfis: string(2) \"  \"\nK: TypeError K::__construct(): Argument #1 ($c) must be of type int, string given\nm: TypeError K::m(): Argument #1 ($f) must be of type float, string given\n--- #17\nfi: int(-7)\nff: float(-7)\nfis: string(2) \"-7\"\nK: int(-7)\nm: float(-7)\n--- #18\nfi: int(3)\nff: float(3)\nfis: string(2) \"+3\"\nK: int(3)\nm: float(3)\n--- #19\nfi: TypeError fi(): Argument #1 ($n) must be of type int, stdClass given\nff: TypeError ff(): Argument #1 ($x) must be of type float, stdClass given\nfis: skip\nK: TypeError K::__construct(): Argument #1 ($c) must be of type int, stdClass given\nm: TypeError K::m(): Argument #1 ($f) must be of type float, stdClass given\n");
}

/// A boxed value bound to a nullable int or float parameter: null passes as null, every other value binds or raises the callee's TypeError like the non-nullable parameter (it used to arrive as the box address). Expected output taken from `php -n`.
#[test]
fn test_boxed_value_binds_to_nullable_scalar_parameter_like_php() {
    let out = compile_and_run(r#"<?php
function fni(?int $n) { return $n; }
function fnf(?float $x) { return $x; }
class K { function __construct(public ?int $c = 0) {} function m(?float $f) { return $f; } }
set_error_handler(function ($no, $msg) { echo "[", $msg, "]"; return true; });
function show(callable $f) {
    try { var_dump($f()); } catch (TypeError $t) { echo "TypeError ", explode(", called in", $t->getMessage())[0], "\n"; }
}
$vals = ["12", "zzz", " 12", "12 ", "12abc", "1.5", "1e3", "", true, false, 3.0, 3.5, null, [1], "0x1A", ".5", "  ", "-7", 5, new stdClass];
foreach ($vals as $i => $v) {
    $m = $argc > 50 ? 1 : $v;
    echo "--- #$i\n";
    echo "fni: "; show(fn() => fni($m));
    echo "fnf: "; show(fn() => fnf($m));
    echo "K: "; show(fn() => (new K($m))->c);
    echo "m: "; show(fn() => (new K)->m($m));
}
"#);
    assert_eq!(out, "--- #0\nfni: int(12)\nfnf: float(12)\nK: int(12)\nm: float(12)\n--- #1\nfni: TypeError fni(): Argument #1 ($n) must be of type ?int, string given\nfnf: TypeError fnf(): Argument #1 ($x) must be of type ?float, string given\nK: TypeError K::__construct(): Argument #1 ($c) must be of type ?int, string given\nm: TypeError K::m(): Argument #1 ($f) must be of type ?float, string given\n--- #2\nfni: int(12)\nfnf: float(12)\nK: int(12)\nm: float(12)\n--- #3\nfni: int(12)\nfnf: float(12)\nK: int(12)\nm: float(12)\n--- #4\nfni: TypeError fni(): Argument #1 ($n) must be of type ?int, string given\nfnf: TypeError fnf(): Argument #1 ($x) must be of type ?float, string given\nK: TypeError K::__construct(): Argument #1 ($c) must be of type ?int, string given\nm: TypeError K::m(): Argument #1 ($f) must be of type ?float, string given\n--- #5\nfni: [Implicit conversion from float-string \"1.5\" to int loses precision]int(1)\nfnf: float(1.5)\nK: [Implicit conversion from float-string \"1.5\" to int loses precision]int(1)\nm: float(1.5)\n--- #6\nfni: int(1000)\nfnf: float(1000)\nK: int(1000)\nm: float(1000)\n--- #7\nfni: TypeError fni(): Argument #1 ($n) must be of type ?int, string given\nfnf: TypeError fnf(): Argument #1 ($x) must be of type ?float, string given\nK: TypeError K::__construct(): Argument #1 ($c) must be of type ?int, string given\nm: TypeError K::m(): Argument #1 ($f) must be of type ?float, string given\n--- #8\nfni: int(1)\nfnf: float(1)\nK: int(1)\nm: float(1)\n--- #9\nfni: int(0)\nfnf: float(0)\nK: int(0)\nm: float(0)\n--- #10\nfni: int(3)\nfnf: float(3)\nK: int(3)\nm: float(3)\n--- #11\nfni: [Implicit conversion from float 3.5 to int loses precision]int(3)\nfnf: float(3.5)\nK: [Implicit conversion from float 3.5 to int loses precision]int(3)\nm: float(3.5)\n--- #12\nfni: NULL\nfnf: NULL\nK: NULL\nm: NULL\n--- #13\nfni: TypeError fni(): Argument #1 ($n) must be of type ?int, array given\nfnf: TypeError fnf(): Argument #1 ($x) must be of type ?float, array given\nK: TypeError K::__construct(): Argument #1 ($c) must be of type ?int, array given\nm: TypeError K::m(): Argument #1 ($f) must be of type ?float, array given\n--- #14\nfni: TypeError fni(): Argument #1 ($n) must be of type ?int, string given\nfnf: TypeError fnf(): Argument #1 ($x) must be of type ?float, string given\nK: TypeError K::__construct(): Argument #1 ($c) must be of type ?int, string given\nm: TypeError K::m(): Argument #1 ($f) must be of type ?float, string given\n--- #15\nfni: [Implicit conversion from float-string \".5\" to int loses precision]int(0)\nfnf: float(0.5)\nK: [Implicit conversion from float-string \".5\" to int loses precision]int(0)\nm: float(0.5)\n--- #16\nfni: TypeError fni(): Argument #1 ($n) must be of type ?int, string given\nfnf: TypeError fnf(): Argument #1 ($x) must be of type ?float, string given\nK: TypeError K::__construct(): Argument #1 ($c) must be of type ?int, string given\nm: TypeError K::m(): Argument #1 ($f) must be of type ?float, string given\n--- #17\nfni: int(-7)\nfnf: float(-7)\nK: int(-7)\nm: float(-7)\n--- #18\nfni: int(5)\nfnf: float(5)\nK: int(5)\nm: float(5)\n--- #19\nfni: TypeError fni(): Argument #1 ($n) must be of type ?int, stdClass given\nfnf: TypeError fnf(): Argument #1 ($x) must be of type ?float, stdClass given\nK: TypeError K::__construct(): Argument #1 ($c) must be of type ?int, stdClass given\nm: TypeError K::m(): Argument #1 ($f) must be of type ?float, stdClass given\n");
}

/// Passing null to a non-nullable scalar parameter of an internal constructor binds the type's zero after php's 8.1 deprecation, naming the declaring class and the parameter (message, code, severity of Exception, Error and ErrorException). Expected output taken from `php -n`.
#[test]
fn test_null_to_internal_throwable_constructor_scalar_parameter_like_php() {
    let out = compile_and_run(r#"<?php
set_error_handler(function ($no, $msg, $file, $line) { echo "[", $no, "] ", $msg, " @", $line, "\n"; return true; });
$e = new Exception(null);
var_dump($e->getMessage(), $e->getCode());
$e = new Exception("m", null);
var_dump($e->getMessage(), $e->getCode());
$e = new RuntimeException(null, null);
var_dump($e->getMessage(), $e->getCode());
class MyEx extends LogicException {}
$e = new MyEx(null);
var_dump($e->getMessage());
$e = new ErrorException(null, null, null, null, null);
var_dump($e->getMessage(), $e->getCode(), $e->getSeverity(), $e->getLine());
$e = new TypeError(null);
var_dump($e->getMessage());
"#);
    assert_eq!(out, "[8192] Exception::__construct(): Passing null to parameter #1 ($message) of type string is deprecated @3\nstring(0) \"\"\nint(0)\n[8192] Exception::__construct(): Passing null to parameter #2 ($code) of type int is deprecated @5\nstring(1) \"m\"\nint(0)\n[8192] Exception::__construct(): Passing null to parameter #1 ($message) of type string is deprecated @7\n[8192] Exception::__construct(): Passing null to parameter #2 ($code) of type int is deprecated @7\nstring(0) \"\"\nint(0)\n[8192] Exception::__construct(): Passing null to parameter #1 ($message) of type string is deprecated @10\nstring(0) \"\"\n[8192] ErrorException::__construct(): Passing null to parameter #1 ($message) of type string is deprecated @12\n[8192] ErrorException::__construct(): Passing null to parameter #2 ($code) of type int is deprecated @12\n[8192] ErrorException::__construct(): Passing null to parameter #3 ($severity) of type int is deprecated @12\nstring(0) \"\"\nint(0)\nint(0)\nint(12)\n[8192] Error::__construct(): Passing null to parameter #1 ($message) of type string is deprecated @14\nstring(0) \"\"\n");
}

/// The same deprecation and zero coercion applies to every internal constructor, not only the Throwables (ArrayObject flags, SplFixedArray size). Expected output taken from `php -n`.
#[test]
fn test_null_to_internal_constructor_scalar_parameter_like_php() {
    let out = compile_and_run(r#"<?php
set_error_handler(function ($no, $msg, $file, $line) { echo "[", $no, "] ", $msg, " @", $line, "\n"; return true; });
$a = new ArrayObject([1], null);
echo count($a), "\n";
$s = new SplFixedArray(null);
echo $s->getSize(), "\n";
"#);
    assert_eq!(out, "[8192] ArrayObject::__construct(): Passing null to parameter #2 ($flags) of type int is deprecated @3\n1\n[8192] SplFixedArray::__construct(): Passing null to parameter #1 ($size) of type int is deprecated @5\n0\n");
}

/// An empty or whitespace-only string is "now" for the DateTime and DateTimeImmutable constructors and date_create(), as in php. Expected output taken from `php -n`.
#[test]
fn test_datetime_empty_string_is_now_like_php() {
    let out = compile_and_run(r#"<?php
foreach (['', ' ', "\t"] as $s) {
  try { $d = new DateTime($s); echo "ok DateTime\n"; } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
  try { $d = new DateTimeImmutable($s); echo "ok Immutable\n"; } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
  try { $d = date_create($s); echo $d === false ? "false\n" : "ok create\n"; } catch (Throwable $e) { echo get_class($e), "\n"; }
}
"#);
    assert_eq!(out, "ok DateTime\nok Immutable\nok create\nok DateTime\nok Immutable\nok create\nok DateTime\nok Immutable\nok create\n");
}

/// The float and float-string precision deprecations of a boxed value bound to an int parameter name the callee's declaration line (function and constructor), as php raises them inside the callee. Expected output taken from `php -n`.
#[test]
fn test_boxed_value_deprecation_names_the_callee_declaration_line_like_php() {
    let out = compile_and_run(r#"<?php
function fi(int $n) { return $n; }

function ff(float $x) { return $x; }
class K {
    function __construct(public int $c = 0) {}
    function m(float $f) { return $f; }
}
set_error_handler(function ($no, $msg, $file, $line) { echo "[", $msg, " @", $line, "]"; return true; });
foreach (["1.5", 3.5, "12", 7] as $i => $v) {
    $m = $argc > 50 ? 1 : $v;
    echo "--- #$i\n";
    var_dump(fi($m));
    var_dump(ff($m));
    var_dump((new K($m))->c);
    var_dump((new K)->m($m));
}
"#);
    assert_eq!(out, "--- #0\n[Implicit conversion from float-string \"1.5\" to int loses precision @2]int(1)\nfloat(1.5)\n[Implicit conversion from float-string \"1.5\" to int loses precision @6]int(1)\nfloat(1.5)\n--- #1\n[Implicit conversion from float 3.5 to int loses precision @2]int(3)\nfloat(3.5)\n[Implicit conversion from float 3.5 to int loses precision @6]int(3)\nfloat(3.5)\n--- #2\nint(12)\nfloat(12)\nint(12)\nfloat(12)\n--- #3\nint(7)\nfloat(7)\nint(7)\nfloat(7)\n");
}

/// A boxed value holding null at an internal method's non-nullable scalar parameter takes the 8.1 deprecation and the type's zero; any other value converts as before. Expected output taken from `php -n`.
#[test]
fn test_boxed_null_to_internal_scalar_parameter_like_php() {
    let out = compile_and_run(r#"<?php
set_error_handler(function ($no, $msg, $file, $line) { echo "[", $no, "] ", $msg, " @", $line, "\n"; return true; });
foreach ([null, 7] as $v) {
    $m = $argc > 50 ? 1 : $v;
    echo "--- ", var_export($v, true), "\n";
    $e = new Exception($m);
    var_dump($e->getMessage());
    $e = new Exception("m", $m);
    var_dump($e->getCode());
    $a = new ArrayObject([1], $m);
    var_dump(count($a));
    $s = new SplFixedArray($m);
    var_dump($s->getSize());
}
"#);
    assert_eq!(out, "--- NULL\n[8192] Exception::__construct(): Passing null to parameter #1 ($message) of type string is deprecated @6\nstring(0) \"\"\n[8192] Exception::__construct(): Passing null to parameter #2 ($code) of type int is deprecated @8\nint(0)\n[8192] ArrayObject::__construct(): Passing null to parameter #2 ($flags) of type int is deprecated @10\nint(1)\n[8192] SplFixedArray::__construct(): Passing null to parameter #1 ($size) of type int is deprecated @12\nint(0)\n--- 7\nstring(1) \"7\"\nint(7)\nint(1)\nint(7)\n");
}

/// A catch variable that no try body can reach stays null, and the `if (null !== $e) { throw $e; }`
/// that follows is a branch the guard rules out: php runs the program (the dead `throw` is never
/// reached) and elephc must not refuse it as "throw requires an object value". php -n prints 1.
#[test]
fn test_throw_under_a_null_guard_after_an_unreachable_catch_is_not_refused() {
    let out = compile_and_run(
        r#"<?php
function run2(bool $f) {
    $x = null;
    try {
        $f ? 1 : 2;
    } catch (\Throwable $x) {
    }
    if (null !== $x) { throw $x; }
    return 1;
}
echo run2(true), "\n";
"#,
    );
    assert_eq!(out, "1\n");
}
