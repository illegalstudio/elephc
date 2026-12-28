//! Purpose:
//! Checks method receiver leases across argument evaluation and callee exceptions.
//!
//! Called from:
//! - The runtime GC integration suite.
//!
//! Key details:
//! - Temporary receivers retire before catches without consuming a caller's boxed local.
//! - Nullable dispatch shares the ordinary method receiver lifetime.

use crate::support::*;

/// Throwing arguments and callees retire receiver temporaries and owned Mixed projections.
#[test]
fn test_method_receiver_owners_survive_caught_exceptions() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class MethodReceiverOwner {
    public static int $destroyed = 0;
    public function __destruct() { self::$destroyed++; }
    public function fail(int $ignored = 0): void { throw new RuntimeException('callee'); }
}
function methodReceiverArgument(): int { throw new RuntimeException('argument'); }
function invokeBoxedReceiver(mixed $receiver): void {
    if ($receiver instanceof MethodReceiverOwner) {
        try { $receiver->fail(); } catch (RuntimeException $error) { echo 'B'; }
    }
}
function invokeNullableReceiver(?MethodReceiverOwner $receiver): void {
    try { $receiver?->fail(); } catch (RuntimeException $error) { echo 'N'; }
}
function invokeProjectedReceiver(mixed $receiver): void {
    $receiver = new MethodReceiverOwner();
    try { $receiver->fail(); } catch (RuntimeException $error) { echo 'P'; }
}
for ($index = 0; $index < 3; $index++) {
    try { (new MethodReceiverOwner())->fail(); }
    catch (RuntimeException $error) { echo 'T'; }
    try { (new MethodReceiverOwner())->fail(methodReceiverArgument()); }
    catch (RuntimeException $error) { echo 'A'; }
    $kept = new MethodReceiverOwner();
    invokeBoxedReceiver($kept);
    invokeNullableReceiver($kept);
    echo ':', MethodReceiverOwner::$destroyed, ':';
    unset($kept);
    echo MethodReceiverOwner::$destroyed, '|';
}
invokeProjectedReceiver(null);
echo ':', MethodReceiverOwner::$destroyed;
unset($error);
"#);
    assert!(out.success, "stdout={:?}\n{}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "TABN:2:3|TABN:5:6|TABN:8:9|P:10", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Receiver exception guards remain balanced without EIR optimization.
#[test]
fn test_method_receiver_owners_survive_caught_exceptions_no_ir_opt() {
    without_ir_opt(test_method_receiver_owners_survive_caught_exceptions);
}

/// A narrowed `getPrevious()` result used as a method receiver must release the unboxed
/// receiver lease even when the module carries the eval bridge (any dynamic `new $class()`
/// pulls the FFI classes in, enabling the CData receiver guard); otherwise the previous
/// throwable and its message string leak (#3217). Expected output captured from `php -n` 8.5.10.
#[test]
fn test_narrowed_get_previous_receiver_releases_with_dynamic_new() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function line(Throwable $e): void {
    $previous = $e->getPrevious();
    if ($previous !== null) {
        echo $previous->getLine(), "\n";
    }
    echo $e->getPrevious()?->getMessage() ?? "none", "\n";
}
$class = "stdClass";
$object = new $class();
line(new Exception("a", 0, new Error("b")));
line(new Exception("c"));
"#,
    );
    assert!(out.success, "stdout={:?}\n{}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "11\nb\nnone\n", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Same narrowing through a ternary and without EIR optimization.
#[test]
fn test_narrowed_get_previous_receiver_releases_no_ir_opt() {
    without_ir_opt(|| {
        let out = compile_and_run_with_heap_debug(
            r#"<?php
function line(Throwable $e): void {
    $previous = $e->getPrevious();
    $l = $previous === null ? 0 : $previous->getLine();
    echo $l, "\n";
}
$class = "stdClass";
$object = new $class();
line(new Exception("a", 0, new Error("b")));
"#,
        );
        assert!(out.success, "stdout={:?}\n{}", out.stdout, out.stderr);
        assert_eq!(out.stdout, "9\n", "{}", out.stderr);
        assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    });
}
