//! Purpose:
//! Integration or regression tests for end-to-end codegen coverage of scalar strings and null handling, including single quoted string, single quoted no escape, and single quoted escaped quote.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP fixtures are compiled to native binaries and assertions compare stdout or expected failures.

use crate::support::*;

// --- Single-quoted strings ---

/// Compiles `<?php echo 'hello';` and asserts stdout is `hello`.
#[test]
fn test_single_quoted_string() {
    let out = compile_and_run("<?php echo 'hello';");
    assert_eq!(out, "hello");
}

/// Compiles raw string `<?php echo 'no\n escape';` and asserts stdout is `no\n escape`
/// (backslash is literal in single-quoted strings; only `\'` is an escape).
#[test]
fn test_single_quoted_no_escape() {
    let out = compile_and_run(r"<?php echo 'no\n escape';");
    assert_eq!(out, "no\\n escape");
}

/// Compiles `<?php echo 'it\'s';` and asserts stdout is `it's` (`\'` produces a literal single quote).
#[test]
fn test_single_quoted_escaped_quote() {
    let out = compile_and_run("<?php echo 'it\\'s';");
    assert_eq!(out, "it's");
}

// --- null ---

/// Compiles `<?php echo null;` and asserts stdout is empty (null produces no output).
#[test]
fn test_null_echo_nothing() {
    let out = compile_and_run("<?php echo null;");
    assert_eq!(out, "");
}

/// Compiles `<?php $x = null; echo $x;` and asserts stdout is empty (null variable produces no output).
#[test]
fn test_null_variable_echo_nothing() {
    let out = compile_and_run("<?php $x = null; echo $x;");
    assert_eq!(out, "");
}

/// Compiles `<?php $x = null; echo is_null($x);` and asserts stdout is `1` (null is null).
#[test]
fn test_is_null_true() {
    let out = compile_and_run("<?php $x = null; echo is_null($x);");
    assert_eq!(out, "1");
}

/// Compiles `<?php $x = 42; echo is_null($x);` and asserts stdout is empty (integer is not null).
#[test]
fn test_is_null_false() {
    let out = compile_and_run("<?php $x = 42; echo is_null($x);");
    assert_eq!(out, "");
}

/// Compiles `<?php $x = null; echo $x + 5;` and asserts stdout is `5` (null coerces to 0 in arithmetic).
#[test]
fn test_null_plus_int() {
    let out = compile_and_run("<?php $x = null; echo $x + 5;");
    assert_eq!(out, "5");
}

/// Compiles `<?php $x = null; echo $x . "hello";` and asserts stdout is `hello` (null is empty string in concat).
#[test]
fn test_null_concat() {
    let out = compile_and_run("<?php $x = null; echo $x . \"hello\";");
    assert_eq!(out, "hello");
}

/// Compiles `<?php $x = null; echo $x == 0;` and asserts stdout is `1` (null equals 0 in loose comparison).
#[test]
fn test_null_equals_zero() {
    let out = compile_and_run("<?php $x = null; echo $x == 0;");
    assert_eq!(out, "1");
}

/// Compiles `<?php $y = null; $y += 10; echo $y;` and asserts stdout is `10` (null becomes 0, then adds 10).
#[test]
fn test_null_plus_assign() {
    let out = compile_and_run("<?php $y = null; $y += 10; echo $y;");
    assert_eq!(out, "10");
}

/// Compiles `<?php $x = null; $x = 42; echo $x;` and asserts stdout is `42` (null reassigned to int).
#[test]
fn test_null_reassign() {
    let out = compile_and_run("<?php $x = null; $x = 42; echo $x;");
    assert_eq!(out, "42");
}

// --- Built-in functions ---

/// Compiles `<?php echo strlen("hello");` and asserts stdout is `5`.
#[test]
fn test_strlen() {
    let out = compile_and_run("<?php echo strlen(\"hello\");");
    assert_eq!(out, "5");
}

/// Compiles `<?php echo strlen("");` and asserts stdout is `0` (empty string has length 0).
#[test]
fn test_strlen_empty() {
    let out = compile_and_run("<?php echo strlen(\"\");");
    assert_eq!(out, "0");
}

/// Compiles `<?php echo strlen(123);` and asserts stdout is `3`, matching PHP's int-to-string
/// coercion for a builtin string parameter.
#[test]
fn test_strlen_int_argument_coerces_to_string() {
    let out = compile_and_run("<?php echo strlen(123);");
    assert_eq!(out, "3");
}

/// Compiles `<?php $a = 1.25; echo strlen($a);` and asserts stdout is `4`, matching PHP's
/// float-to-string coercion at a builtin string parameter.
#[test]
fn test_strlen_float_variable_coerces_to_string() {
    let out = compile_and_run("<?php $a = 1.25; echo strlen($a);");
    assert_eq!(out, "4");
}

