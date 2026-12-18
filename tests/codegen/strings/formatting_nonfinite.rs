//! Purpose:
//! Regression tests for `printf`-family and `number_format()` output of NAN, INF and -INF,
//! and for the warning PHP raises when an integer conversion receives such a float.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Operands are built from `$argc` so the formatter runs at run time, never at compile time.

use super::*;

/// Collects the float names of every "not representable as an int" warning, in order.
fn unrepresentable_floats(stderr: &str) -> Vec<&str> {
    stderr
        .lines()
        .filter_map(|line| line.strip_prefix("Warning: The float "))
        .filter_map(|rest| rest.split(" is not representable as an int").next())
        .collect()
}

/// Float conversions print PHP's `NaN`/`INF`/`-INF` and ignore precision, width, padding and
/// the `+` flag, except for PHP's sign hoisting on a right-aligned `'0'`-padded field.
#[test]
fn test_sprintf_float_conversions_of_nan_and_inf() {
    let out = compile_and_run(
        r#"<?php
$n = $argc > 5 ? 1.0 : NAN;
$i = $argc > 5 ? 1.0 : INF;
var_dump(sprintf("%+f|%+f|%+f|%+e|%+g", $n, $i, -$i, $i, -$n));
var_dump(sprintf("%'*10f|%10.3F|%-10e|%010g|%E|%G", $n, $i, -$i, $i, $n, -$i));
var_dump(sprintf("%+05f|%+05g|%-+05f|%05F|%+'05e", $i, $n, $i, -$i, $i));
var_dump(vsprintf("%f|%.2e|%8g", [$n, -$i, $i]));
var_dump(sprintf("%s|%5s|%-6s|", $i, -$i, $i));
var_dump(sprintf("%.2f|%e|%5.1f", 3.14159, 12345.678, -2.5));
"#,
    );
    assert_eq!(
        out,
        concat!(
            "string(20) \"NaN|INF|-INF|INF|NaN\"\n",
            "string(25) \"NaN|INF|-INF|INF|NaN|-INF\"\n",
            "string(20) \"+NF|+aN|INF|-INF|+NF\"\n",
            "string(12) \"NaN|-INF|INF\"\n",
            "string(17) \"INF| -INF|INF   |\"\n",
            "string(22) \"3.14|1.234568e+4| -2.5\"\n",
        )
    );
}

/// Integer conversions of NAN, INF and out-of-range floats warn like PHP's int cast and use
/// its modulo result, on both the compile-time packed path and the runtime `vsprintf()` path.
#[test]
fn test_sprintf_integer_conversions_warn_for_unrepresentable_floats() {
    let out = compile_and_run_capture(
        r#"<?php
$n = $argc > 5 ? 1.0 : NAN;
$i = $argc > 5 ? 1.0 : INF;
var_dump(sprintf("%u|%x|%o|%b|%c|%X", $i, $n, $i, $n, $n, -$i));
var_dump(sprintf("%d|%d", 1e20 * $argc, 2.7 * $argc));
var_dump(vsprintf("%d|%x|%d", [$i, $n, -2.5]));
"#,
    );
    assert_eq!(
        out.stdout,
        concat!(
            "string(11) \"0|0|0|0|\0|0\"\n",
            "string(21) \"7766279631452241920|2\"\n",
            "string(6) \"0|0|-2\"\n",
        )
    );
    assert_eq!(
        unrepresentable_floats(&out.stderr),
        ["INF", "NAN", "INF", "NAN", "NAN", "-INF", "1.0E+20", "INF", "NAN"],
        "{}",
        out.stderr
    );
    assert!(!out.stderr.contains("Deprecated:"), "{}", out.stderr);
}

/// `number_format()` formats the magnitude of a non-finite number, so -INF gives `inf`.
#[test]
fn test_number_format_of_nan_and_inf_drops_the_sign() {
    let out = compile_and_run(
        r#"<?php
$n = $argc > 5 ? 1.0 : NAN;
$i = $argc > 5 ? 1.0 : INF;
var_dump(number_format(-$n), number_format(-$i, 2, ",", "."), number_format($i, -2));
var_dump(number_format(-1234.5, 1));
"#,
    );
    assert_eq!(
        out,
        "string(3) \"nan\"\nstring(3) \"inf\"\nstring(3) \"inf\"\nstring(8) \"-1,234.5\"\n"
    );
}
