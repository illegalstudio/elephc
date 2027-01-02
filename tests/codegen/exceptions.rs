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
        "<?php $e = new Exception(\"boom\"); echo $e->message; echo \":\"; echo $e->getMessage();",
    );
    assert_eq!(out, "boom:boom");
}

/// Verifies `getMessage()` returns a caller-owned string without consuming the
/// builtin Throwable payload used by later reads and `__toString()`.
#[test]
fn test_builtin_exception_get_message_does_not_consume_payload() {
    let out = compile_and_run(
        "<?php $e = new Exception(\"boom\"); echo $e->getMessage(); echo \":\"; echo $e->getMessage(); echo \":\"; echo str_replace(__FILE__, \"F\", $e->__toString());",
    );
    assert_eq!(out, "boom:boom:Exception: boom in F:1\nStack trace:\n#0 {main}");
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
/// `getTrace()` stays empty: elephc records the trace as text, not as an array of frames. It is
/// empty in PHP as well here, because the exception is created outside every function.
#[test]
fn test_builtin_throwable_catch_exposes_standard_api() {
    let out = compile_and_run(
        "<?php try { throw new Exception(\"caught\", 42); } catch (Throwable $e) { echo $e->getMessage(); echo \":\"; echo $e->getCode(); echo \":\"; echo $e->getFile() === __FILE__ ? \"file\" : \"BAD(\" . $e->getFile() . \")\"; echo \":\"; echo $e->getLine(); echo \":\"; echo count($e->getTrace()); echo \":\"; echo $e->getTraceAsString(); echo \":\"; echo $e->getPrevious() === null ? \"none\" : \"some\"; echo \":\"; echo str_replace(__FILE__, \"F\", $e->__toString()); }",
    );
    assert_eq!(
        out,
        "caught:42:file:1:0:#0 {main}:none:Exception: caught in F:1\nStack trace:\n#0 {main}"
    );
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
        out.stderr.contains("Warning: file_get_contents()"),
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

/// Throws a custom exception from a callee and catches it in the caller.
/// Verifies the unwind across function boundaries and that the catch runs.
#[test]
fn test_exception_try_catch_cross_function() {
    let out = compile_and_run(
        "<?php class MyException extends Exception {} function boom() { throw new MyException(); } try { boom(); } catch (MyException $e) { echo 7; }",
    );
    assert_eq!(out, "7");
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
    let output = compile_and_run_capture_raw(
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
    let output = compile_and_run_capture_raw(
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

/// Every string context on a builtin Throwable reaches the same `Exception::__toString()` text:
/// echo, interpolation, concatenation, casts, `strlen()`, `sprintf()`, `implode()`, and values
/// passed as `mixed`, `Stringable`, `Throwable` or `Exception`.
///
/// These contexts used to call a method symbol or a vtable slot that nothing filled in.
#[test]
fn test_throwable_string_contexts_use_the_builtin_to_string() {
    let out = compile_and_run(
        r#"<?php
function via_mixed(mixed $v): string { return "$v"; }
function echo_mixed(mixed $v): void { echo $v; }
function via_stringable(Stringable $v): string { return (string) $v; }
function echo_stringable(Stringable $v): void { echo $v; }
function via_throwable(Throwable $v): string { return $v . ""; }
function via_exception(Exception $v): string { return $v->__toString(); }
function length(mixed $v): int { return strlen($v); }
$e = new RuntimeException("boo", 3);
$text = "RuntimeException: boo in " . __FILE__ . ":9\nStack trace:\n#0 {main}";
ob_start(); echo $e; $echoed = ob_get_clean();
ob_start(); echo_mixed($e); $mixed = ob_get_clean();
ob_start(); echo_stringable($e); $stringable = ob_get_clean();
$list = [$e, "tail", 1];
foreach ([
    "echo" => $echoed === $text,
    "interpolation" => "x$e" === "x" . $text,
    "concat" => "<" . $e . ">" === "<$text>",
    "cast" => (string) $e === $text,
    "strval" => strval($e) === $text,
    "strlen" => strlen($e) === strlen($text),
    "strlen mixed" => length($e) === strlen($text),
    "echo mixed" => $mixed === $text,
    "mixed" => via_mixed($e) === $text,
    "echo stringable" => $stringable === $text,
    "stringable" => via_stringable($e) === $text,
    "throwable" => via_throwable($e) === $text,
    "direct" => via_exception($e) === $text,
    "sprintf" => sprintf("[%s]", $e) === "[$text]",
    "implode" => implode(",", $list) === "$text,tail,1",
] as $context => $same) {
    if (!$same) { echo "WRONG ", $context, "\n"; }
}
echo str_replace(__FILE__, "F", $text), "\n", str_replace(__FILE__, "F", $echoed);
"#,
    );
    let text = "RuntimeException: boo in F:9\nStack trace:\n#0 {main}";
    assert_eq!(out, format!("{text}\n{text}"));
}

/// User subclasses that inherit `__toString()` print their own class name, whether they keep the
/// compact builtin layout, add properties, or run their own constructor. An empty message drops
/// the `": "` separator, as in PHP.
#[test]
fn test_throwable_subclasses_inherit_the_builtin_to_string() {
    let out = compile_and_run(
        r#"<?php
class Plain extends Exception {}
class Fields extends LogicException { public array $extra = [1]; }
class Built extends Error {
    public function __construct(string $m, public int $k = 9) { parent::__construct($m, 4); }
}
class Late extends Exception { public function __construct() { $this->message = "late"; } }
interface AppThrowable extends Throwable {}
class App extends Exception implements AppThrowable {}
function show(mixed $v): void { echo str_replace(__FILE__, "F", (string) $v), "\n"; }
function app(AppThrowable $v): void { echo str_replace(__FILE__, "F", "$v"), "\n"; }
show(new Plain("p"));
show(new Plain());
show(new Fields("f"));
show(new Built("b"));
show(new Late());
app(new App("a"));
"#,
    );
    let block = |head: &str, line: u32| format!("{head} in F:{line}\nStack trace:\n#0 {{main}}\n");
    assert_eq!(
        out,
        [
            block("Plain: p", 12),
            block("Plain", 13),
            block("Fields: f", 14),
            block("Built: b", 15),
            block("Late: late", 16),
            block("App: a", 17),
        ]
        .concat()
    );
}

/// A user `__toString()` wins in every context, including a call through a `Throwable` receiver,
/// which used to bypass the override; `parent::__toString()` still reaches the builtin text.
#[test]
fn test_throwable_user_to_string_override_wins_in_every_context() {
    let out = compile_and_run(
        r#"<?php
class Loud extends RuntimeException {
    public function __toString(): string { return "loud:" . $this->getMessage(); }
}
class LoudError extends TypeError { public function __toString(): string { return "error"; } }
class Wrapped extends Exception {
    public function __toString(): string { return "[" . parent::__toString() . "]"; }
}
function by_mixed(mixed $v): void { echo $v, "|"; }
function by_stringable(Stringable $v): void { echo $v, "|"; }
function by_throwable(Throwable $v): void { echo $v, "|", $v->__toString(), "|"; }
function by_nullable(?Throwable $v): void { echo $v->__toString(), "|"; }
foreach ([new Loud("m"), new LoudError("n")] as $e) {
    by_mixed($e); by_stringable($e); by_throwable($e); by_nullable($e);
    echo $e, "|", "$e", "\n";
}
$loud = new Loud("d");
echo $loud, "|", $loud->__toString(), "|", strlen($loud), "|", sprintf("%s", $loud), "\n";
echo str_replace(__FILE__, "F", new Wrapped("w") . "");
"#,
    );
    assert_eq!(
        out,
        "loud:m|loud:m|loud:m|loud:m|loud:m|loud:m|loud:m\n\
         error|error|error|error|error|error|error\n\
         loud:d|loud:d|6|loud:d\n\
         [Wrapped: w in F:19\nStack trace:\n#0 {main}]"
    );
}

/// Fixture for the trace tests: frames of functions, methods, static methods, a generator and
/// runtime-raised errors, with previous exceptions chained.
const THROWABLE_TRACE_FIXTURE: &str = r#"<?php
function deep(int $n, string $long, array $a, ?object $o, float $f, bool $b): Throwable {
    return new DomainException("deep $n");
}
final class Maker {
    public function make(string $q): Throwable {
        return new LogicException($q, 1, deep(3, "abcdefghijklmnopqrstuvwxyz", [1], $this, 1.5, true));
    }
    public static function build(): Throwable { return (new Maker())->make("x"); }
    public function guard(bool $full): int {
        if ($full) { throw new OverflowException("full"); }
        return 1;
    }
}
function inner(): void { throw new Exception("inner", 1); }
function outer(): void {
    try { inner(); } catch (Exception $e) { throw new RuntimeException("outer", 2, $e); }
}
function rethrow(): void { try { inner(); } catch (Exception $e) { throw $e; } }
function remainder(int $a, int $b): int { return $a % $b; }
function numbers() { yield 1; throw new RangeException("in generator"); }
function consume(): void { foreach (numbers() as $n) { echo $n, "\n"; } }
function show(Throwable $e): void { echo str_replace(__FILE__, "F", (string) $e), "\n"; }
show(Maker::build());
try { outer(); } catch (Exception $e) { show($e); }
try { rethrow(); } catch (Exception $e) { show($e); }
try { (new Maker())->guard($argc > 0); } catch (Exception $e) { show($e); }
try { remainder(3, $argc - 1); } catch (Error $e) { show($e); }
try { consume(); } catch (Exception $e) { show($e); }
$kept = deep(1, "s", [], null, 2.0, false);
echo str_replace(__FILE__, "F", $kept->getTraceAsString()), "\n";
"#;

/// The text PHP 8 prints for [`THROWABLE_TRACE_FIXTURE`].
const THROWABLE_TRACE_EXPECTED: &str = "\
DomainException: deep 3 in F:3\n\
Stack trace:\n\
#0 F(7): deep(3, 'abcdefghijklmno...', Array, Object(Maker), 1.5, true)\n\
#1 F(9): Maker->make('x')\n\
#2 F(24): Maker::build()\n\
#3 {main}\n\
\n\
Next LogicException: x in F:7\n\
Stack trace:\n\
#0 F(9): Maker->make('x')\n\
#1 F(24): Maker::build()\n\
#2 {main}\n\
Exception: inner in F:15\n\
Stack trace:\n\
#0 F(17): inner()\n\
#1 F(25): outer()\n\
#2 {main}\n\
\n\
Next RuntimeException: outer in F:17\n\
Stack trace:\n\
#0 F(25): outer()\n\
#1 {main}\n\
Exception: inner in F:15\n\
Stack trace:\n\
#0 F(19): inner()\n\
#1 F(26): rethrow()\n\
#2 {main}\n\
OverflowException: full in F:11\n\
Stack trace:\n\
#0 F(27): Maker->guard(true)\n\
#1 {main}\n\
DivisionByZeroError: Modulo by zero in F:20\n\
Stack trace:\n\
#0 F(28): remainder(3, 0)\n\
#1 {main}\n\
1\n\
RangeException: in generator in F:21\n\
Stack trace:\n\
#0 F(22): numbers()\n\
#1 F(29): consume()\n\
#2 {main}\n\
#0 F(30): deep(1, 's', Array, NULL, 2.0, false)\n\
#1 {main}\n";

/// The trace lists the frames live when each exception was created, innermost first, with their
/// call sites and arguments; a rethrow keeps it and every previous exception prints its own.
#[test]
fn test_throwable_to_string_matches_php_traces_and_previous_chain() {
    assert_eq!(compile_and_run(THROWABLE_TRACE_FIXTURE), THROWABLE_TRACE_EXPECTED);
}

/// A trace is program output, so inlining a small raising callee must not drop its frame.
#[test]
fn test_throwable_traces_do_not_depend_on_ir_optimization() {
    let out = without_ir_opt(|| compile_and_run(THROWABLE_TRACE_FIXTURE));
    assert_eq!(out, THROWABLE_TRACE_EXPECTED);
}

/// Turning tail recursion into a loop must not collapse the levels a trace lists, while
/// recursion that cannot raise still runs in constant stack space.
#[test]
fn test_throwable_traces_list_every_level_of_tail_recursion() {
    let out = compile_and_run(
        r#"<?php
function leaf(int $n): int { if ($n > 0) { throw new Exception("leaf"); } return 1; }
function level(int $n, int $acc): int { if ($n === 0) { return leaf($acc); } return level($n - 1, $acc + 1); }
function even(int $n): bool { if ($n === 0) { return true; } return odd($n - 1); }
function odd(int $n): bool { if ($n === 0) { return false; } return even($n - 1); }
try { level(2, $argc); } catch (Exception $e) { echo str_replace(__FILE__, "F", (string) $e), "\n"; }
echo even(3000000 + $argc) ? "even" : "odd";
"#,
    );
    assert_eq!(
        out,
        "Exception: leaf in F:2\n\
         Stack trace:\n\
         #0 F(3): leaf(3)\n\
         #1 F(3): level(0, 3)\n\
         #2 F(3): level(1, 2)\n\
         #3 F(6): level(2, 1)\n\
         #4 {main}\n\
         odd"
    );
}

/// A discarded string conversion still runs a user `__toString()`, whose writes, output and
/// exceptions are visible to the code around it. `strlen()` used to be dropped as a pure call.
#[test]
fn test_strlen_runs_to_string_side_effects() {
    let out = compile_and_run(
        r#"<?php
$g = 1;
class Counter { public int $p = 0; public function __toString(): string { global $g; $g++; $this->p++; echo "[ts]"; return str_repeat("x", $g); } }
class Thrower { public function __toString(): string { throw new DomainException("no text"); } }
function around(Counter $c): string { global $g; $before = $g + $c->p; $length = strlen($c); return $before . "," . ($g + $c->p) . "," . $length; }
function boxed(mixed $value): void { strlen($value); }
$c = new Counter();
echo around($c), "|";
strlen($c); echo $g, "|";
boxed($c); echo $g, "|";
(string) $c; echo $g, "|";
echo strlen($c) + strlen($c), "|";
try { strlen(new Thrower()); echo "missed"; } catch (DomainException $e) { echo $e->getMessage(), "|"; }
try { boxed(new Thrower()); echo "missed"; } catch (DomainException $e) { echo $e->getMessage(); }
"#,
    );
    assert_eq!(out, "[ts]1,3,2|[ts]3|[ts]4|[ts]5|[ts][ts]13|no text|no text");
}

/// A user method may be called `__elephc...`: only the compiler's own helpers leave a trace. A
/// throwing `__toString()` is listed with the line that converted the object.
#[test]
fn test_throwable_traces_keep_user_frames_around_string_conversions() {
    let out = compile_and_run(
        r#"<?php
class User { public function __elephcCustom(): void { throw new Exception("user"); } }
class Thrower { public function __toString(): string { throw new Exception("text"); } }
final class Reader {
    public function length(Thrower $t): int {
        return strlen($t);
    }
    public function cast(Thrower $t): string {
        return (string) $t;
    }
}
function user(): void { (new User())->__elephcCustom(); }
function length(): int { return (new Reader())->length(new Thrower()); }
function cast(): string { return (new Reader())->cast(new Thrower()); }
try { user(); } catch (Exception $e) { echo str_replace(__FILE__, "F", $e->getTraceAsString()), "\n"; }
try { length(); } catch (Exception $e) { echo str_replace(__FILE__, "F", $e->getTraceAsString()), "\n"; }
try { cast(); } catch (Exception $e) { echo str_replace(__FILE__, "F", $e->getTraceAsString()), "\n"; }
"#,
    );
    assert_eq!(
        out,
        "#0 F(12): User->__elephcCustom()\n\
         #1 F(15): user()\n\
         #2 {main}\n\
         #0 F(6): Thrower->__toString()\n\
         #1 F(13): Reader->length(Object(Thrower))\n\
         #2 F(16): length()\n\
         #3 {main}\n\
         #0 F(9): Thrower->__toString()\n\
         #1 F(14): Reader->cast(Object(Thrower))\n\
         #2 F(17): cast()\n\
         #3 {main}\n"
    );
}

/// Rendered strings, recorded traces and previous links are all released: repeated conversions
/// in every context leave a clean heap, for compact, extended and overriding classes and for an
/// exception that is part of a collected cycle.
#[test]
fn test_throwable_string_conversions_balance_ownership() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Extended extends Exception { public $self = null; }
class Loud extends Exception { public function __toString(): string { return "loud" . $this->getMessage(); } }
function by_mixed(mixed $v): int { ob_start(); echo $v; $s = "<$v>"; return strlen(ob_get_clean()) + strlen($s); }
function by_stringable(Stringable $v): int { $s = (string) $v; return strlen($s) + strlen($v); }
function make(string $m, array $a, ?Throwable $p): Exception { return new Extended($m . count($a), 1, $p); }
function exercise(int $i): int {
    $previous = new RuntimeException("p" . $i);
    $total = 0;
    foreach ([$previous, make("m" . $i, [$i, "x"], $previous), new Loud("l" . $i)] as $e) {
        $total += by_mixed($e) + by_stringable($e) + strlen($e->getTraceAsString());
        $total += strlen(sprintf("%s", $e)) + strlen($e->__toString());
    }
    $cycle = new Extended("cycle");
    $cycle->self = $cycle;
    try { throw $cycle; } catch (Exception $caught) { $total += strlen($caught); }
    return $total;
}
function run(): void {
    $first = exercise(1);
    for ($i = 2; $i < 9; $i++) { if (exercise($i) !== $first) { echo "unstable "; } }
    echo $first > 0 ? "ok" : "empty";
}
run();
gc_collect_cycles();
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "ok", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// An exception created outside every function records only `#0 {main}` and owns no trace cell.
#[test]
fn test_throwable_created_at_top_level_leaves_a_clean_heap() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Extended extends Exception { public int $extra = 1; }
$e = new Exception("a");
$x = new Extended("b", 2, $e);
echo $e->getTraceAsString(), "|", substr_count((string) $x, "{main}");
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "#0 {main}|2", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A destructor run by a returning function creates an exception after that function's locals
/// started to be released: as in PHP, the trace lists the destructor and not the function.
#[test]
fn test_throwable_created_by_a_destructor_during_function_exit() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Closer {
    public function __destruct() {
        try { throw new Exception("closing"); }
        catch (Exception $e) { echo substr_count((string) $e, "\n"), ";"; }
    }
}
function work(string $s, array $a): int { $c = new Closer(); $q = $s . "x"; return strlen($q) + count($a); }
echo work(str_repeat("ab", $argc + 2), [$argc, "z"]);
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "3;9", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `eval()` code converts native exceptions through the same runtime text, in echo, method-call
/// and trace form, and receives overrides from native subclasses.
#[test]
fn test_throwable_string_conversion_from_eval() {
    let out = compile_and_run(
        r#"<?php
class Loud extends Exception { public function __toString(): string { return "loud"; } }
function native(): Exception { return new RuntimeException("n", 1, new Exception("p")); }
$code = $argc > 0 ? '$e = native(); $s = (string) $e; echo strlen($s) > 0 ? "cast " : "EMPTY ";
echo $s === $e->__toString() ? "same " : "DIFF ";
echo strpos($s, "RuntimeException: n in ") > 0 ? "chain " : "NO-CHAIN ";
echo substr($e->getTraceAsString(), -6), " ", new Loud("x"), "\n";' : '';
eval($code);
"#,
    );
    assert_eq!(out, "cast same chain {main} loud\n");
}

/// A trace lists variadic arguments as PHP does: by value, through the caller's references,
/// and with the names of the ones passed by name.
#[test]
fn test_throwable_trace_lists_variadic_arguments() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Holder { public ?int $value = null; public ?string $text = "str"; }
function other(&...$items): void { echo "unexpected"; }
function first(string $trace): string {
    $line = explode("\n", $trace)[0];
    return substr($line, strpos($line, ": ") + 2) . "\n";
}
function show(&...$items): void {
    try { throw new Exception("x"); } catch (Exception $e) { echo first($e->getTraceAsString()); }
}
function vals(...$items): void {
    try { throw new Exception("x"); } catch (Exception $e) { echo first($e->getTraceAsString()); }
}
function mix(int $a, ...$items): void {
    try { throw new Exception("x"); } catch (Exception $e) { echo first($e->getTraceAsString()); }
}
function floats(float ...$items): void {
    try { throw new Exception("x"); } catch (Exception $e) { echo first($e->getTraceAsString()); }
}
function bools(bool ...$items): void {
    try { throw new Exception("x"); } catch (Exception $e) { echo first($e->getTraceAsString()); }
}
function hidden(#[SensitiveParameter] ...$items): void {
    try { throw new Exception("x"); } catch (Exception $e) { echo first($e->getTraceAsString()); }
}
function run(int $argc): void {
    $h = new Holder(); $v =& $h->value; $s =& $h->text;
    $t = $argc > 0 ? 'show' : 'other';
    $t($v); $v = 7; $t($v); $t($v, $s); $t(last: $v); $t($v, last: $s);
    $i = 3; $z = "zz"; show($i); show($i, $z);
    vals(1, 2); vals("a", x: 3); mix(1, 2, y: "s");
    $a = ["k" => 1, "j" => "s"]; vals(...$a);
    $u = 'vals'; $u(1, z: [1]);
    floats(1.5, 2.0); bools(true, false); hidden("secret", key: "secret");
}
run($argc);
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        "show(NULL)\nshow(7)\nshow(7, 'str')\nshow(last: 7)\nshow(7, last: 'str')\n\
         show(3)\nshow(3, 'zz')\nvals(1, 2)\nvals('a', x: 3)\nmix(1, 2, y: 's')\n\
         vals(k: 1, j: 's')\nvals(1, z: Array)\nfloats(1.5, 2.0)\n\
         bools(true, false)\nhidden(Object(SensitiveParameterValue), \
         key: 'secret')\n",
        "{}",
        out.stderr
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `FiberError`s raised by the runtime are complete exceptions: code, previous, trace and text
/// are readable and their storage is released.
#[test]
fn test_runtime_fiber_errors_are_complete_throwables() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function raise(): void {
    $fiber = new Fiber(function (): void { Fiber::suspend(1); });
    $fiber->start();
    try { $fiber->start(); } catch (FiberError $e) {
        echo $e->getCode(), $e->getPrevious() === null ? "|none|" : "|some|";
        echo substr($e->getTraceAsString(), -6), "|", strpos((string) $e, "FiberError: Cannot start") === 0 ? "text" : "bad";
    }
    $fiber->resume();
}
for ($i = 0; $i < 3; $i++) { raise(); echo "\n"; }
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "0|none|{main}|text\n".repeat(3), "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A destructor that throws while a `catch` clause binds its exception still runs the `finally`
/// of that `try`, whether it retires the caught exception or the variable's previous value.
#[test]
fn test_throwing_destructor_while_binding_a_catch_runs_finally() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Bomb extends Exception { public function __destruct() { echo "[d]"; throw new LogicException("boom"); } }
function unbound(): void { try { throw new Bomb("a"); } catch (Bomb) { echo "body "; } finally { echo "finally "; } echo "after "; }
function returning(): string { try { throw new Bomb("b"); } catch (Bomb) { return "body "; } finally { echo "finally "; } }
function sibling(): void { try { throw new Bomb("c"); } catch (Bomb) { echo "body "; } catch (LogicException) { echo "sibling "; } finally { echo "finally "; } }
function replaced(): void { $x = new Bomb("d"); try { throw new Exception("e"); } catch (Exception $x) { echo "body "; } finally { echo "finally ", $x->getMessage(), " "; } }
function plain(): void { try { throw new Bomb("f"); } catch (Bomb) { echo "body "; } echo "after "; }
foreach (['unbound', 'returning', 'sibling', 'replaced', 'plain'] as $f) {
    try { $f(); echo "missed"; } catch (LogicException $e) { echo "outer:", $e->getMessage(), "\n"; }
}
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        "[d]finally outer:boom\n[d]finally outer:boom\n[d]finally outer:boom\n\
         [d]finally e outer:boom\n[d]outer:boom\n",
        "{}",
        out.stderr
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A trace read only through a callable lists the same frames as one read by a direct call,
/// including those of a small method the optimizer would otherwise inline.
#[test]
fn test_trace_read_through_a_callable_keeps_every_frame() {
    let out = compile_and_run(
        r#"<?php
final class Guard { public function check(int $n): int { if ($n > 0) { throw new OverflowException("x"); } return $n; } }
function run(Guard $g, int $n): int { return $g->check($n); }
function text(Exception $e): string { $f = $e->__toString(...); return $f(); }
try { echo run(new Guard(), $argc); } catch (Exception $e) {
    $s = text($e);
    echo str_replace(__FILE__, "F", $s);
}
"#,
    );
    assert_eq!(
        out,
        "OverflowException: x in F:2\nStack trace:\n#0 F(3): Guard->check(1)\n\
         #1 F(5): run(Object(Guard), 1)\n#2 {main}"
    );
}

/// Calls that print a formatted exception, or hand it to a builtin callback, read its trace too:
/// the function that forwards to the throwing one stays listed.
#[test]
fn test_trace_read_through_printed_formats_keeps_every_frame_bundle() {
    let expected = "LogicException: g in F:2\nStack trace:\n#0 F(3): guard(1)\n#1 F(4): tail(1)\n#2 {main}";
    for show in [
        "printf('%s', $e);",
        "vprintf('%s', [$e]);",
        "fprintf(STDOUT, '%s', $e);",
        "vfprintf(STDOUT, '%s', [$e]);",
        "call_user_func('printf', '%s', $e);",
        "print_r(array_map('strval', [$e])[0]);",
    ] {
        // Printed text cannot be rewritten, so the path is cut from the captured output.
        let out = compile_and_run(&format!(
            r#"<?php
function guard(int $n): int {{ if ($n > 0) {{ throw new LogicException("g"); }} return $n + 1; }}
function tail(int $n): int {{ return guard($n); }}
try {{ echo tail($argc); }} catch (Exception $e) {{ echo __FILE__, "|"; {show} }}
"#
        ));
        let (file, text) = out.split_once('|').expect("the program prints its path first");
        assert_eq!(text.replace(file, "F"), expected, "{show}");
    }
}

/// An exception caught without a variable is destroyed before the catch body runs.
#[test]
fn test_catch_without_variable_releases_the_exception_first() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Noisy extends Exception { public function __destruct() { echo "[d]"; } }
function run(): void { try { throw new Noisy("a"); } catch (Noisy) { echo "in "; } echo "after "; }
for ($i = 0; $i < 2; $i++) { run(); }
try { throw new Noisy("b"); } catch (Noisy) { echo "in "; }
echo "end";
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "[d]in after [d]in after [d]in end", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A `mixed` thrown value defers to PHP's runtime throw contract instead of a compile
/// error: php-src compiles `throw <expr>` on any expression and raises `Error: Can only
/// throw objects` for a non-object or `Error: Cannot throw objects that do not implement
/// Throwable` for an object without the interface (verified against php-cli 8.5.10).
/// Covers the flow-php vendor shapes — a `mixed` parameter, a `!== null`-narrowed
/// variable, an array element, and a throw expression — and asserts the invalid boxes are
/// released before the Error is raised.
#[test]
fn test_mixed_throw_defers_to_runtime_php_diagnostics() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class DeferredPlain {}
class DeferredException extends Exception {}
function show(string $label, callable $fn): void {
    try { $fn(); echo "$label:no-throw\n"; }
    catch (Throwable $e) { echo $label, ":", get_class($e), ":", $e->getMessage(), "\n"; }
}
function throwMixed(mixed $v) { throw $v; }
function throwNarrowed(mixed $v) { if ($v !== null) { throw $v; } echo "narrowed:null\n"; }
function throwElement(array $arr) { throw $arr[0]; }
function throwExpr(mixed $v) { return true ? throw $v : null; }
foreach (['exc' => new DeferredException('boom'), 'plain' => new DeferredPlain(),
          'str' => 's', 'int' => 42, 'float' => 1.5, 'true' => true, 'null' => null,
          'arr' => [1]] as $name => $value) {
    show("mixed/$name", fn() => throwMixed($value));
    show("narrowed/$name", fn() => throwNarrowed($value));
    show("expr/$name", fn() => throwExpr($value));
}
show("element/exc", fn() => throwElement([new DeferredException('ae')]));
show("element/plain", fn() => throwElement([new DeferredPlain()]));
show("element/str", fn() => throwElement(['x']));
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        r#"mixed/exc:DeferredException:boom
narrowed/exc:DeferredException:boom
expr/exc:DeferredException:boom
mixed/plain:Error:Cannot throw objects that do not implement Throwable
narrowed/plain:Error:Cannot throw objects that do not implement Throwable
expr/plain:Error:Cannot throw objects that do not implement Throwable
mixed/str:Error:Can only throw objects
narrowed/str:Error:Can only throw objects
expr/str:Error:Can only throw objects
mixed/int:Error:Can only throw objects
narrowed/int:Error:Can only throw objects
expr/int:Error:Can only throw objects
mixed/float:Error:Can only throw objects
narrowed/float:Error:Can only throw objects
expr/float:Error:Can only throw objects
mixed/true:Error:Can only throw objects
narrowed/true:Error:Can only throw objects
expr/true:Error:Can only throw objects
mixed/null:Error:Can only throw objects
narrowed:null
narrowed/null:no-throw
expr/null:Error:Can only throw objects
mixed/arr:Error:Can only throw objects
narrowed/arr:Error:Can only throw objects
expr/arr:Error:Can only throw objects
element/exc:DeferredException:ae
element/plain:Error:Cannot throw objects that do not implement Throwable
element/str:Error:Can only throw objects
"#,
        "{}",
        out.stderr
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A boxed union thrown value dispatches on the runtime class like php-src: unions of
/// Throwable classes throw the actual instance (static-method, instance-method, ternary
/// and coalesce shapes), a scalar union raises `Can only throw objects` per value, and a
/// nullable object raises the diagnostic matching its runtime value.
#[test]
fn test_boxed_union_throw_dispatches_on_runtime_value() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class UnionA extends Exception {}
class UnionB extends RuntimeException {}
class UnionPlain {}
function show(string $label, callable $fn): void {
    try { $fn(); echo "$label:no-throw\n"; }
    catch (Throwable $e) { echo $label, ":", get_class($e), ":", $e->getMessage(), "\n"; }
}
function pickStatic(bool $b): UnionA|UnionB { return $b ? new UnionA('sa') : new UnionB('sb'); }
function throwStatic(bool $b) { throw pickStatic($b); }
class Picker { public function pick(bool $b): UnionA|UnionB { return $b ? new UnionA('ia') : new UnionB('ib'); } }
function throwInstance(Picker $p, bool $b) { throw $p->pick($b); }
function throwTernary(bool $b) { throw $b ? new UnionA('ta') : new UnionB('tb'); }
function throwCoalesce(?UnionA $e) { return $e ?? throw new UnionB('cb'); }
function throwScalarUnion(int|string $x) { throw $x; }
function throwNullableObject(?UnionPlain $x) { throw $x; }
function throwNullableThrowable(?UnionA $x) { throw $x; }
show("static/a", fn() => throwStatic(true));
show("static/b", fn() => throwStatic(false));
show("instance/a", fn() => throwInstance(new Picker(), true));
show("instance/b", fn() => throwInstance(new Picker(), false));
show("ternary/a", fn() => throwTernary(true));
show("ternary/b", fn() => throwTernary(false));
show("coalesce/null", fn() => throwCoalesce(null));
show("coalesce/set", fn() => throwCoalesce(new UnionA('kept')));
show("scalar/int", fn() => throwScalarUnion(42));
show("scalar/string", fn() => throwScalarUnion('s'));
show("nullable/null", fn() => throwNullableObject(null));
show("nullable/plain", fn() => throwNullableObject(new UnionPlain()));
show("nullable-throwable/null", fn() => throwNullableThrowable(null));
show("nullable-throwable/obj", fn() => throwNullableThrowable(new UnionA('na')));
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        r#"static/a:UnionA:sa
static/b:UnionB:sb
instance/a:UnionA:ia
instance/b:UnionB:ib
ternary/a:UnionA:ta
ternary/b:UnionB:tb
coalesce/null:UnionB:cb
coalesce/set:no-throw
scalar/int:Error:Can only throw objects
scalar/string:Error:Can only throw objects
nullable/null:Error:Can only throw objects
nullable/plain:Error:Cannot throw objects that do not implement Throwable
nullable-throwable/null:Error:Can only throw objects
nullable-throwable/obj:UnionA:na
"#,
        "{}",
        out.stderr
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A thrown value boxed as a runtime Closure (tag 10) raises php-src's non-Throwable
/// diagnostic, not the non-object one: php-src sees a Closure object, which is final and
/// implements nothing. Covers a closure literal, a first-class callable, a
/// `Closure::fromCallable` result, and closures stored through arrays and properties,
/// alongside the string/array callables and invokable objects that keep their native
/// diagnostics (verified against php-cli 8.5.10).
#[test]
fn test_mixed_throw_closure_box_raises_non_throwable_diagnostic() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class ClosurePlain { public function __invoke() { return 1; } }
class ClosureThrowable extends Exception { public function __invoke() { return 1; } }
function show(string $label, callable $fn): void {
    try { $fn(); echo "$label:no-throw\n"; }
    catch (Throwable $e) { echo $label, ":", get_class($e), ":", $e->getMessage(), "\n"; }
}
function throwMixed(mixed $v) { throw $v; }
function throwCallable(callable $c) { throw $c; }
// Stored values reach the throw through a `mixed` boundary: an array read of callable-typed
// elements yields a raw `Callable` descriptor representation that the throw lowering cannot
// honor (the checker refuses that direct shape), while the `mixed` parameter boxes the value
// into the tag-dispatched cell this test exercises.
function throwStored(callable $c) { $arr = [$c]; throwMixed($arr[0]); }
show("literal", fn() => throwMixed(function () {}));
show("first-class", fn() => throwMixed(strlen(...)));
show("from-callable", fn() => throwMixed(Closure::fromCallable('strlen')));
show("from-callable-invokable", fn() => throwMixed(Closure::fromCallable(new ClosurePlain())));
show("callable-param-closure", fn() => throwCallable(function () {}));
show("stored-closure", fn() => throwStored(function () {}));
show("string", fn() => throwMixed('strlen'));
show("array-callable", fn() => throwMixed([new ClosurePlain(), '__invoke']));
show("callable-param-string", fn() => throwCallable('strlen'));
show("stored-string", fn() => throwStored('strlen'));
show("invokable-plain", fn() => throwMixed(new ClosurePlain()));
show("invokable-throwable", fn() => throwMixed(new ClosureThrowable('it')));
show("callable-param-invokable-throwable", fn() => throwCallable(new ClosureThrowable('ct')));
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        r#"literal:Error:Cannot throw objects that do not implement Throwable
first-class:Error:Cannot throw objects that do not implement Throwable
from-callable:Error:Cannot throw objects that do not implement Throwable
from-callable-invokable:Error:Cannot throw objects that do not implement Throwable
callable-param-closure:Error:Cannot throw objects that do not implement Throwable
stored-closure:Error:Cannot throw objects that do not implement Throwable
string:Error:Can only throw objects
array-callable:Error:Can only throw objects
callable-param-string:Error:Can only throw objects
stored-string:Error:Can only throw objects
invokable-plain:Error:Cannot throw objects that do not implement Throwable
invokable-throwable:ClosureThrowable:it
callable-param-invokable-throwable:ClosureThrowable:ct
"#,
        "{}",
        out.stderr
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