/// Compiles `<?php $a = true; echo strlen($a);` and asserts stdout is `1` (PHP renders `true`
/// as the one-byte string `"1"`).
#[test]
fn test_strlen_bool_variable_coerces_to_string() {
    let out = compile_and_run("<?php $a = true; echo strlen($a);");
    assert_eq!(out, "1");
}

/// Compiles a function that is never called and whose untyped parameter feeds `strlen`. The
/// parameter keeps the checker's `Int` placeholder with no call site, so this asserts the
/// builtin accepts and casts a scalar rather than rejecting it as non-string.
#[test]
fn test_strlen_untyped_parameter_without_call_site() {
    let out = compile_and_run("<?php function f($x) { return strlen($x); } echo 'ok';");
    assert_eq!(out, "ok");
}

/// Compiles `<?php echo intval("42");` and asserts stdout is `42` (string to int conversion).
#[test]
fn test_intval_string() {
    let out = compile_and_run("<?php echo intval(\"42\");");
    assert_eq!(out, "42");
}

/// Compiles `<?php echo intval("-7");` and asserts stdout is `-7` (negative string to int).
#[test]
fn test_intval_negative() {
    let out = compile_and_run("<?php echo intval(\"-7\");");
    assert_eq!(out, "-7");
}

/// Compiles `<?php echo intval(42);` and asserts stdout is `42` (int passthrough, no conversion).
#[test]
fn test_intval_int_passthrough() {
    let out = compile_and_run("<?php echo intval(42);");
    assert_eq!(out, "42");
}

/// Verifies that `intval()` of a large integer string above 2^53 is exact, not routed through
/// `f64` (which would lose precision — e.g. `1234567890123456789` would become `...456768`).
/// These strings are not constant-folded (intval-of-string is evaluated at runtime), so this
/// exercises the `__rt_str_to_int` helper.
#[test]
fn test_intval_large_exact_integer_strings() {
    let out = compile_and_run(
        "<?php echo intval(\"9223372036854775805\"), \"|\", intval(\"1234567890123456789\"), \"|\", intval(\"9223372036854775000\"), \"|\", intval(\"-9223372036854775808\");",
    );
    assert_eq!(
        out,
        "9223372036854775805|1234567890123456789|9223372036854775000|-9223372036854775808"
    );
}

/// Verifies that `intval()` of out-of-range integer strings clamps to PHP_INT_MAX/PHP_INT_MIN
/// (matching PHP's `strtol`-style saturation), exercising the runtime `__rt_str_to_int` helper.
#[test]
fn test_intval_overflow_strings_clamp() {
    let out = compile_and_run(
        "<?php echo intval(\"99999999999999999999\"), \"|\", intval(\"-99999999999999999999\");",
    );
    assert_eq!(out, "9223372036854775807|-9223372036854775808");
}

/// Verifies that the `(int)` cast of a runtime (non-constant) large integer string is exact,
/// sharing the `__rt_str_to_int` helper with `intval()` (the constant `(int)"..."` form folds
/// separately at compile time, so this passes the string through a function to force runtime).
#[test]
fn test_int_cast_large_exact_integer_string_runtime() {
    let out = compile_and_run(
        "<?php function s($x): string { return $x; } echo (int) s(\"1234567890123456789\");",
    );
    assert_eq!(out, "1234567890123456789");
}

/// Verifies that `intval()` of float-form and partial numeric strings still matches PHP:
/// `"1e3"` parses as the float 1000, `"3.14"` truncates to 3, `"12abc"` stops at the first
/// non-digit, leading whitespace/sign are handled, and non-numeric strings yield 0.
#[test]
fn test_intval_float_form_and_partial_strings() {
    let out = compile_and_run(
        "<?php echo intval(\"1e3\"), \"|\", intval(\"3.14\"), \"|\", intval(\"12abc\"), \"|\", intval(\"  -5\"), \"|\", intval(\"abc\");",
    );
    assert_eq!(out, "1000|3|12|-5|0");
}

/// Regression: `intval()` of a runtime float must truncate toward zero (like the `(int)` cast), not
/// reinterpret the raw IEEE-754 bits. A non-constant float (`$x`, and a division result) exercises
/// the runtime codegen path rather than constant folding.
#[test]
fn test_intval_float_truncates() {
    let out = compile_and_run(
        "<?php $x = 830000.0; $y = -8.9; echo intval($x), '|', intval($y), '|', intval(9.0 / 2.0), '|', intval(0.0);",
    );
    assert_eq!(out, "830000|-8|4|0");
}

