//! Purpose:
//! Regression tests for indexed and hash `array_map()` exception ownership.
//!
//! Called from:
//! - The runtime GC codegen suite on every executable target.
//!
//! Key details:
//! - A throwing callback must release the partial destination array or hash and every mapped
//!   value already stored in it, for boxed-mixed, string, and hash result shapes.

use crate::support::*;

/// A throwing callback releases the partial boxed-mixed destination on the indexed path.
///
/// The destination array starts at length zero and grows slot by slot. The owner record
/// publishes it before the callback loop and the helper stores the mapped count after every
/// slot, so the unwind releases the array and its already-mapped cells. The fixture exercises
/// both the direct capture-free wrapper and the descriptor path.
#[test]
fn test_indexed_array_map_throw_releases_partial_results() {
    let out = compile_and_run_with_heap_debug(r#"<?php
$items = [1, 2, 3];
$mapper = function ($value) { if ($value === 2) { throw new RuntimeException("map"); } return $value * 2; };
try { $mapped = array_map($mapper, $items); }
catch (RuntimeException $error) { echo "direct|"; unset($error); }
$scale = 2;
$capturing = function ($value) use ($scale) { if ($value === 2) { throw new RuntimeException("map"); } return $value * $scale; };
try { $mapped = array_map($capturing, $items); }
catch (RuntimeException $error) { echo "descriptor|"; unset($error); }
echo "done";
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "direct|descriptor|done", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A throwing callback releases the partial 16-byte string destination.
#[test]
fn test_indexed_string_array_map_throw_releases_partial_results() {
    let out = compile_and_run_with_heap_debug(r#"<?php
$items = ["a", "b", "c"];
$mapper = function ($value) { if ($value === "b") { throw new RuntimeException("map"); } return "x" . $value; };
try { $mapped = array_map($mapper, $items); }
catch (RuntimeException $error) { echo "caught|"; unset($error); }
echo "done";
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "caught|done", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A throwing callback releases the partial associative destination and its inserted pairs.
#[test]
fn test_hash_array_map_throw_releases_partial_results() {
    let out = compile_and_run_with_heap_debug(r#"<?php
$items = ["a" => 1, "b" => 2];
$mapper = function ($value) { if ($value === 2) { throw new RuntimeException("map"); } return $value * 2; };
try { $mapped = array_map($mapper, $items); }
catch (RuntimeException $error) { echo "caught|"; unset($error); }
echo "done";
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "caught|done", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
