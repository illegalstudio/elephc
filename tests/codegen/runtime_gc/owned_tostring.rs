//! Purpose:
//! Verifies ownership of freshly allocated strings returned by object conversion methods.
//!
//! Called from:
//! - The runtime GC codegen integration suite.
//!
//! Key details:
//! - A runtime repeat count prevents folding the method result into a persistent literal.
//! - Typed casts, direct echo, and boxed echo must each retire the method result once.

use crate::support::compile_and_run_with_heap_debug;

/// Owned __toString results are released after explicit casts and both echo receiver shapes.
#[test]
fn test_owned_tostring_cast_and_echo_heap_balance() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class OwnedStringEmitter {
    private int $copies;
    public function __construct(int $copies) { $this->copies = $copies; }
    public function __toString(): string { return str_repeat('s', $this->copies); }
}
function echoOwnedStringMixed(mixed $value): void { echo $value; }
$object = new OwnedStringEmitter($argc);
echo (string)$object;
echo $object;
echoOwnedStringMixed($object);
$stored = (string)$object;
echo $stored;
unset($stored, $object);
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "ssss");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A `__toString()` that throws while an object is compared with a string releases the box built
/// for the conversion and the boxed operands.
#[test]
fn test_throwing_tostring_comparisons_heap_balance() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class ThrowingText { public function __toString(): string { throw new Exception("ts"); } }
function compareThrowing(): void {
    try { var_dump(new ThrowingText() == "a"); } catch (Exception $e) { echo $e->getMessage(); }
    try { var_dump(new ThrowingText() < "a"); } catch (Exception $e) { echo $e->getMessage(); }
    try { $o = new ThrowingText(); var_dump($o <=> "a"); } catch (Exception $e) { echo $e->getMessage(); }
}
for ($i = 0; $i < 3 + $argc; $i++) { compareThrowing(); }
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "ts".repeat(12));
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A right operand evaluated before a late variable read is released when converting the left
/// object to a string throws, for concatenation and comparisons alike.
#[test]
fn test_throwing_tostring_releases_the_already_evaluated_right_operand() {
    let output = compile_and_run_with_heap_debug(r#"<?php
class Bad { function __toString(): string { throw new Exception("boom;"); } }
function make(): string { echo ""; return str_repeat("x", 100); }
$b = new Bad;
for ($i = 0; $i < 3; $i++) {
    try { echo $b . make(); } catch (Exception $e) { echo $e->getMessage(); }
    try { var_dump($b == make()); } catch (Exception $e) { echo $e->getMessage(); }
    try { var_dump($b <=> make()); } catch (Exception $e) { echo $e->getMessage(); }
}
"#);
    assert!(output.success, "stdout: {}\nstderr: {}", output.stdout, output.stderr);
    assert_eq!(output.stdout, "boom;".repeat(9));
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}
