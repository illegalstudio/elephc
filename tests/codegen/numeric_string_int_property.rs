//! Purpose:
//! A numeric string written to an `int` or `?int` property through a runtime name must store the
//! integer `php -n` stores, with php's float-string deprecation, including around `2^53` where the
//! integer parsed for the diagnostics (a double) stops being the exact value.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - The fixture is `numeric_string_int_property.php`; the `.expected` file is `php -n` 8.5's own
//!   output for it. Values of magnitude `2^53 - 1` and below reuse the diagnosed integer instead of
//!   parsing the string again; `2^53` and above keep the exact cast, which `9007199254740993`
//!   distinguishes (a double would store `9007199254740992`).

use crate::support::*;

/// The fixture matches php for plain, fractional, exponent, padded and boundary strings.
#[test]
fn test_numeric_strings_into_int_properties_match_php() {
    let mut source = String::from("<?php\n");
    source.push_str(include_str!("numeric_string_int_property.php"));
    let out = compile_and_run(&source);
    assert_eq!(out, include_str!("numeric_string_int_property.expected"));
}
