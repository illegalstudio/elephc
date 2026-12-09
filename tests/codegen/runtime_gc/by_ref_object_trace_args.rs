//! Purpose:
//! Regression tests for the argument snapshot an exception's trace takes of a typed by-reference
//! object parameter.
//!
//! Called from:
//! - `cargo test --test codegen_tests` through Rust's test harness.
//!
//! Key details:
//! - The by-reference parameter's slot is a cell holding a boxed `mixed`; reading it as the
//!   declared class unboxes to an OWNED reference. The trace reader boxed that value (which takes
//!   its own count) and never dropped the extra one, so every exception built inside a
//!   `Foo &$x` frame kept the argument alive forever. The fixtures run under `--heap-debug`.

use crate::support::*;

/// An exception constructed in a typed by-reference frame leaves the argument freeable.
#[test]
fn test_exception_built_in_typed_by_reference_frame_releases_the_argument() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class V { public function __destruct() { echo "D"; } }
function f(V &$v): void { throw new Exception("x"); }
$w = new V();
try { f($w); } catch (Exception $e) { echo "caught"; unset($e); }
echo "|u|";
unset($w);
echo "|end\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "caught|u|D|end\n");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected clean heap, got: {}",
        out.stderr
    );
}

/// The same frame through a runtime callable keeps the heap clean when the callee throws.
#[test]
fn test_exception_from_typed_by_reference_callee_through_descriptor_is_clean() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class V {}
function f(V &$v): void { throw new Exception("x"); }
$t = $argc > 0 ? 'f' : 'g';
$w = new V();
try { $t($w); } catch (Exception $e) { echo "caught"; unset($e); }
unset($w);
echo "|end\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "caught|end\n");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected clean heap, got: {}",
        out.stderr
    );
}
