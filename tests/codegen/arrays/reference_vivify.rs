//! Purpose:
//! Regression tests for reference bindings php vivifies or refuses at run time.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every expectation is verbatim `php -n` (PHP 8.5) output for the same fixture.
//! - `&$items[0]` on a null or undefined `$items` creates the array and the element.
//! - A string offset and a call result are not reference storage: php compiles the statement and
//!   throws when it runs.

use crate::support::compile_and_run_with_heap_debug;

/// Compiles `source`, runs it and asserts php's output and a clean heap.
fn assert_matches_php(source: &str, expected: &str) {
    let output = compile_and_run_with_heap_debug(source);
    assert!(output.success, "stdout={:?}\nstderr={}", output.stdout, output.stderr);
    assert_eq!(output.stdout, expected, "{}", output.stderr);
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// `$t = &$items[0]` and `[&$other[1]]` on undefined arrays create `[0 => null]` and `[1 => null]`.
#[test]
fn test_reference_to_an_element_of_an_undefined_array_matches_php() {
    assert_matches_php(
        r##"<?php
$t = &$items[0];
var_dump($items, $t);
$refs = [&$other[1]];
var_dump($other, $refs);
function f() { $r = [&$loc[0]]; $loc[0] = 9; var_dump($r, $loc); }
f();
"##,
        "array(1) {\n  [0]=>\n  &NULL\n}\nNULL\narray(1) {\n  [1]=>\n  &NULL\n}\narray(1) {\n  [0]=>\n  &NULL\n}\narray(1) {\n  [0]=>\n  &int(9)\n}\narray(1) {\n  [0]=>\n  &int(9)\n}\n",
    );
}

/// A reference to a string offset throws php's Error when it runs.
#[test]
fn test_reference_assignment_to_a_string_offset_matches_php() {
    assert_matches_php(
        r##"<?php
$text = "abc"; $value = "Z";
try { $text[0] = &$value; } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
echo $text, "\n";
"##,
        "Error: Cannot create references to/from string offsets\nabc\n",
    );
}

/// A reference assignment through a call result evaluates the call, then throws.
#[test]
fn test_reference_assignment_through_a_call_result_matches_php() {
    assert_matches_php(
        r##"<?php
function items(): array { echo "called\n"; return [1]; }
$value = 1;
try { items()[0] = &$value; } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
"##,
        "called\nError: Cannot assign by reference to an array dimension of an object\n",
    );
}
