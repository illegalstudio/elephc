//! Purpose:
//! End-to-end tests for `array_change_key_case()`.
//!
//! Called from:
//! - `cargo test --test codegen_tests_data key_case` through Rust's test harness.
//!
//! Key details:
//! - Expected output was taken from the PHP 8.5.10 reference binary.

use crate::support::*;
use elephc::php_version::PhpVersion;

/// Verifies both directions, php-src's rule that every non-zero `$case` means upper case,
/// untouched integer keys and non-ASCII bytes, and the collision rule: the first position
/// and the last value win.
#[test]
fn test_array_change_key_case_folds_string_keys() {
    let out = compile_and_run(
        r#"<?php
echo json_encode(array_change_key_case(["aB" => 1, "AB" => 2, 3 => "x", "Ab" => 3], 5)), "\n";
echo json_encode(array_change_key_case(["aB" => 1, "ab" => 2, "x" => 0, "AB" => 3])), "\n";
var_dump(array_change_key_case(["FirSt" => [1, 2], "SecOnd" => null, 7 => 1.5, "ÀB" => true], CASE_UPPER));
var_dump(array_change_key_case([]), Array_Change_Key_Case([10, 20], CASE_LOWER));
var_dump(CASE_LOWER, CASE_UPPER);
"#,
    );
    assert_eq!(
        out,
        "{\"AB\":3,\"3\":\"x\"}\n{\"ab\":3,\"x\":0}\n\
         array(4) {\n  [\"FIRST\"]=>\n  array(2) {\n    [0]=>\n    int(1)\n    [1]=>\n    int(2)\n  }\n  \
         [\"SECOND\"]=>\n  NULL\n  [7]=>\n  float(1.5)\n  [\"ÀB\"]=>\n  bool(true)\n}\n\
         array(0) {\n}\narray(2) {\n  [0]=>\n  int(10)\n  [1]=>\n  int(20)\n}\nint(0)\nint(1)\n"
    );
}

/// Verifies the `TypeError` names the type a boxed non-array holds, a class name included,
/// in a program that never names `get_debug_type()` itself.
#[test]
fn test_array_change_key_case_names_the_given_type() {
    let out = compile_and_run(
        r#"<?php
function probe(mixed $value): string {
    try {
        return json_encode(array_change_key_case($value));
    } catch (\TypeError $e) {
        return $e->getMessage();
    }
}
echo probe(["A" => 1]), "\n", probe(1.5), "\n", probe(new ArrayObject([])), "\n";
"#,
    );
    assert_eq!(
        out,
        "{\"a\":1}\n\
         array_change_key_case(): Argument #1 ($array) must be of type array, float given\n\
         array_change_key_case(): Argument #1 ($array) must be of type array, ArrayObject given\n"
    );
}

/// Verifies the result keeps usable element types, named arguments bind, the function is
/// reachable as a callable string, a `mixed` value holding an array is accepted while any
/// other value gets PHP's `TypeError`.
#[test]
fn test_array_change_key_case_call_forms() {
    let out = compile_and_run(
        r#"<?php
$lower = \array_change_key_case(["One" => 1, "Two" => 2]);
echo $lower["one"] + $lower["two"], "\n";
echo json_encode(array_change_key_case(case: CASE_UPPER, array: ["k" => "v"])), "\n";
echo json_encode(call_user_func('array_change_key_case', ["A" => 1, "b" => 2], CASE_UPPER)), "\n";
var_dump(function_exists('array_change_key_case'));
class Report { public array $rows = ["scores" => ["Linus" => 12, "Ada" => 10]]; }
$report = new Report();
echo implode(",", array_keys(array_change_key_case($report->rows["scores"], CASE_UPPER))), "\n";
try {
    array_change_key_case($report->rows["missing"] ?? "nope");
} catch (\TypeError $e) {
    echo $e->getMessage(), "\n";
}
"#,
    );
    assert_eq!(
        out,
        "3\n{\"K\":\"v\"}\n{\"A\":1,\"B\":2}\nbool(true)\nLINUS,ADA\n\
         array_change_key_case(): Argument #1 ($array) must be of type array, string given\n"
    );
}

/// Verifies PHP 8.6 rejects a `$case` other than `CASE_LOWER` or `CASE_UPPER` with a
/// `ValueError` in compiled code and through the eval runtime bridge, while PHP 8.5 keeps
/// folding every non-zero value to upper case.
#[test]
fn test_array_change_key_case_php86_rejects_unknown_cases_aot_and_eval() {
    let source = r#"<?php
foreach ([5, -1, 1, 0] as $case) {
    try { echo json_encode(array_change_key_case(["aB" => 1], $case)), "|"; }
    catch (ValueError $error) { echo $error->getMessage(), "|"; }
}
$code = 'foreach ([5, -1, 1, 0] as $case) {
    try { echo json_encode(array_change_key_case(["aB" => 1], $case)), "|"; }
    catch (ValueError $error) { echo $error->getMessage(), "|"; }
}';
$code = str_repeat($code, 1);
eval($code);
"#;
    let rejected = "array_change_key_case(): Argument #2 ($case) must be either CASE_LOWER or CASE_UPPER|";
    let php86 = format!("{rejected}{rejected}{{\"AB\":1}}|{{\"ab\":1}}|");
    assert_eq!(compile_and_run_with_php_version(source, PhpVersion::Php86), php86.repeat(2));
    assert_eq!(
        compile_and_run_with_php_version(source, PhpVersion::Php85),
        "{\"AB\":1}|{\"AB\":1}|{\"AB\":1}|{\"ab\":1}|".repeat(2)
    );
}
