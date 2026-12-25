//! Purpose:
//! Integration or regression tests for end-to-end codegen coverage of object nullable object dispatch, including method call on nullable object parameter, property access on nullable object parameter, and nullable object property round trip through typed field.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP fixtures compile to native binaries while malformed or fatal cases assert captured failures.

use super::*;

/// A boxed nullable instance crosses a bare object boundary, while null gets the PHP type label.
#[test]
fn test_nullable_to_bare_object_argument_checks_the_runtime_tag() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class BareObjectArgumentNode {}
function acceptBareObjectArgument(object $node): string { return get_class($node); }
function passBareObjectArgument(mixed $node): string { return acceptBareObjectArgument($node); }
echo passBareObjectArgument(new BareObjectArgumentNode()), '|';
try { passBareObjectArgument(null); }
catch (TypeError $error) { echo explode(', called in ', $error->getMessage())[0]; }
unset($error);
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "BareObjectArgumentNode|acceptBareObjectArgument(): Argument #1 ($node) must be of type object, null given");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A procedural wrapper preserves a typed boolean property store fed by a mixed cast.
#[test]
fn test_wrapped_mixed_bool_property_assignment_persists() {
    let out = compile_and_run(r#"<?php
class WrappedBoolProperty {
    public bool $flag = false;
    public function set(mixed $value): bool { $this->flag = (bool) $value; return true; }
    public function read(): bool { return $this->flag; }
}
function setWrappedBoolProperty(WrappedBoolProperty $target, mixed $value): bool {
    return $target->set($value);
}
$target = new WrappedBoolProperty();
echo (int)$target->read(), ':';
setWrappedBoolProperty($target, 1); echo (int)$target->read(), ':';
setWrappedBoolProperty($target, 0); echo (int)$target->read();
"#);
    assert_eq!(out, "0:1:0");
}

/// Tests that a method call on a `?Holder` parameter dispatches correctly
/// when the receiver is non-null. Verifies the codegen unboxes the boxed
/// mixed cell to recover the concrete object pointer before reading the
/// class id and vtable.
/// Regression: nullable parameters were previously treated as opaque mixed
/// without unboxing to the concrete type.
#[test]
fn test_method_call_on_nullable_object_parameter() {
    // Calling a method through a `?Foo` parameter must dispatch to the
    // declared class — the runtime representation is a boxed mixed cell,
    // and the codegen now unboxes it to recover the concrete object
    // pointer before reading the class id.
    let out = compile_and_run(
        r#"<?php
class Holder {
    public string $msg;
    public function __construct(string $m) { $this->msg = $m; }
    public function getMsg(): string { return $this->msg; }
}
function deliver(?Holder $h): void {
    if ($h instanceof Holder) {
        echo $h->getMsg();
    }
}
deliver(new Holder("ok"));
"#,
    );
    assert_eq!(out, "ok");
}

/// Tests that a property read on a `?Holder` parameter returns the correct
/// value when the receiver is non-null. Verifies unboxing and property load
/// through a nullable parameter type.
#[test]
fn test_property_access_on_nullable_object_parameter() {
    let out = compile_and_run(
        r#"<?php
class Holder {
    public string $msg = "default";
    public function __construct(string $m) { $this->msg = $m; }
}
function read(?Holder $h): void {
    if ($h instanceof Holder) {
        echo $h->msg;
    }
}
read(new Holder("hi"));
"#,
    );
    assert_eq!(out, "hi");
}

/// Tests storing a `?Holder` through a setter and reading it back via a
/// typed `?Holder` field. Verifies both the write path (which must not
/// unbox when storing) and the load path (which must unbox and rebox the
/// mixed cell before method calls can land on the concrete object).
#[test]
fn test_nullable_object_property_round_trip_through_typed_field() {
    // Storing a nullable object into a typed field and reading it back
    // exercises both write and load paths through the boxed
    // representation — the unbox must run on read so subsequent method
    // calls land on the real object.
    let out = compile_and_run(
        r#"<?php
class Holder {
    public string $msg;
    public function __construct(string $m) { $this->msg = $m; }
    public function getMsg(): string { return $this->msg; }
}
class Box {
    public ?Holder $h = null;
    public function setIt(?Holder $h): void { $this->h = $h; }
}
$b = new Box();
$b->setIt(new Holder("via-box"));
if ($b->h instanceof Holder) {
    echo $b->h->getMsg();
}
"#,
    );
    assert_eq!(out, "via-box");
}

/// Tests `?->{expr}?->prop` nullsafe dynamic property chain with a declared
/// property. Verifies that the dynamic property name expression is evaluated
/// even when the receiver is non-null and the chain short-circuits to null
/// only when a link in the chain is null.
#[test]
fn test_nullsafe_dynamic_property_chain_reads_declared_property() {
    let out = compile_and_run(
        r#"<?php
class Box {
    public ?Box $next = null;
    public int $v;
    public function __construct(int $v) { $this->v = $v; }
}
$name = "next";
$a = new Box(1);
$a->next = new Box(2);
echo $a?->{$name}?->v;
"#,
    );
    assert_eq!(out, "2");
}

/// Tests that a nullsafe chain with a null receiver skips evaluation of
/// the property name expression. Verifies short-circuit semantics: only the
/// receiver is checked for null before the chain terminates, and the
/// dynamic property name expression must not be evaluated.
#[test]
fn test_nullsafe_dynamic_property_skips_name_expression_on_null_receiver() {
    let out = compile_and_run(
        r#"<?php
function property_name(): string {
    echo "name-evaluated";
    return "next";
}
class Box {
    public ?Box $next = null;
    public int $v = 1;
}
$a = null;
echo $a?->{property_name()}?->v ?? "fallback";
"#,
    );
    assert_eq!(out, "fallback");
}

/// Regression test: method call on a `?Foo` receiver previously returned the
/// boxed-mixed tag word instead of the method's return value. Uses strlen
/// on the returned string to verify payload bytes are correct and not
/// corrupted by a missing unbox.
#[test]
fn test_nullable_object_method_call_returns_correct_string_length() {
    // Regression for the bug where a method call on a `?Foo` receiver
    // returned the boxed-mixed tag word instead of the method's return
    // value. Asserting strlen of the returned string verifies that the
    // payload bytes match exactly.
    let out = compile_and_run(
        r#"<?php
class Tag {
    public string $name;
    public function __construct(string $n) { $this->name = $n; }
    public function getName(): string { return $this->name; }
}
function show(?Tag $t): void {
    if ($t instanceof Tag) {
        $name = $t->getName();
        echo strlen($name);
        echo ":";
        echo $name;
    }
}
show(new Tag("Europe/Paris"));
"#,
    );
    assert_eq!(out, "12:Europe/Paris");
}

/// Tests two chained method calls on a `?Inner` value returned from a
/// method on `?Outer`. Verifies that both calls unbox correctly and that
/// the chain dispatches to the concrete types at each step.
#[test]
fn test_nullable_object_chain_method_calls() {
    // Two chained method calls on a `?Foo` value — both must unbox.
    let out = compile_and_run(
        r#"<?php
class Inner {
    public string $value;
    public function __construct(string $v) { $this->value = $v; }
    public function get(): string { return $this->value; }
}
class Outer {
    public ?Inner $inner = null;
    public function __construct(?Inner $i) { $this->inner = $i; }
    public function getInner(): ?Inner { return $this->inner; }
}
$o = new Outer(new Inner("nested"));
echo $o->getInner()->get();
"#,
    );
    assert_eq!(out, "nested");
}

/// Tests that a chain of method calls where an intermediate receiver is
/// null produces a fatal "Call to a member function on null" error and
/// does not panic or produce wrong output.
#[test]
fn test_nullable_object_chain_method_call_on_null_receiver_is_fatal() {
    let err = compile_and_run_expect_failure(
        r#"<?php
class Inner {
    public function get(): string { return "never"; }
}
class Outer {
    public ?Inner $inner = null;
    public function getInner(): ?Inner { return $this->inner; }
}
$o = new Outer();
echo $o->getInner()->get();
"#,
    );
    assert!(
        err.contains("Call to a member function get() on null"),
        "{err}"
    );
}

/// Tests that when a chain method call receiver is null, argument evaluation
/// is skipped entirely. Verifies the compiler does not evaluate arguments
/// before the null check fatal — PHP semantics require arguments are not
/// evaluated when the receiver is null.
#[test]
fn test_nullable_object_null_receiver_fatal_skips_arguments() {
    let err = compile_and_run_expect_failure(
        r#"<?php
function noisy(): string {
    file_get_contents("missing-nullable-method-arg.txt");
    return "unused";
}
class Inner {
    public function get(string $unused): string { return "never"; }
}
class Outer {
    public ?Inner $inner = null;
    public function getInner(): ?Inner { return $this->inner; }
}
$o = new Outer();
echo $o->getInner()->get(noisy());
"#,
    );
    assert!(
        err.contains("Call to a member function get() on null"),
        "{err}"
    );
    assert!(
        !err.contains("file_get_contents"),
        "argument side effect ran before nullable receiver fatal: {err}"
    );
}

/// Reading a property on a null `?Holder` receiver under `??` yields the fallback and emits
/// NOTHING. `??` suppresses the "Attempt to read property on null" warning — `php -n` prints
/// `fallback` on stdout and leaves stderr empty for this exact program.
///
/// This test used to assert the warning WAS emitted, which is what elephc did and what PHP does
/// not. It was written from the implementation rather than from the language, so the fix that
/// made the two agree turned it red. The warning-on-a-plain-read case is the test below, which
/// is where that assertion belongs.
#[test]
fn test_nullable_object_property_access_on_null_receiver_coalesces_without_warning() {
    let out = compile_and_run_capture(
        r#"<?php
class Holder {
    public string $msg = "unused";
}
function read(?Holder $h): void {
    echo $h->msg ?? "fallback";
}
read(null);
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "fallback");
    assert_eq!(out.stderr, "", "`??` must suppress the property-on-null warning");
}

/// The companion, and the one that keeps the warning honest: a PLAIN read of a property on a
/// null receiver — no `??` anywhere — warns and yields null, exactly as `php -n` does.
#[test]
fn test_nullable_object_property_access_on_null_receiver_warns_without_coalesce() {
    let out = compile_and_run_capture(
        r#"<?php
class Holder {
    public string $msg = "unused";
}
function read(?Holder $h): void {
    echo "[", $h->msg, "]";
}
read(null);
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "[]");
    assert!(
        out.stderr.contains("Warning: Attempt to read property \"msg\" on null"),
        "{}",
        out.stderr
    );
}

/// The property-on-null warning names the line of the read, not the caller's line (#2958).
#[test]
fn test_nullable_property_on_null_warning_reports_read_line() {
    let out = compile_and_run_capture(
        r#"<?php
class C { public int $n = 1; }
function parameter(?C $c): void { var_dump($c->n); }
parameter(null);
parameter(new C());
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "NULL\nint(1)\n");
    assert!(
        out.stderr.contains("Attempt to read property \"n\" on null in ")
            && out.stderr.contains(" on line 3"),
        "{}",
        out.stderr
    );
    assert!(!out.stderr.contains(" on line 4"), "{}", out.stderr);
}

/// Tests that the error-control @ operator on a null property access
/// suppresses the warning. Verifies that `@$h->msg` on a null receiver
/// produces no warning and falls through to the ?? fallback.
#[test]
fn test_error_control_suppresses_nullable_property_warning() {
    let out = compile_and_run_capture(
        r#"<?php
class Holder {
    public string $msg = "unused";
}
function read(?Holder $h): void {
    echo @$h->msg ?? "fallback";
}
read(null);
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "fallback");
    assert_eq!(out.stderr, "");
}

/// Tests that assigning a property on a non-null `?Holder` receiver executes
/// the write and returns the new value. Verifies both that the rhs function
/// is called (output "rhs|") and that the written value "updated" is echoed.
#[test]
fn test_nullable_object_property_assign_writes_non_null_receiver() {
    let out = compile_and_run(
        r#"<?php
function rhs(): string {
    echo "rhs|";
    return "updated";
}
class Holder {
    public string $msg = "initial";
}
function write(?Holder $h): void {
    $h->msg = rhs();
    echo $h->msg;
}
write(new Holder());
"#,
    );
    assert_eq!(out, "rhs|updated");
}

/// Tests that assigning a property on a null receiver produces a fatal
/// error after the RHS has been evaluated. Verifies: receiver function
/// runs, rhs function runs (but its return is unused), and the uncaught
/// Error is reported after those effects through the common throwable path.
#[test]
fn test_nullable_object_property_assign_on_null_receiver_fatals_after_rhs() {
    let out = compile_and_run_capture_raw(
        r#"<?php
function receiver(): ?Holder {
    echo "receiver|";
    return null;
}
function rhs(): string {
    echo "rhs|";
    return "unused";
}
class Holder {
    public string $msg = "initial";
}
receiver()->msg = rhs();
echo "after";
"#,
    );
    assert!(!out.success, "program unexpectedly succeeded");
    assert_eq!(out.stdout.split_once("\nFatal error:").unwrap().0, "receiver|rhs|");
    assert!(out.stdout.contains("Uncaught Error: Attempt to assign property \"msg\" on null"),
        "{}", out.stdout);
    assert!(!out.stdout.contains("after"), "the rejected write must terminate execution");
    assert_eq!(out.stderr, "");
}

/// A nullable parameter write raises a catchable Error and retires its unused string RHS.
#[test]
fn test_nullable_object_property_assign_on_null_receiver_is_catchable() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class Holder { public string $msg = ''; }
function write(?Holder $holder): void { $holder->msg = str_repeat('x', 24); }
for ($i = 0; $i < 8; $i++) {
    try { write(null); echo 'bad'; }
    catch (Error $error) { echo $error->getMessage(), '|'; }
}
echo 'after';
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout,
        format!("{}after", "Attempt to assign property \"msg\" on null|".repeat(8)));
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A real null after a nullsafe segment throws catchable Error before method arguments.
#[test]
fn test_nullsafe_mixed_child_method_error_is_catchable() {
    let out = compile_and_run(r#"<?php
class MixedChildHolder { public mixed $child = null; }
function noisyMixedChildArgument(): int { echo 'argument|'; return 1; }
$holder = new MixedChildHolder();
try { $holder?->child->run(noisyMixedChildArgument()); }
catch (Error $error) { echo $error->getMessage(), '|'; }
finally { echo 'finally|'; }
echo 'after';
"#);
    assert_eq!(out, "Call to a member function run() on null|finally|after");
}

/// A method call on a receiver the compiler knows is null panicked EIR lowering as soon as the
/// call was part of a larger expression. PHP throws a catchable `Error` before the arguments run.
#[test]
fn test_method_call_on_definite_null_inside_larger_expressions_throws() {
    let out = compile_and_run(
        r#"<?php
class DefiniteNullA { public $q = 1; function m(...$a): mixed { return [[1]]; } }
class DefiniteNullBox { public $error; }
function definiteNullAttempt(callable $probe): void {
    try { $probe(); echo "none|"; }
    catch (Error $e) { echo get_class($e), ":", $e->getMessage(), "|"; }
}
function definiteNullArray(array $value): array { return $value; }
function definiteNullSide(): int { echo "SIDE"; return 1; }
definiteNullAttempt(function () { $b = new DefiniteNullBox; $e = new DefiniteNullA; $e = $b->error; echo $e->m()[0]; });
definiteNullAttempt(function () { $b = new DefiniteNullBox; $e = new DefiniteNullA; $e = $b->error; echo 1 + $e->m(definiteNullSide()); });
definiteNullAttempt(function () { $b = new DefiniteNullBox; $e = new DefiniteNullA; $e = $b->error; echo strlen($e->m()); });
definiteNullAttempt(function () { $b = new DefiniteNullBox; $e = new DefiniteNullA; $e = $b->error; definiteNullArray($e->m()); });
definiteNullAttempt(function () { $b = new DefiniteNullBox; $e = new DefiniteNullA; $e = $b->error; echo $e->m()->n()->o; });
definiteNullAttempt(function () { $b = new DefiniteNullBox; $e = new DefiniteNullA; $e = $b->error; foreach ($e->m() as $v) { echo $v; } });
definiteNullAttempt(function () { $b = new DefiniteNullBox; $e = new DefiniteNullA; $e = $b->error; $y = $e->m() ?? 5; echo $y; });
definiteNullAttempt(function () { $b = new DefiniteNullBox; $e = new DefiniteNullA; $e = $b->error; while ($e->m()) { echo 1; } });
"#,
    );
    assert_eq!(
        out,
        "Error:Call to a member function m() on null|".repeat(8)
    );
}

/// The top-level form keeps running after the `catch`, and its `finally` still executes.
#[test]
fn test_method_call_on_definite_null_at_top_level_is_catchable() {
    let out = compile_and_run(
        r#"<?php
class TopLevelNullA { function m() { return [[1]]; } }
class TopLevelNullBox { public $error; }
$box = new TopLevelNullBox; $e = new TopLevelNullA; $e = $box->error;
try { echo $e->m()[0]; } catch (Error $x) { echo $x->getMessage(); } finally { echo "|finally"; }
echo "|after";
"#,
    );
    assert_eq!(out, "Call to a member function m() on null|finally|after");
}

/// Left uncaught, the same call ends the program with PHP's fatal error.
#[test]
fn test_uncaught_method_call_on_definite_null_is_fatal() {
    let out = compile_and_run_capture(
        r#"<?php
class UncaughtNullA { function m() { return [[1]]; } }
class UncaughtNullBox { public $error; }
$box = new UncaughtNullBox; $e = new UncaughtNullA; $e = $box->error; echo $e->m()[0];
"#,
    );
    assert!(!out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert!(
        format!("{}{}", out.stdout, out.stderr)
            .contains("Uncaught Error: Call to a member function m() on null"),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
}
