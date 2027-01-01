//! Purpose:
//! Regression tests for objects converted to numbers or strings inside eval().
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - The source is chosen at runtime so the fragment runs in the interpreter.

use crate::support::*;

/// PHP reads an object converted to a number as `1` with a warning, and `settype()` to `string`
/// goes through `__toString()` or raises an `Error`.
#[test]
fn test_eval_object_conversions_match_php() {
    let out = compile_and_run_capture(
        r#"<?php
class Plain {}
class Text { function __toString() { return "7s"; } }
$o = new Plain;
$t = new Text;
eval($argc > 0 ? 'class Local {}
var_dump((int) $o, (float) new Local, intval($o), floatval($o));
$a = $o; settype($a, "int"); $b = $t; settype($b, "string"); var_dump($a, $b);
$c = $o; try { settype($c, "string"); } catch (\Error $e) { echo $e->getMessage(), "\n"; }' : '');
"#,
    );
    assert!(out.success, "{}\n{}", out.stdout, out.stderr);
    let values: Vec<&str> = out
        .stdout
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with("Warning: "))
        .collect();
    assert_eq!(
        values,
        [
            "int(1)",
            "float(1)",
            "int(1)",
            "float(1)",
            "int(1)",
            "string(2) \"7s\"",
            "Object of class Plain could not be converted to string",
        ]
    );
    assert_eq!(out.stderr.matches("could not be converted to int").count(), 3, "{}", out.stderr);
    assert_eq!(out.stderr.matches("could not be converted to float").count(), 2, "{}", out.stderr);
}