/// Compiles `<?php echo "before"; exit(0); echo "after";` and asserts stdout is `before`.
/// Verifies `exit` stops execution and prevents output of subsequent statements.
#[test]
fn test_exit_code() {
    // We can't easily test exit code in compile_and_run, so test that
    // exit stops execution (nothing after exit is printed)
    let out = compile_and_run("<?php echo \"before\"; exit(0); echo \"after\";");
    assert_eq!(out, "before");
}

/// A declared `int|string` exit status dispatches on the runtime tag: the string form prints
/// and exits 0, the integer form becomes the process status.
#[test]
fn test_exit_union_status() {
    let string_status = compile_and_run_capture(
        r#"<?php function pick(bool $ok): int|string { return $ok ? 7 : "bye"; } exit(pick(false));"#,
    );
    assert!(string_status.success, "string exit status must succeed");
    assert_eq!(string_status.stdout, "bye");

    let integer_status = compile_and_run_capture(
        r#"<?php function pick(bool $ok): int|string { return $ok ? 7 : "bye"; } exit(pick(true));"#,
    );
    assert!(!integer_status.success, "integer exit status must fail with code 7");
    assert_eq!(integer_status.stdout, "");
}

// --- $argc ---

/// Compiles `<?php echo $argc;` and asserts stdout is `1` (test binary is run with no extra args).
#[test]
fn test_argc_exists() {
    let out = compile_and_run("<?php echo $argc;");
    // When run as a test, argc is 1 (just the binary name)
    assert_eq!(out, "1");
}

/// Compiles `<?php echo count($argv);` and asserts stdout is `1` (`$argv` has one element: the binary name).
#[test]
fn test_argv_count_exists() {
    let out = compile_and_run("<?php echo count($argv);");
    assert_eq!(out, "1");
}

/// Compiles `<?php echo $argv[0];` and asserts it ends with `/test` (script path is set by test runner).
#[test]
fn test_argv_first_entry_exists() {
    let out = compile_and_run("<?php echo $argv[0];");
    assert!(out.ends_with("/test"), "unexpected argv[0]: {out}");
}


/// Weak mode coerces bool, float and null exit statuses exactly like PHP: booleans become
/// 0/1, floats truncate with the precision deprecation, and null becomes 0 with its own
/// deprecation. Strict mode still rejects all three at compile time.
#[test]
fn test_exit_weak_scalar_statuses() {
    let truthy = compile_and_run_capture("<?php exit(true);");
    assert!(!truthy.success, "true must exit with status 1");
    let falsy = compile_and_run_capture("<?php exit(false);");
    assert!(falsy.success, "false must exit with status 0");
    let integral = compile_and_run_capture("<?php exit(1.0);");
    assert!(!integral.success, "1.0 must exit with status 1");
    assert!(integral.stderr.is_empty(), "integral floats are silent");
    let fractional = compile_and_run_capture("<?php exit(1.5);");
    assert!(!fractional.success, "1.5 must exit with status 1");
    assert!(
        fractional.stderr.contains("Implicit conversion from float 1.5 to int loses precision"),
        "missing float deprecation: {}",
        fractional.stderr
    );
    let null = compile_and_run_capture("<?php exit(null);");
    assert!(null.success, "null must exit with status 0");
    assert!(
        null.stderr.contains("Passing null to parameter #1 ($status) of type string|int is deprecated"),
        "missing null deprecation: {}",
        null.stderr
    );
}

/// Verifies the runtime decimal fast path for whitespace, signs, leading zeros, saturation,
/// digit-run terminators, and the fallback to PHP's float-form numeric-string rules.
#[test]
fn test_intval_runtime_decimal_fast_path_boundaries() {
    let out = compile_and_run(
        r#"<?php
function runtime_string(string $value): string { return $value; }
$cases = ["123", "  -00042xyz", "+7", "1_000", "0x1A", "007", "  99  ",
    "999999999999999999999", "-999999999999999999999", "12\0" . "34", "-0",
    "  + 5", ".5"];
foreach ($cases as $case) {
    echo intval(runtime_string($case)), "|";
}
echo "\n";
echo intval(runtime_string("1e3")), "|";
echo intval(runtime_string("1.5e2")), "|";
echo intval(runtime_string("9.9999999999999999e18")), "|";
echo intval(runtime_string("999999999999999999999e-999")), "|";
echo intval(runtime_string("1e3"), 10), "|";
echo intval(runtime_string("9.9999999999999999e18"), 10), "|";
echo intval(runtime_string("1e3"), 16), "\n";
"#,
    );
    assert_eq!(
        out,
        "123|-42|7|1|0|7|99|9223372036854775807|-9223372036854775808|12|0|0|0|\n\
         1000|150|9223372036854775807|0|1000|9223372036854775807|483\n"
    );
}
