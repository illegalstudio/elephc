//! Purpose:
//! Regression tests for `STDIN`, `STDOUT` and `STDERR` stored in an array literal whose
//! elements are boxed because the literal mixes value types (issue #2765).
//!
//! Called from:
//! - `cargo test --test codegen_tests_data stream_constant_elements` through Rust's test harness.
//!
//! Key details:
//! - The stream constants lower to their raw descriptor with a resource PHP type. Boxing that
//!   value into `mixed` storage must keep the resource tag; before the fix the packed append and
//!   the hash insert tagged it by its integer representation, so it read back as `int(0)`.
//! - Expected output was checked against PHP 8.5.

use crate::support::*;

/// A stream constant beside an int in an indexed literal reads back as a resource.
#[test]
fn test_stream_constant_in_mixed_indexed_literal_stays_resource() {
    let out = compile_and_run(
        r#"<?php
$a = [STDIN, 1];
var_dump($a[0]);
$in = STDIN;
$b = [$in, 1];
var_dump($b[0]);
$c = [STDERR, "x"];
var_dump(is_resource($c[0]));
echo gettype([STDIN, null][0]), "\n";
"#,
    );
    assert_eq!(
        out,
        "resource(1) of type (stream)\nresource(1) of type (stream)\nbool(true)\nresource\n"
    );
}

/// A stream constant beside other types in an associative literal stays a usable stream.
#[test]
fn test_stream_constant_in_mixed_assoc_literal_stays_resource() {
    let out = compile_and_run(
        r#"<?php
$a = ["in" => STDIN, "name" => "x"];
var_dump($a["in"]);
$b = ["out" => STDOUT, "n" => 1];
fwrite($b["out"], "hi\n");
echo get_resource_type($b["out"]), "\n";
echo http_build_query(["r" => STDIN, "u" => 1]), "\n";
"#,
    );
    assert_eq!(out, "resource(1) of type (stream)\nhi\nstream\nu=1\n");
}
