//! Purpose:
//! Integration or regression tests for end-to-end codegen coverage of operators, including addition, subtraction, and multiplication.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP fixtures are compiled to native binaries and assertions compare stdout or expected failures.

use crate::support::*;

// --- Phase 3: Arithmetic ---
/// Verifies integer addition with literal operands: 10 + 32 = 42.
#[test]
fn test_addition() {
    let out = compile_and_run("<?php echo 10 + 32;");
    assert_eq!(out, "42");
}


/// Verifies integer subtraction with literal operands: 100 - 58 = 42.
#[test]
fn test_subtraction() {
    let out = compile_and_run("<?php echo 100 - 58;");
    assert_eq!(out, "42");
}


/// Verifies integer multiplication with literal operands: 6 * 7 = 42.
#[test]
fn test_multiplication() {
    let out = compile_and_run("<?php echo 6 * 7;");
    assert_eq!(out, "42");
}


/// Verifies integer division with literal operands: 84 / 2 = 42.
#[test]
fn test_division() {
    let out = compile_and_run("<?php echo 84 / 2;");
    assert_eq!(out, "42");
}

/// Verifies arithmetic accepts a nullable numeric operand through boxed runtime dispatch.
#[test]
fn test_nullable_float_arithmetic_without_guard() {
    let out = compile_and_run(
        r#"<?php
function offset(?float $value): float {
    return $value - 1.0;
}
echo offset(4.5), ":", offset(null);
"#,
    );
    assert_eq!(out, "3.5:-1");
}


/// Verifies arithmetic with variables: loads two integers from memory and adds them.
#[test]
fn test_arithmetic_with_variables() {
    let out = compile_and_run("<?php $a = 10; $b = 32; echo $a + $b;");
    assert_eq!(out, "42");
}


/// Verifies operator precedence: multiplication binds tighter than addition, so 2 + 3 * 4 = 14.
#[test]
fn test_operator_precedence() {
    let out = compile_and_run("<?php echo 2 + 3 * 4;");
    assert_eq!(out, "14");
}


/// Verifies parenthesized precedence: (2 + 3) * 4 = 20, confirming parentheses override default precedence.
#[test]
fn test_parenthesized_arithmetic() {
    let out = compile_and_run("<?php echo (2 + 3) * 4;");
    assert_eq!(out, "20");
}


/// Verifies a complex expression mixing parentheses, addition, multiplication, and subtraction: (10 + 5) * 2 - 7 = 23.
#[test]
fn test_complex_expression() {
    let out = compile_and_run("<?php echo (10 + 5) * 2 - 7;");
    assert_eq!(out, "23");
}


/// Verifies assignment of an arithmetic expression result to a variable, then echo: $a + $b → $c → output.
#[test]
fn test_arithmetic_assign_and_echo() {
    let out = compile_and_run("<?php $a = 10; $b = 32; $c = $a + $b; echo $c;");
    assert_eq!(out, "42");
}


/// Verifies subtraction producing a negative result: 3 - 10 = -7, confirming signed integer handling.
#[test]
fn test_subtraction_negative_result() {
    let out = compile_and_run("<?php echo 3 - 10;");
    assert_eq!(out, "-7");
}


/// Verifies left-associative chaining of addition: 1 + 2 + 3 + 4 = 10.
#[test]
fn test_nested_arithmetic() {
    let out = compile_and_run("<?php echo 1 + 2 + 3 + 4;");
    assert_eq!(out, "10");
}


/// Verifies that adding 1 to the maximum 64-bit integer constant overflows to float at compile time.
#[test]
fn test_constant_int_add_overflow_promotes_to_float() {
    let out = compile_and_run("<?php echo gettype(9223372036854775807 + 1);");
    assert_eq!(out, "double");
}


/// Verifies that squaring a large integer constant overflows to float at compile time.
#[test]
fn test_constant_int_multiply_overflow_promotes_to_float() {
    let out = compile_and_run("<?php echo gettype(3037000500 * 3037000500);");
    assert_eq!(out, "double");
}


/// Verifies that adding 1 to the maximum 64-bit integer at runtime overflows to float.
#[test]
fn test_runtime_int_add_overflow_promotes_to_float() {
    let out = compile_and_run("<?php function add_one(int $x) { return $x + 1; } echo gettype(add_one(9223372036854775807));");
    assert_eq!(out, "double");
}


/// Verifies that subtracting past the minimum 64-bit integer at runtime overflows to float.
#[test]
fn test_runtime_int_sub_overflow_promotes_to_float() {
    let out = compile_and_run("<?php function sub_two(int $x) { return $x - 2; } echo gettype(sub_two(-9223372036854775807));");
    assert_eq!(out, "double");
}


/// Verifies that squaring a large integer at runtime overflows to float.
#[test]
fn test_runtime_int_multiply_overflow_promotes_to_float() {
    let out = compile_and_run("<?php function mul_big(int $x) { return $x * 3037000500; } echo gettype(mul_big(3037000500));");
    assert_eq!(out, "double");
}


/// Verifies that runtime integer arithmetic without overflow remains integer, not float.
#[test]
fn test_runtime_int_arithmetic_without_overflow_stays_integer() {
    let out = compile_and_run("<?php function add_small(int $x) { return $x + 2; } $v = add_small(40); echo gettype($v) . ':' . $v;");
    assert_eq!(out, "integer:42");
}


/// Verifies that a runtime overflow result (float) participates correctly in subsequent arithmetic.
#[test]
fn test_runtime_overflow_result_participates_in_later_arithmetic() {
    let out = compile_and_run("<?php function add_one(int $x) { return $x + 1; } $c = add_one(9223372036854775807); echo gettype($c + 1);");
    assert_eq!(out, "double");
}


/// Verifies that pre-increment promotes an overflowing int local and returns the promoted value.
#[test]
fn test_runtime_pre_increment_overflow_promotes_local_to_float() {
    let out = compile_and_run("<?php function pre_inc(int $x) { $y = ++$x; echo gettype($y) . ':' . gettype($x); } pre_inc(9223372036854775807);");
    assert_eq!(out, "double:double");
}


/// Verifies that post-increment returns the old int while promoting the local for later reads.
#[test]
fn test_runtime_post_increment_overflow_returns_old_int_and_promotes_local() {
    let out = compile_and_run("<?php function post_inc(int $x) { $y = $x++; echo gettype($y) . ':' . gettype($x); } post_inc(9223372036854775807);");
    assert_eq!(out, "integer:double");
}


/// Verifies string literal concatenation: "Hello, " . "World!" = "Hello, World!".
#[test]
fn test_concat_literals() {
    let out = compile_and_run("<?php echo \"Hello, \" . \"World!\";");
    assert_eq!(out, "Hello, World!");
}


/// Verifies string concatenation with variables: loads two strings from memory and concatenates.
#[test]
fn test_concat_variables() {
    let out = compile_and_run("<?php $a = \"Hello, \"; $b = \"World!\"; echo $a . $b;");
    assert_eq!(out, "Hello, World!");
}


/// Verifies left-associative chaining of string concatenation: "a" . "b" . "c" = "abc".
#[test]
fn test_concat_chain() {
    let out = compile_and_run("<?php echo \"a\" . \"b\" . \"c\";");
    assert_eq!(out, "abc");
}


/// Verifies concatenation assignment: $msg = "foo" . "bar"; echo $msg; = "foobar".
#[test]
fn test_concat_assign() {
    let out = compile_and_run("<?php $msg = \"foo\" . \"bar\"; echo $msg;");
    assert_eq!(out, "foobar");
}


/// Verifies concatenation with embedded newline escape: "hello" . "\n" outputs "hello\n".
#[test]
fn test_concat_with_newline() {
    let out = compile_and_run("<?php echo \"hello\" . \"\\n\";");
    assert_eq!(out, "hello\n");
}


/// Verifies that concatenating an array onto a string stringifies the array to the literal
/// "Array" (matching PHP's array-to-string conversion) for both an array literal and an
/// array-typed function result, instead of crashing by treating the array pointer as a string.
#[test]
fn test_concat_array_stringifies_to_array_literal() {
    let out = compile_and_run(
        r#"<?php
function makeArr() { return [1, 2, 3]; }
echo "a" . [4, 5];
echo "|";
echo "prefix" . makeArr();
"#,
    );
    assert_eq!(out, "aArray|prefixArray");
}


/// Verifies that echoing an array stringifies to the literal "Array" (matching PHP), routing
/// through the same string-coercion path as concatenation.
#[test]
fn test_echo_array_stringifies_to_array_literal() {
    let out = compile_and_run("<?php $a = [1, 2, 3]; echo $a;");
    assert_eq!(out, "Array");
}


/// Verifies that interpolating an array into a double-quoted string stringifies it to the
/// literal "Array" (matching PHP) for both simple `$a` and complex `{$a}` interpolation.
#[test]
fn test_interpolated_array_stringifies_to_array_literal() {
    let out = compile_and_run("<?php $a = [1, 2, 3]; echo \"v=$a|w={$a}\";");
    assert_eq!(out, "v=Array|w=Array");
}


/// Verifies concatenation of string literal and integer literal: "Value: " . 42 = "Value: 42".
#[test]
fn test_concat_string_and_int() {
    let out = compile_and_run("<?php echo \"Value: \" . 42;");
    assert_eq!(out, "Value: 42");
}


/// Verifies concatenation of integer literal and string literal: 42 . " is the answer" = "42 is the answer".
#[test]
fn test_concat_int_and_string() {
    let out = compile_and_run("<?php echo 42 . \" is the answer\";");
    assert_eq!(out, "42 is the answer");
}


/// Verifies concatenation of two integer literals coerces to string: 1 . 2 = "12".
#[test]
fn test_concat_int_and_int() {
    let out = compile_and_run("<?php echo 1 . 2;");
    assert_eq!(out, "12");
}


/// Verifies concatenation of a string literal and a parenthesized expression result: "Result: " . ($a + $b) = "Result: 42".
#[test]
fn test_concat_expr_result() {
    let out = compile_and_run("<?php $a = 10; $b = 32; echo \"Result: \" . ($a + $b);");
    assert_eq!(out, "Result: 42");
}


/// Verifies mixed-type concatenation chaining left-to-right: "x=" . 5 . " y=" . 10 = "x=5 y=10".
#[test]
fn test_concat_chain_mixed() {
    let out = compile_and_run("<?php echo \"x=\" . 5 . \" y=\" . 10;");
    assert_eq!(out, "x=5 y=10");
}


/// Verifies concatenation with a negative integer: "num: " . -7 = "num: -7".
#[test]
fn test_concat_negative_int() {
    let out = compile_and_run("<?php echo \"num: \" . -7;");
    assert_eq!(out, "num: -7");
}


/// Verifies integer modulo: 10 % 3 = 1.
#[test]
fn test_modulo() {
    let out = compile_and_run("<?php echo 10 % 3;");
    assert_eq!(out, "1");
}


/// Verifies modulo with zero remainder: 15 % 5 = 0.
#[test]
fn test_modulo_zero_remainder() {
    let out = compile_and_run("<?php echo 15 % 5;");
    assert_eq!(out, "0");
}

/// Verifies `%` over a float source has the static integer type that PHP's operand conversion
/// produces, so its result can bind directly to an `int` parameter.
#[test]
fn test_float_modulo_result_binds_to_int_parameter() {
    let out = compile_and_run(
        r#"<?php
function takeInt(int $value): int { return $value; }
function remainder(float $value): int { return takeInt($value % 3); }
echo remainder(10.5);
"#,
    );
    assert_eq!(out, "1");
}


/// Verifies loose equality comparison returning true: 1 == 1 outputs "1".
#[test]
fn test_equal_true() {
    let out = compile_and_run("<?php echo 1 == 1;");
    assert_eq!(out, "1");
}


/// Verifies loose equality comparison returning false: 1 == 2 outputs empty string (echo false prints nothing in PHP).
#[test]
fn test_equal_false() {
    let out = compile_and_run("<?php echo 1 == 2;");
    assert_eq!(out, ""); // echo false prints nothing in PHP
}


/// Verifies loose inequality returning true: 1 != 2 outputs "1".
#[test]
fn test_not_equal() {
    let out = compile_and_run("<?php echo 1 != 2;");
    assert_eq!(out, "1");
}


/// Verifies loose equality at compile time: empty string equals false, var_dump shows bool(true).
#[test]
fn test_loose_eq_empty_string_false() {
    let out = compile_and_run("<?php var_dump(\"\" == false);");
    assert_eq!(out, "bool(true)\n");
}


/// Verifies loose equality at compile time: integer 0 equals false, var_dump shows bool(true).
#[test]
fn test_loose_eq_zero_false() {
    let out = compile_and_run("<?php var_dump(0 == false);");
    assert_eq!(out, "bool(true)\n");
}


/// Verifies loose equality at compile time: integer 1 equals true, var_dump shows bool(true).
#[test]
fn test_loose_eq_one_true() {
    let out = compile_and_run("<?php var_dump(1 == true);");
    assert_eq!(out, "bool(true)\n");
}


/// Verifies loose equality at compile time: string "0" equals false (string zero is falsy), var_dump shows bool(true).
#[test]
fn test_loose_eq_string_vs_int() {
    let out = compile_and_run("<?php var_dump(\"0\" == false);");
    assert_eq!(out, "bool(true)\n");
}


/// Verifies loose inequality at compile time: empty string is not equal to true, var_dump shows bool(true).
#[test]
fn test_loose_neq_empty_string_true() {
    let out = compile_and_run("<?php var_dump(\"\" != true);");
    assert_eq!(out, "bool(true)\n");
}


/// Verifies loose equality at compile time: null equals false (null is falsy), var_dump shows bool(true).
#[test]
fn test_loose_eq_null_false() {
    let out = compile_and_run("<?php var_dump(null == false);");
    assert_eq!(out, "bool(true)\n");
}


/// Verifies compile-time loose equality of two non-numeric strings compares by byte sequence, not lexicographically.
#[test]
fn test_constant_loose_eq_non_numeric_strings_compare_by_bytes() {
    let out = compile_and_run("<?php var_dump(\"abc\" == \"def\");");
    assert_eq!(out, "bool(false)\n");
}


/// Verifies compile-time loose equality of numeric strings ("0" == "00") compares numerically as equal.
#[test]
fn test_constant_loose_eq_numeric_strings_compare_numerically() {
    let out = compile_and_run("<?php var_dump(\"0\" == \"00\");");
    assert_eq!(out, "bool(true)\n");
}


/// Verifies compile-time loose equality of number and non-numeric string is false: 0 == "abc" is bool(false).
#[test]
fn test_constant_loose_eq_number_and_non_numeric_string_is_false() {
    let out = compile_and_run("<?php var_dump(0 == \"abc\");");
    assert_eq!(out, "bool(false)\n");
}


/// Verifies compile-time loose equality of number and numeric string is true: 10 == "1e1" both evaluate to 10.0.
#[test]
fn test_constant_loose_eq_number_and_numeric_string_is_true() {
    let out = compile_and_run("<?php var_dump(10 == \"1e1\");");
    assert_eq!(out, "bool(true)\n");
}


/// Verifies runtime float comparisons against NaN match PHP: NaN is uncomparable, so `<`, `<=`,
/// `>`, `>=`, `==` are all false and `!=` is true, while `<=>` yields 1 in every direction
/// (including NaN<=>NaN). Operands come from `float`-returning calls so the optimizer cannot
/// constant-fold them, exercising the runtime comparison codegen rather than the folder.
#[test]
fn test_runtime_nan_comparisons() {
    let out = compile_and_run(
        r#"<?php
function nan_val(): float { return NAN; }
function one_val(): float { return 1.0; }
$nan = nan_val();
$one = one_val();
var_dump($nan < $one);
var_dump($nan <= $one);
var_dump($nan > $one);
var_dump($nan >= $one);
var_dump($nan == $one);
var_dump($nan != $one);
echo ($nan <=> $one), ($one <=> $nan), ($nan <=> $nan);
"#,
    );
    assert_eq!(
        out,
        "bool(false)\nbool(false)\nbool(false)\nbool(false)\nbool(false)\nbool(true)\n111"
    );
}


/// Regression: ordered comparisons on `float|false` must inspect the boxed runtime tag.
/// Fractional floats keep their fraction, while a `false` arm compares to numbers by PHP
/// truthiness rather than by treating the boolean payload as numeric zero.
#[test]
fn test_float_or_false_union_uses_runtime_ordering_rules() {
    let out = compile_and_run(
        r#"<?php
function fractional_or_false(bool $ok): float|false {
    return $ok ? 0.5 : false;
}

$value = fractional_or_false(true);
var_dump($value > 0);
var_dump($value >= 0.5);
var_dump($value < 1);
var_dump($value <= 0.5);
var_dump($value <=> 0);
var_dump(0 <=> $value);

$failure = fractional_or_false(false);
var_dump($failure > -1);
var_dump($failure < -1);
var_dump($failure <=> -1);
var_dump(-1 <=> $failure);
var_dump($failure >= 0);
"#,
    );
    assert_eq!(
        out,
        "bool(true)\nbool(true)\nbool(true)\nbool(true)\nint(1)\nint(-1)\n\
         bool(false)\nbool(true)\nint(-1)\nint(1)\nbool(true)\n"
    );
}


/// Regression: boxed float unions preserve PHP's unordered NaN rules for numeric and string
/// operands, including the always-positive spaceship result in either operand order.
#[test]
fn test_float_or_false_union_relational_nan_is_unordered() {
    let out = compile_and_run(
        r#"<?php
function nan_or_false(bool $ok): float|false {
    return $ok ? NAN : false;
}

function string_or_float(string $value): float|string {
    return $value;
}

$nan = nan_or_false(true);
var_dump($nan < 0);
var_dump($nan <= 0);
var_dump($nan > 0);
var_dump($nan >= 0);
var_dump($nan <=> 0);
foreach (["1", "a"] as $raw) {
    $string = string_or_float($raw);
    var_dump($string <=> $nan);
    var_dump($nan <=> $string);
    var_dump($string < $nan);
    var_dump($string > $nan);
    var_dump($nan < $string);
    var_dump($nan > $string);
}
"#,
    );
    assert_eq!(
        out,
        "bool(false)\nbool(false)\nbool(false)\nbool(false)\nint(1)\n\
         int(1)\nint(1)\nbool(false)\nbool(false)\nbool(false)\nbool(false)\n\
         int(1)\nint(1)\nbool(false)\nbool(false)\nbool(false)\nbool(false)\n"
    );
}


/// Verifies runtime loose equality of two non-numeric strings compares by byte sequence.
#[test]
fn test_runtime_loose_eq_non_numeric_strings_compare_by_bytes() {
    let out = compile_and_run("<?php $a = \"abc\"; $b = \"def\"; var_dump($a == $b);");
    assert_eq!(out, "bool(false)\n");
}


/// Verifies runtime loose equality of numeric strings "0" == "00" compares numerically as equal.
#[test]
fn test_runtime_loose_eq_numeric_strings_compare_numerically() {
    let out = compile_and_run("<?php $a = \"0\"; $b = \"00\"; var_dump($a == $b);");
    assert_eq!(out, "bool(true)\n");
}


/// Verifies runtime loose equality of number and non-numeric string is false: $n=0, $s="abc" → bool(false).
#[test]
fn test_runtime_loose_eq_number_and_non_numeric_string_is_false() {
    let out = compile_and_run("<?php $n = 0; $s = \"abc\"; var_dump($n == $s);");
    assert_eq!(out, "bool(false)\n");
}


/// Verifies runtime loose equality of number and numeric string is true: $n=10, $s="1e1" → bool(true).
#[test]
fn test_runtime_loose_eq_number_and_numeric_string_is_true() {
    let out = compile_and_run("<?php $n = 10; $s = \"1e1\"; var_dump($n == $s);");
    assert_eq!(out, "bool(true)\n");
}


/// Verifies runtime loose equality of bool and string uses truthiness: true=="abc" is true (truthy), false=="abc" is false.
#[test]
fn test_runtime_loose_eq_bool_and_string_uses_truthiness() {
    let out = compile_and_run("<?php $s = \"abc\"; var_dump(true == $s); var_dump(false == $s);");
    assert_eq!(out, "bool(true)\nbool(false)\n");
}


/// Verifies runtime loose equality of null and string uses empty-string rule: null=="" is true, null=="0" is false.
#[test]
fn test_runtime_loose_eq_null_and_string_uses_empty_string_rule() {
    let out = compile_and_run("<?php $empty = \"\"; $zero = \"0\"; var_dump(null == $empty); var_dump(null == $zero);");
    assert_eq!(out, "bool(true)\nbool(false)\n");
}


/// Verifies integer less-than comparison: 1 < 2 outputs "1".
#[test]
fn test_less_than() {
    let out = compile_and_run("<?php echo 1 < 2;");
    assert_eq!(out, "1");
}


/// Verifies integer greater-than comparison: 2 > 1 outputs "1".
#[test]
fn test_greater_than() {
    let out = compile_and_run("<?php echo 2 > 1;");
    assert_eq!(out, "1");
}


/// Verifies integer less-than-or-equal comparison: 2 <= 2 outputs "1".
#[test]
fn test_less_equal() {
    let out = compile_and_run("<?php echo 2 <= 2;");
    assert_eq!(out, "1");
}


/// Verifies integer greater-than-or-equal comparison: 1 >= 2 outputs empty string (false).
#[test]
fn test_greater_equal() {
    let out = compile_and_run("<?php echo 1 >= 2;");
    assert_eq!(out, "");
}


/// Regression: a loose `==` between a plain integer and a boxed `Mixed` integer must hold in both
/// operand orders. Loading a Mixed operand unboxes it through a runtime call that clobbers the
/// scratch registers; without saving the already-loaded left operand, `Int == Mixed` lost its left
/// value and compared wrong, while `Mixed == Int` happened to work. The Mixed here comes from a
/// heterogeneous associative array element.
#[test]
fn test_loose_eq_int_and_mixed_both_orders() {
    let out = compile_and_run(
        r#"<?php
$h = ["n" => 100, "s" => "x"];
$m = $h["n"];
$i = 100;
echo ($i == $m ? "y" : "n"), ($m == $i ? "y" : "n"), ($i == $h["n"] ? "y" : "n"),
     ($i == 101 ? "y" : "n");
"#,
    );
    assert_eq!(out, "yyyn");
}

/// Regression: a `Mixed` string compared with a generic array element must use PHP's runtime
/// loose-comparison table rather than coercing both strings to integer zero.
#[test]
fn test_loose_eq_mixed_string_and_generic_array_value() {
    let out = compile_and_run(
        r#"<?php
function compareGenericArrayValue(mixed $needle, array $values): string
{
    foreach ($values as $value) {
        return $needle == $value ? 'same' : 'different';
    }

    return 'empty';
}

echo compareGenericArrayValue('cache.adapter.system', ['cache.system']), '|';
echo compareGenericArrayValue('cache.adapter.system', ['cache.adapter.system']);
"#,
    );
    assert_eq!(out, "different|same");
}


/// Regression for #397: loose equality with a Mixed operand holding a float
/// must not truncate the float to int before comparison. `1.5 == 1` must be
/// false, `1.5 == 1.5` must be true.
#[test]
fn test_loose_eq_mixed_float_vs_int() {
    let out = compile_and_run(
        r#"<?php
function check($m) {
    var_dump($m == 1);
    var_dump($m == 1.5);
    var_dump($m == 2);
}
check(1.5);
"#,
    );
    assert_eq!(out, "bool(false)\nbool(true)\nbool(false)\n");
}


/// Regression for #397: switch with a Mixed subject holding a float must use
/// loose equality, not integer truncation. `switch(1.5) { case 1: ...; case
/// 1.5: ... }` must match `case 1.5`.
#[test]
fn test_switch_mixed_float_subject() {
    let out = compile_and_run(
        r#"<?php
function classify($x) {
    switch ($x) {
        case 1:   return "int-one";
        case 1.5: return "onefive";
        default:  return "other";
    }
}
echo classify(1.5), "\n";
"#,
    );
    assert_eq!(out, "onefive\n");
}


/// Regression for #397: switch with a Mixed subject holding an int must still
/// match int cases correctly (no regression from the Mixed routing change).
#[test]
fn test_switch_mixed_int_subject() {
    let out = compile_and_run(
        r#"<?php
function classify($x) {
    switch ($x) {
        case 1:   return "int-one";
        case 1.5: return "onefive";
        default:  return "other";
    }
}
echo classify(1), "\n";
echo classify(2), "\n";
"#,
    );
    assert_eq!(out, "int-one\nother\n");
}


/// Issue #548, the relational sibling of the #397 family: `>`/`>=`/`<`/`<=`/`<=>` on a Mixed
/// box holding a float must compare numerically, never through an int cast.
///
/// The int cast is architecture-divergent exactly where it matters. A float past the int64
/// range converts with `fcvtzs` on ARM64, which SATURATES — so `1.84e19` became `INT64_MAX`
/// and `> 0` was accidentally right — and with `cvttsd2si` on x86_64, which produces the
/// "integer indefinite" `INT64_MIN`, so the same program answered `false` there. Both diverge
/// from PHP, which compares as float.
///
/// `PHP_INT_MAX * 2` is the overflow shape from the report (it promotes to float). The
/// `PHP_INT_MAX` comparisons are the cases ARM64 got wrong too, so this fails on either target
/// if the cast comes back, not just on the one that reported it. `1.5` keeps an in-range float
/// in the same fixture.
///
/// Each of the four relational operators is asserted on its own, because each maps to its own
/// `CmpPredicate` (`Sgt`/`Sge`/`Slt`/`Sle`) after the shared Mixed dispatch — a regression
/// isolated to one predicate would slip past a fixture that only exercises its sibling. The
/// rows are chosen so every operator has at least one case that a truncation gets WRONG:
///
/// - `<= PHP_INT_MAX` is what ARM64's saturating `fcvtzs` misses on the positive overflow
///   (`INT64_MAX <= INT64_MAX` is true where `1.84e19 <= INT64_MAX` is false);
/// - `< PHP_INT_MAX` is what x86_64's `INT64_MIN` indefinite misses on the same value;
/// - `>= PHP_INT_MIN` and `< PHP_INT_MIN` are the NEGATIVE overflow's discriminators, and
///   they work on BOTH targets: saturating or indefinite, the cast lands on `INT64_MIN`, so
///   it answers `true`/`false` where the float answers `false`/`true`;
/// - `<= 1` and `<=> 1` separate float from truncated int for the in-range `1.5`
///   (`1.5 <= 1` is false and `1.5 <=> 1` is `1`; truncated to `1`, both flip).
///
/// Every expectation is the host PHP 8.5.10 output for the same fixture.
#[test]
fn test_relational_mixed_float_compares_numerically_across_the_int64_boundary() {
    let out = compile_and_run(
        r#"<?php
function probe($m) {
    var_dump($m > 0);
    var_dump($m > PHP_INT_MAX);
    var_dump($m >= PHP_INT_MAX);
    var_dump($m >= PHP_INT_MIN);
    var_dump($m < 0);
    var_dump($m < PHP_INT_MAX);
    var_dump($m < PHP_INT_MIN);
    var_dump($m <= PHP_INT_MAX);
    var_dump($m <= 1);
    var_dump($m <=> 0);
    var_dump($m <=> 1);
    var_dump($m <=> PHP_INT_MAX);
}
$a = $argc > 0 ? PHP_INT_MAX : 0;
probe($a * 2);
probe($a * -2);
probe(1.5);
"#,
    );
    assert_eq!(
        out,
        concat!(
            // 1.8446744073709552E+19: above everything, and above INT64_MAX in particular.
            "bool(true)\nbool(true)\nbool(true)\nbool(true)\n",
            "bool(false)\nbool(false)\nbool(false)\nbool(false)\nbool(false)\n",
            "int(1)\nint(1)\nint(1)\n",
            // -1.8446744073709552E+19: below everything. `>= PHP_INT_MIN` and `< PHP_INT_MIN`
            // are the rows a cast to INT64_MIN gets wrong on every target.
            "bool(false)\nbool(false)\nbool(false)\nbool(false)\n",
            "bool(true)\nbool(true)\nbool(true)\nbool(true)\nbool(true)\n",
            "int(-1)\nint(-1)\nint(-1)\n",
            // 1.5: in range, so `<= 1` and `<=> 1` are what separate float from truncated int.
            "bool(true)\nbool(false)\nbool(false)\nbool(true)\n",
            "bool(false)\nbool(true)\nbool(false)\nbool(true)\nbool(false)\n",
            "int(1)\nint(1)\nint(-1)\n",
        )
    );
}


/// Regression for #397: `!=` (LooseNotEq) with a Mixed float operand must
/// also avoid truncation. `1.5 != 1` must be true.
#[test]
fn test_loose_neq_mixed_float_vs_int() {
    let out = compile_and_run(
        r#"<?php
function check($m) {
    var_dump($m != 1);
    var_dump($m != 1.5);
}
check(1.5);
"#,
    );
    assert_eq!(out, "bool(true)\nbool(false)\n");
}


/// Regression: loose equality with a Mixed NaN payload must preserve PHP's
/// unordered-float rule. `NAN == 1` is false and `NAN != 1` is true, including
/// on x86_64 where unordered `ucomisd` comparisons set ZF.
#[test]
fn test_loose_eq_mixed_nan_vs_int() {
    let out = compile_and_run(
        r#"<?php
function check($m) {
    var_dump($m == 1);
    var_dump($m != 1);
}
check(NAN);
"#,
    );
    assert_eq!(out, "bool(false)\nbool(true)\n");
}


/// Regression: loose equality with a Mixed string payload must use PHP
/// numeric-string rules instead of `atof`-style casts. Non-numeric strings are
/// not equal to numbers, while numeric strings compare by parsed numeric value.
#[test]
fn test_loose_eq_mixed_string_vs_number_uses_numeric_string_rules() {
    let out = compile_and_run(
        r#"<?php
function check($m) {
    var_dump($m == 0);
    var_dump($m == 0.0);
    var_dump($m != 0);
    var_dump($m == 1.5);
}
check("abc");
check("1.5");
"#,
    );
    assert_eq!(
        out,
        "bool(false)\nbool(false)\nbool(true)\nbool(false)\nbool(false)\nbool(false)\nbool(true)\nbool(true)\n"
    );
}


/// Regression: loose equality between a Mixed boolean and a number compares by
/// PHP truthiness, not by comparing `true` as `1.0`.
#[test]
fn test_loose_eq_mixed_bool_vs_number_uses_truthiness() {
    let out = compile_and_run(
        r#"<?php
function check_true($m) {
    var_dump($m == 2);
    var_dump($m == 0.5);
    var_dump($m == 0);
}
function check_false($m) {
    var_dump($m == 0.0);
    var_dump($m == 1);
}
check_true(true);
check_false(false);
"#,
    );
    assert_eq!(
        out,
        "bool(true)\nbool(true)\nbool(false)\nbool(true)\nbool(false)\n"
    );
}


/// Regression: Mixed array payloads are not loosely equal to numeric operands.
#[test]
fn test_loose_eq_mixed_array_vs_number_is_false() {
    let out = compile_and_run(
        r#"<?php
function check($m) {
    var_dump($m == 0);
    var_dump($m != 1.0);
}
check([]);
check([1]);
"#,
    );
    assert_eq!(out, "bool(false)\nbool(true)\nbool(false)\nbool(true)\n");
}


/// Regression: two empty array literals are strictly equal (deep structural `===`, not pointer
/// identity). This is the base case of the `__rt_array_strict_eq` runtime helper.
#[test]
fn test_strict_eq_empty_arrays() {
    let out = compile_and_run(
        r#"<?php
var_dump([] === []);
var_dump([] === [1]);
"#,
    );
    assert_eq!(out, "bool(true)\nbool(false)\n");
}


/// Regression: a value typed `array|false` (a runtime-Mixed union) compared against an array
/// literal must deep-compare, not compare heap pointers. Previously `$x === []` was always false.
#[test]
fn test_strict_eq_union_array_against_literal() {
    let out = compile_and_run(
        r#"<?php
function make(bool $b): array|false { return $b ? [1, 2] : false; }
$empty = make(true);
$empty = [];
var_dump($empty === []);
$xs = make(true);
var_dump($xs === [1, 2]);
var_dump($xs === [1, 3]);
var_dump($xs === [1, 2, 3]);
$no = make(false);
var_dump($no === []);
"#,
    );
    assert_eq!(
        out,
        "bool(true)\nbool(true)\nbool(false)\nbool(false)\nbool(false)\n"
    );
}


/// Regression: indexed integer arrays compare element-by-element with length sensitivity.
#[test]
fn test_strict_eq_indexed_int_arrays() {
    let out = compile_and_run(
        r#"<?php
var_dump([1, 2, 3] === [1, 2, 3]);
var_dump([1, 2, 3] === [1, 2, 4]);
var_dump([1, 2, 3] === [1, 2]);
var_dump([1, 2] === [1, 2, 3]);
"#,
    );
    assert_eq!(out, "bool(true)\nbool(false)\nbool(false)\nbool(false)\n");
}


/// Regression: string-element arrays compare by string contents, not pointer identity.
#[test]
fn test_strict_eq_string_element_arrays() {
    let out = compile_and_run(
        r#"<?php
var_dump(["a", "b"] === ["a", "b"]);
var_dump(["a", "b"] === ["a", "c"]);
var_dump(["a", "b"] === ["a"]);
"#,
    );
    assert_eq!(out, "bool(true)\nbool(false)\nbool(false)\n");
}


/// Regression: associative arrays require the same key => value pairs in the same insertion order.
#[test]
fn test_strict_eq_assoc_arrays_order_sensitive() {
    let out = compile_and_run(
        r#"<?php
var_dump(["x" => 1, "y" => 2] === ["x" => 1, "y" => 2]);
var_dump(["x" => 1, "y" => 2] === ["x" => 1, "y" => 3]);
var_dump(["x" => 1, "y" => 2] === ["x" => 1, "z" => 2]);
var_dump(["x" => 1, "y" => 2] === ["y" => 2, "x" => 1]);
"#,
    );
    assert_eq!(out, "bool(true)\nbool(false)\nbool(false)\nbool(false)\n");
}


/// Regression: nested arrays compare recursively through `__rt_mixed_strict_eq` re-entering
/// `__rt_array_strict_eq`.
#[test]
fn test_strict_eq_nested_arrays() {
    let out = compile_and_run(
        r#"<?php
var_dump([[1, 2], [3, 4]] === [[1, 2], [3, 4]]);
var_dump([[1, 2], [3, 4]] === [[1, 2], [3, 5]]);
var_dump([["a" => [1]]] === [["a" => [1]]]);
var_dump([["a" => [1]]] === [["a" => [2]]]);
"#,
    );
    assert_eq!(out, "bool(true)\nbool(false)\nbool(true)\nbool(false)\n");
}


/// Regression: heterogeneous arrays (mixed element types, stored as boxed Mixed slots) compare
/// with full per-element type precision.
#[test]
fn test_strict_eq_heterogeneous_arrays() {
    let out = compile_and_run(
        r#"<?php
var_dump([1, "a", 3] === [1, "a", 3]);
var_dump([1, "a", 3] === [1, "b", 3]);
var_dump([1, "a", 3] === [1, "a", 4]);
"#,
    );
    assert_eq!(out, "bool(true)\nbool(false)\nbool(false)\n");
}


/// Regression: `!==` is the negation of the deep `===` for arrays.
#[test]
fn test_strict_not_eq_arrays() {
    let out = compile_and_run(
        r#"<?php
var_dump([1, 2] !== [1, 3]);
var_dump([1, 2] !== [1, 2]);
var_dump(["a" => 1] !== ["a" => 1]);
"#,
    );
    assert_eq!(out, "bool(true)\nbool(false)\nbool(false)\n");
}

/// Verifies a single `.` chain whose result exceeds the shared 64 KiB concat scratch buffer keeps
/// every byte instead of writing past the scratch end into the adjacent BSS globals. This exact
/// program used to segfault before `__rt_concat` reserved bounded destination storage.
#[test]
fn test_concat_result_larger_than_concat_scratch() {
    let out = compile_and_run(
        r#"<?php
$long = str_repeat("Z", 100000);
$s = "A" . $long . "B";
echo strlen($s), "|", $s[0], "|", $s[100001];
"#,
    );
    assert_eq!(out, "100002|A|B");
}

/// Verifies an int converted while a scratch-backed string fills the 64 KiB concat scratch does
/// not overwrite it. `__rt_itoa` used to wrap its 21-byte window to offset 0, writing the digits
/// into bytes 18..20 of the live left operand (`zzz…123zzz…`); it now uses a spill slot. A digest
/// formatted while the scratch is that full used to run past its end; it now reserves its bytes.
#[test]
fn test_large_scratch_operand_survives_int_conversion() {
    let out = compile_and_run(
        r#"<?php
$n = $argc + 122;
$a = str_repeat("z", 65520) . $n . $n;
echo strlen($a), "|", substr_count($a, "z"), "|", substr($a, 0, 22), "|", substr($a, -8);
$b = str_pad("", 65530, "x") . $n . strrev("yy") . $n;
echo "|", substr_count($b, "x"), "|", substr($b, -10);
echo "|", md5(strtoupper(str_repeat("b", 65530)) . "x");
"#,
    );
    assert_eq!(
        out,
        "65526|65520|zzzzzzzzzzzzzzzzzzzzzz|zz123123|65530|xx123yy123|32dc44b1be62426973fc0eee6f69a692"
    );
}


/// Verifies a `.=` accumulation loop that grows well past the 64 KiB concat scratch buffer stays
/// byte-exact. Every append beyond the scratch capacity takes the heap fallback, and the appended
/// result is taken over in place by `__rt_str_persist` so the loop does not exhaust the heap.
#[test]
fn test_concat_assign_loop_past_concat_scratch() {
    let out = compile_and_run(
        r#"<?php
$s = "";
for ($i = 0; $i < 200; $i++) { $s .= str_repeat("ab", 250); }
echo strlen($s), "|", substr($s, 0, 4), "|", substr($s, -4);
"#,
    );
    assert_eq!(out, "100000|abab|abab");
}


/// Verifies a `.=` accumulation loop that grows past one mebibyte — more than sixteen times the
/// concat scratch capacity — produces the exact PHP result. This is the shape reported as `.=`
/// heap corruption around 30 KB.
#[test]
fn test_concat_assign_loop_past_one_mebibyte() {
    let out = compile_and_run(
        r#"<?php
$s = "";
for ($i = 0; $i < 1500; $i++) { $s .= str_repeat("xy", 500); }
echo strlen($s), "|", substr($s, 0, 4), "|", substr($s, -4), "|", $s[1499999];
"#,
    );
    assert_eq!(out, "1500000|xyxy|xyxy|y");
}


/// Verifies an oversized concat result survives another string builtin running in between and a
/// later large allocation, which is the classic concat-scratch invalidation shape: a scratch-backed
/// result would have been overwritten, a heap-backed one must stay intact.
#[test]
fn test_concat_result_survives_later_string_work() {
    let out = compile_and_run(
        r#"<?php
$a = str_repeat("a", 40000);
$b = str_repeat("b", 40000);
$s = $a . $b;
$t = strtoupper($a);
$u = $s . $t;
$v = str_repeat("z", 70000);
echo strlen($s), "|", strlen($u), "|", $s[0], $s[39999], $s[40000], $s[79999];
echo "|", $u[0], $u[80000], $u[119999], "|", strlen($v);
"#,
    );
    assert_eq!(out, "80000|120000|aabb|aAA|70000");
}


/// Verifies `<>` behaves exactly like `!=` at runtime, including the loose numeric-string
/// comparison and array comparison cases. Expected output matches `php -r` on 8.4.
#[test]
fn test_angle_not_equal_matches_not_equal() {
    let out = compile_and_run(
        r#"<?php
var_dump(1 <> 2);
var_dump(1 <> 1);
var_dump("1" <> 1);
var_dump(1 + 1 <> 2);
var_dump(true <> false);
var_dump([1, 2] <> [1, 3]);
$a = 5;
var_dump($a <> 5, $a <> 6);
"#,
    );
    assert_eq!(
        out,
        "bool(true)\nbool(false)\nbool(false)\nbool(false)\nbool(true)\nbool(true)\nbool(false)\nbool(true)\n"
    );
}


/// Verifies `< >` separated by whitespace is still two relational operators, so the
/// `<>` token does not swallow chained comparisons such as `(1 < 2) > 0`.
#[test]
fn test_angle_not_equal_does_not_capture_spaced_comparisons() {
    let out = compile_and_run("<?php var_dump((1 < 2) > 0);");
    assert_eq!(out, "bool(true)\n");
}

/// Verifies ordered runtime string comparisons use lexicographic PHP byte-string ordering.
#[test]
fn test_runtime_ordered_string_comparisons() {
    let out = compile_and_run(
        r#"<?php
function compare_strings(string $left, string $right): void {
    echo $left < $right ? '1' : '0';
    echo $left <= $right ? '1' : '0';
    echo $left > $right ? '1' : '0';
    echo $left >= $right ? '1' : '0';
    echo $left <=> $right;
}
compare_strings('abc', 'abd');
echo '|';
compare_strings('same', 'same');
"#,
    );
    assert_eq!(out, "1100-1|01010");
}

/// Verifies gradual and cross-type ordered comparisons use PHP's runtime comparison table.
#[test]
fn test_runtime_gradual_ordered_comparisons() {
    let out = compile_and_run(
        r#"<?php
function compare_gradual(mixed $left, mixed $right): void {
    echo $left < $right ? '1' : '0', ':', $left <=> $right;
}
compare_gradual('a', 'b');
echo '|';
compare_gradual(0, 'a');
"#,
    );
    assert_eq!(out, "1:-1|1:-1");
}

/// Verifies PHP string `&`, `|`, and `^` operate byte-wise with their distinct length rules,
/// including a scratch-backed left operand whose right side performs a call.
#[test]
fn test_runtime_string_bitwise_operators() {
    let out = compile_and_run(
        r#"<?php
function string_bits(string $left, string $right): void {
    echo bin2hex($left & $right), ';';
    echo bin2hex($left | $right), ';';
    echo bin2hex($left ^ $right);
}
function right_bits(): string { return 'xy'; }
string_bits('ABC', 'xy');
echo '|';
string_bits('A', 'xyz');
echo '|', bin2hex(('A'.'B') | right_bits());
"#,
    );
    assert_eq!(out, "4040;797b43;393b|40;79797a;39|797b");
}

/// Verifies gradual bitwise operands choose byte-string behavior only when both runtime values
/// are strings and otherwise follow PHP's integer coercion path.
#[test]
fn test_runtime_gradual_bitwise_operators() {
    let out = compile_and_run(
        r#"<?php
function gradual_bits(mixed $left, mixed $right): void {
    var_dump($left & $right);
    var_dump($left | $right);
    var_dump($left ^ $right);
}
gradual_bits('A', 'x');
gradual_bits('3', 1);
"#,
    );
    assert_eq!(
        out,
        "string(1) \"@\"\nstring(1) \"y\"\nstring(1) \"9\"\nint(1)\nint(3)\nint(2)\n"
    );
}

/// Verifies bitwise and shift operators apply PHP's integer coercion to concrete floats and
/// boxed numeric unions.
#[test]
fn test_runtime_float_bitwise_and_shift_operators() {
    let out = compile_and_run(
        r#"<?php
function numericUnion(bool $fractional): int|float {
    return $fractional ? 8.9 : 3;
}
echo (3.9 & 1), ":", (8.9 >> 1), ":", (1.9 << 2), "|";
echo (numericUnion(true) >> 1), ":", (numericUnion(false) & 1);
"#,
    );
    assert_eq!(out, "1:4:4|4:1");
}

/// Verifies PHP byte-string offset assignment uses copy-on-write, relative negative offsets,
/// positive-offset space extension, numeric string offsets, and the first replacement byte.
#[test]
fn test_runtime_string_offset_assignment() {
    let out = compile_and_run(
        r#"<?php
function replacement(): string { return 'YZ'; }
$value = 'abc';
$copy = $value;
$value[1] = 'Z';
echo $value, '|', $copy;
$value[-1] = 'Q';
echo '|', $value;
$value[5] = replacement();
echo '|', $value, '|', strlen($value);
$value['0'] = '!';
echo '|', $value;
"#,
    );
    assert_eq!(out, "aZc|abc|aZQ|aZQ  Y|6|!ZQ  Y");
}

/// Verifies a string offset write through a local that is only known as boxed `mixed` (an
/// untyped parameter, a value that is sometimes `false`) reaches the string, while the same
/// statement on an array still writes the element.
///
/// The write had no lowering for a boxed container holding a string and was dropped silently, so
/// `function up($s) { $s[0] = 'H'; return $s; }` returned its argument unchanged and
/// symfony/polyfill-mbstring's `mb_convert_case()` upper-cased nothing. Oracle: php 8.5.
#[test]
fn test_string_offset_write_through_a_boxed_mixed_local() {
    let out = compile_and_run(
        r#"<?php
function first($s) { $s[0] = 'H'; return $s; }
function at($s, $i) { $s[$i] = 'Z'; return $s; }
function back($s) { $s[-1] = 'Q'; return $s; }
function wide($s) { $s[5] = 'Q'; return $s; }
function upper($s) {
    $map = ['h' => 'H', 'e' => 'E', 'l' => 'L', 'o' => 'O'];
    $len = strlen($s);
    $i = 0;
    while ($i < $len) {
        $c = substr($s, $i, 1);
        if (isset($map[$c])) {
            $n = $i + 1;
            $u = $map[$c];
            do {
                $s[--$n] = $u[0];
            } while ($n > $i);
        }
        $i++;
    }
    return $s;
}
echo first('hello'), '|', first([1, 2])[0] === 'H' ? 'arr' : 'bad', '|', at('abc', 1), '|', json_encode(at([1, 2], 1));
echo '|', back('abc'), '|', json_encode(wide('abc')), '|', upper('hello');
"#,
    );
    assert_eq!(out, "Hello|arr|aZc|[1,\"Z\"]|abQ|\"abc  Q\"|HELLO");
}


/// Verifies `<<` with a shift count of 64 or more yields `0` instead of masking the count.
///
/// Raw AArch64 `lsl` / x86_64 `shl` by register mask the count to six bits, so `1 << 64` used
/// to produce `1` and `1 << 100` produced `68719476736`. Operands go through `$argc` so the
/// constant folders cannot evaluate the shift at compile time.
#[test]
fn test_shift_left_count_at_or_above_word_size_is_zero() {
    let out = compile_and_run(
        r#"<?php
$n = $argc;
var_dump((1 * $n) << (64 * $n));
var_dump((1 * $n) << (100 * $n));
var_dump((-8 * $n) << (64 * $n));
var_dump((1 * $n) << (63 * $n));
"#,
    );
    assert_eq!(
        out,
        "int(0)\nint(0)\nint(0)\nint(-9223372036854775808)\n"
    );
}


/// Verifies `>>` with a shift count of 64 or more saturates to a full sign fill like PHP.
///
/// PHP yields `0` for a non-negative value and `-1` for a negative one; the masked hardware
/// shift produced whatever `count % 64` happened to give.
#[test]
fn test_shift_right_count_at_or_above_word_size_saturates_to_sign() {
    let out = compile_and_run(
        r#"<?php
$n = $argc;
var_dump((8 * $n) >> (64 * $n));
var_dump((-8 * $n) >> (64 * $n));
var_dump((-8 * $n) >> (100 * $n));
var_dump((-1 * $n) >> (64 * $n));
var_dump(PHP_INT_MIN >> (65 * $n));
"#,
    );
    assert_eq!(out, "int(0)\nint(-1)\nint(-1)\nint(-1)\nint(-1)\n");
}


/// Verifies ordinary in-range shift counts are unaffected by the PHP shift guards.
#[test]
fn test_shift_in_range_counts_are_unchanged() {
    let out = compile_and_run(
        r#"<?php
$n = $argc;
echo (1 * $n) << (0 * $n), "|", (1 * $n) << (3 * $n), "|", (-8 * $n) >> (2 * $n);
$a = 5; $a <<= (2 * $n);
$b = 40; $b >>= (3 * $n);
echo "|", $a, "|", $b;
"#,
    );
    assert_eq!(out, "1|8|-2|20|5");
}


/// Verifies `PHP_INT_MIN % -1` evaluates to `0` on both supported targets.
///
/// x86_64 `idiv` raises `#DE` (SIGFPE) for that operand pair, so the lowering must answer the
/// `-1` divisor without reaching the divide unit; AArch64's `sdiv`/`msub` already wraps to `0`.
#[test]
fn test_int_min_modulo_negative_one_is_zero() {
    let out = compile_and_run(
        r#"<?php
$n = $argc;
$min = intdiv(PHP_INT_MIN, $n);
var_dump($min % (-1 * $n));
var_dump((-7 * $n) % (-1 * $n));
var_dump((7 * $n) % (-3 * $n));
"#,
    );
    assert_eq!(out, "int(0)\nint(0)\nint(1)\n");
}


/// Verifies PHP 8's `==` table for an array against a non-array operand.
///
/// An array converts to bool only against `null`/`bool` (`[] == null` and
/// `[] == false` are true, `[0] == true` is true), and is never loosely equal to
/// an int, float or string — `[] == 0` and `[1] == "1"` are both false. Values are
/// derived from `$argc` so the comparison survives AST folding and exercises the
/// EIR backend path.
#[test]
fn test_loose_equality_array_versus_scalar() {
    let out = compile_and_run(
        r#"<?php
$n = $argc;
$e = [];
$a = [1, 2, $n];
var_dump($e == null, $e == false, $e == true, $e == 0, $e == "");
var_dump([0 * $n] == true, [$n] == "1", 1 == [$n], $a == null);
"#,
    );
    assert_eq!(
        out,
        "bool(true)\nbool(true)\nbool(false)\nbool(false)\nbool(false)\n\
         bool(true)\nbool(false)\nbool(false)\nbool(false)\n"
    );
}


/// Verifies PHP's order-independent `==` between two arrays.
///
/// `==` requires equal counts and, for every key of the left array, the same key on
/// the right with a loosely equal value: `["a"=>1,"b"=>2] == ["b"=>2,"a"=>1]` is
/// true while `[1,2] == [2=>1,3=>2]` is false. `["a"=>null] == ["b"=>null]` pins
/// that a MISSING key never matches a stored `null`.
#[test]
fn test_loose_equality_array_versus_array() {
    let out = compile_and_run(
        r#"<?php
$n = $argc;
$a = [1, 2, $n];
$b = [1, 2, $n];
$c = [$n + 9, 2, 1];
var_dump($a == $b, $a == $c, $a != $c, $a == [1, 2]);
var_dump(["a" => $n, "b" => 2] == ["b" => 2, "a" => $n]);
var_dump([1, 2] == [2 => 1, 3 => 2]);
var_dump([[1, $n], [3]] == [[1, $n], [3]], [[1, $n], [3]] == [[1, $n], [4]]);
var_dump([null] == [0 * $n], ["a" => null] == ["b" => null]);
"#,
    );
    assert_eq!(
        out,
        "bool(true)\nbool(false)\nbool(true)\nbool(false)\n\
         bool(true)\nbool(false)\n\
         bool(true)\nbool(false)\n\
         bool(true)\nbool(false)\n"
    );
}


/// Verifies statement-position `++`/`--` on `$this` members, in both prefix and postfix
/// spelling, over an int property, an array-element property, and a float property.
/// Regression for the parser accepting `$obj->n++` but rejecting `$this->n++`.
#[test]
fn test_incdec_on_this_members() {
    let out = compile_and_run(
        r#"<?php
class C {
    public int $n = 0;
    public array $arr = [1, 2];
    public float $f = 1.5;
    public function bumpPost(): void { $this->n++; }
    public function bumpPre(): void { ++$this->n; }
    public function dropPost(): void { $this->n--; }
    public function dropPre(): void { --$this->n; }
    public function bumpElem(): void { $this->arr[0]++; }
    public function bumpElemPre(): void { ++$this->arr[1]; }
    public function bumpFloat(): void { $this->f++; }
}
$c = new C();
$c->bumpPost(); $c->bumpPre(); $c->bumpPost();
echo $c->n, "|";
$c->dropPost(); $c->dropPre();
echo $c->n, "|";
$c->bumpElem(); $c->bumpElemPre();
echo $c->arr[0], ",", $c->arr[1], "|";
$c->bumpFloat();
echo $c->f;
"#,
    );
    assert_eq!(out, "3|1|2,3|2.5");
}


/// Verifies `++`/`--` on a string-valued property performs PHP's string increment instead of
/// coercing the value to a number. This is the property equivalent of a local string `++` and
/// the behavior FFI relies on for `$charCData->cdata++`.
#[test]
fn test_incdec_on_string_members_uses_string_semantics() {
    let out = compile_and_run(
        r#"<?php
class Holder { public string $value = "a"; }
$holder = new Holder();
$holder->value++;
echo $holder->value, "|";
++$holder->value;
echo $holder->value, "\n";
$dynamic = new stdClass();
$dynamic->value = "x";
$dynamic->value++;
echo $dynamic->value;
"#,
    );
    assert_eq!(out, "b|c\ny");
}


/// Verifies prefix `++`/`--` in statement position on the complex targets that previously
/// only worked in postfix spelling: object properties and array elements.
#[test]
fn test_prefix_incdec_on_complex_targets() {
    let out = compile_and_run(
        r#"<?php
class C { public int $n = 0; public array $arr = [1, 2]; }
$c = new C();
++$c->n; ++$c->n; --$c->n; ++$c->arr[0];
echo $c->n, ",", $c->arr[0], "|";
$a = [1, 2];
++$a[0]; --$a[1];
echo $a[0], ",", $a[1], "|";
$x = 1; ++$x; $x++;
echo $x;
"#,
    );
    assert_eq!(out, "1,2|2,1|3");
}


/// Verifies `$this` member increments still work inside nested control flow, where the
/// statement parser is re-entered from a loop or conditional body.
#[test]
fn test_incdec_on_this_members_inside_control_flow() {
    let out = compile_and_run(
        r#"<?php
class C {
    public int $n = 0;
    public function run(): void { for ($i = 0; $i < 3; $i++) { $this->n++; } }
}
$c = new C();
$c->run();
echo $c->n, "|";
while ($c->n < 5) { $c->n++; }
echo $c->n;
"#,
    );
    assert_eq!(out, "3|5");
}


/// Verifies `++`/`--` on float locals in every spelling, including the value each form
/// returns and the IEEE edge cases. Expected output matches `php -r` on 8.4.
#[test]
fn test_incdec_on_float_locals() {
    let out = compile_and_run(
        r#"<?php
$f = 1.5; $f++; var_dump($f);
$g = 1.5; $g--; var_dump($g);
$h = -0.5; ++$h; var_dump($h);
$i = 2.25; --$i; var_dump($i);
$j = 1.5; var_dump($j++); var_dump($j);
$k = 1.5; var_dump(++$k); var_dump($k);
$m = 1.0e308; $m++; var_dump($m);
$inf = INF; $inf++; var_dump($inf);
$nan = NAN; $nan++; var_dump($nan);
"#,
    );
    assert_eq!(
        out,
        "float(2.5)\nfloat(0.5)\nfloat(0.5)\nfloat(1.25)\nfloat(1.5)\nfloat(2.5)\n\
         float(2.5)\nfloat(2.5)\nfloat(1.0E+308)\nfloat(INF)\nfloat(NAN)\n"
    );
}


/// Verifies a float local incremented in a loop accumulates like PHP, so the float
/// increment path also works when the local is register-allocated across a loop.
#[test]
fn test_float_increment_in_loop() {
    let out = compile_and_run(
        r#"<?php
$l = 0.1;
for ($n = 0; $n < 3; $n++) { $l++; }
var_dump($l);
"#,
    );
    assert_eq!(out, "float(3.1)\n");
}


/// Verifies PHP's perl-style string increment, including the alphanumeric carry
/// (`"az"` → `"ba"`, `"Zz"` → `"AAa"`, `"zz"` → `"aaa"`), the numeric-string retype
/// (`"9"` → `int(10)`, `"1.5"` → `float(2.5)`), the empty-string rule (`""` → `"1"`),
/// and the non-alphanumeric stop (`"a-"` is unchanged while `"-a"` becomes `"-b"`).
/// Expected values are `LC_ALL=C php 8.4.20`'s; its `E_DEPRECATED` lines go to stderr, which
/// `compile_and_run` does not read (`test_string_incdec_diagnostics_match_php` asserts them).
#[test]
fn test_string_increment_matches_php() {
    let out = compile_and_run(
        r#"<?php
$a = "az"; $a++; var_dump($a);
$b = "Zz"; $b++; var_dump($b);
$c = "a9"; $c++; var_dump($c);
$d = "z";  $d++; var_dump($d);
$e = "Az"; $e++; var_dump($e);
$f = "zz"; $f++; var_dump($f);
$g = "A";  $g++; var_dump($g);
$h = "";   $h++; var_dump($h);
$i = "9";  $i++; var_dump($i);
$j = "a-"; $j++; var_dump($j);
$k = "-a"; $k++; var_dump($k);
$l = "9z"; $l++; var_dump($l);
$m = "1.5"; $m++; var_dump($m);
$n = "0x1A"; $n++; var_dump($n);
$o = "1e3"; $o++; var_dump($o);
"#,
    );
    assert_eq!(
        out,
        "string(2) \"ba\"\nstring(3) \"AAa\"\nstring(2) \"b0\"\nstring(2) \"aa\"\n\
         string(2) \"Ba\"\nstring(3) \"aaa\"\nstring(1) \"B\"\nstring(1) \"1\"\n\
         int(10)\nstring(2) \"a-\"\nstring(2) \"-b\"\nstring(3) \"10a\"\n\
         float(2.5)\nstring(4) \"0x1B\"\nfloat(1001)\n"
    );
}


/// Verifies PHP's string decrement: a non-numeric string is left ALONE (unlike `++`),
/// a numeric string decrements numerically and retypes, and the empty string becomes
/// `int(-1)`. Expected output is `LC_ALL=C php 8.4.20` without its deprecation lines.
#[test]
fn test_string_decrement_matches_php() {
    let out = compile_and_run(
        r#"<?php
$a = "az"; $a--; var_dump($a);
$b = "9";  $b--; var_dump($b);
$c = "";   $c--; var_dump($c);
$d = "1.5"; $d--; var_dump($d);
$e = "0";  $e--; var_dump($e);
"#,
    );
    assert_eq!(
        out,
        "string(2) \"az\"\nint(8)\nint(-1)\nfloat(0.5)\nint(-1)\n"
    );
}


/// Verifies php 8.5's `++`/`--` diagnostics and the kernel on every kind of place: a local, an
/// array element and a static property (statement, postfix and prefix forms), reaching a user
/// error handler with php's message, level and line. Expected output is `php -n` 8.5.10.
#[test]
fn test_string_incdec_diagnostics_match_php() {
    let out = compile_and_run(
        r#"<?php
set_error_handler(function ($no, $msg, $file, $line) {
    echo "[$no] $msg @$line\n";
    return true;
});
class P { public static $t = 'Zz'; public static $u = 'Az'; public static $v = null; public static $n = 5; public static $e = ''; }
$x = "Az";
$x++;
var_dump($x);
$y = "Q";
$y--;
var_dump($y);
$e = "";
$e--;
var_dump($e);
$f = "";
$f++;
var_dump($f);
$n = null;
$n--;
var_dump($n);
$a = ['k' => 'Az'];
$a['k']++;
var_dump($a['k']);
P::$t++;
var_dump(P::$t);
$q = P::$u++;
var_dump($q, P::$u);
--P::$t;
var_dump(P::$t);
P::$v--;
var_dump(P::$v);
P::$v++;
var_dump(P::$v);
P::$n++;
$r = P::$n--;
var_dump($r, P::$n);
P::$e--;
var_dump(P::$e);
$ok = "5";
$ok++;
var_dump($ok);
foreach (["a", "9z"] as $s) {
    $z = $s;
    $z++;
    var_dump($z);
}
"#,
    );
    let increment = "[8192] Increment on non-numeric string is deprecated, use str_increment() instead";
    let decrement = "[8192] Decrement on non-numeric string has no effect and is deprecated";
    let empty = "[8192] Decrement on empty string is deprecated as non-numeric";
    let null = "[2] Decrement on type null has no effect, this will change in the next major version of PHP";
    let expected = format!(
        "{increment} @8\nstring(2) \"Ba\"\n{decrement} @11\nstring(1) \"Q\"\n{empty} @14\nint(-1)\n\
         {increment} @17\nstring(1) \"1\"\n{null} @20\nNULL\n{increment} @23\nstring(2) \"Ba\"\n\
         {increment} @25\nstring(3) \"AAa\"\n{increment} @27\nstring(2) \"Az\"\nstring(2) \"Ba\"\n\
         {decrement} @29\nstring(3) \"AAa\"\n{null} @31\nNULL\nint(1)\nint(6)\nint(5)\n\
         {empty} @38\nint(-1)\nint(6)\n{increment} @45\nstring(1) \"b\"\n\
         {increment} @45\nstring(3) \"10a\"\n"
    );
    assert_eq!(out, expected);
}

/// Verifies `++`/`--` on declared `int`, `float` and `?int` static properties and an untyped float
/// one: the numeric guard is decided at compile time for the declared types and the results are
/// php's, in the statement, postfix and prefix forms. Expected output is `php -n` 8.5.10.
#[test]
fn test_typed_static_property_incdec_matches_php() {
    let out = compile_and_run(
        r#"<?php
class T { public static int $i = 5; public static float $f = 1.5; public static ?int $n = null; public static $u = 2.5; }
T::$i++;
$a = T::$i++;
--T::$i;
$b = T::$f--;
T::$f--;
T::$n++;
T::$u++;
$c = ++T::$i;
var_dump(T::$i, $a, $b, T::$f, T::$n, T::$u, $c);
"#,
    );
    assert_eq!(
        out,
        "int(7)\nint(6)\nfloat(1.5)\nfloat(-0.5)\nint(1)\nfloat(3.5)\nint(7)\n"
    );
}

/// Verifies `++`/`--` on an instance property: a string or null steps by php's kernel, a number
/// by `± 1`, a typed property keeps its type, and a magic accessor runs `__get` and `__set`
/// exactly once per operator, in the statement form and in both expression forms.
/// Expected output is `php -n` 8.5.10.
#[test]
fn test_instance_property_incdec_matches_php_with_one_getter_call() {
    let out = compile_and_run(
        r#"<?php
set_error_handler(function ($no, $msg, $file, $line) {
    echo "[$no] $msg @$line\n";
    return true;
});
class Plain { public $s = 'Az'; public $n = 5; public $z = null; public int $t = 1; public ?string $q = 'zz'; }
class Magic {
    public int $gets = 0;
    public int $sets = 0;
    private array $data = ['s' => 'Az', 'n' => 5, 'z' => null];
    public function __get($k) { $this->gets++; return $this->data[$k]; }
    public function __set($k, $v) { $this->sets++; $this->data[$k] = $v; }
    public function __isset($k) { return isset($this->data[$k]); }
    public function raw($k) { return $this->data[$k]; }
}
$p = new Plain;
$p->s++;
var_dump($p->s);
$r = $p->s++;
var_dump($r, $p->s);
$r = ++$p->s;
var_dump($r, $p->s);
$p->n++; $p->n--; $r = $p->n++; var_dump($r, $p->n);
$p->z++; var_dump($p->z);
$p->z = null; $p->z--; var_dump($p->z);
$p->t++; $r = $p->t++; var_dump($r, $p->t);
$p->q++; var_dump($p->q);
$m = new Magic;
$m->s++;
echo "s=", $m->raw('s'), " gets=", $m->gets, " sets=", $m->sets, "\n";
$r = $m->s++;
echo "r=$r s=", $m->raw('s'), " gets=", $m->gets, " sets=", $m->sets, "\n";
$r = ++$m->s;
echo "r=$r s=", $m->raw('s'), " gets=", $m->gets, " sets=", $m->sets, "\n";
$m->n++;
$r = $m->n--;
echo "r=$r n=", $m->raw('n'), " gets=", $m->gets, " sets=", $m->sets, "\n";
$m->z--;
echo "z=", var_export($m->raw('z'), true), " gets=", $m->gets, " sets=", $m->sets, "\n";
$r = --$m->n;
echo "r=$r n=", $m->raw('n'), " gets=", $m->gets, " sets=", $m->sets, "\n";
"#,
    );
    let increment = "[8192] Increment on non-numeric string is deprecated, use str_increment() instead";
    let null = "[2] Decrement on type null has no effect, this will change in the next major version of PHP";
    let expected = format!(
        "{increment} @17\nstring(2) \"Ba\"\n{increment} @19\nstring(2) \"Ba\"\nstring(2) \"Bb\"\n\
         {increment} @21\nstring(2) \"Bc\"\nstring(2) \"Bc\"\nint(5)\nint(6)\nint(1)\n\
         {null} @25\nNULL\nint(2)\nint(3)\n{increment} @27\nstring(3) \"aaa\"\n\
         {increment} @29\ns=Ba gets=1 sets=1\n{increment} @31\nr=Ba s=Bb gets=2 sets=2\n\
         {increment} @33\nr=Bc s=Bc gets=3 sets=3\nr=6 n=5 gets=5 sets=5\n\
         {null} @38\nz=NULL gets=6 sets=6\nr=4 n=4 gets=7 sets=7\n"
    );
    assert_eq!(out, expected);
}

/// Verifies a numeric operand never raises a `++`/`--` diagnostic: neither a numeric string,
/// an int, nor a numeric static property, whatever the php profile.
#[test]
fn test_numeric_incdec_raises_no_diagnostic() {
    let out = compile_and_run(
        r#"<?php
set_error_handler(function ($no, $msg) { echo "[$no] $msg\n"; return true; });
class C { public static $i = 0; public static $s = "7"; }
$n = "5"; $n++;
$i = 9; $i--;
C::$i++;
C::$s++;
var_dump($n, $i, C::$i, C::$s);
"#,
    );
    assert_eq!(out, "int(6)\nint(8)\nint(1)\nint(8)\n");
}

/// Verifies the marker that tells a property `++;` statement from `+= 1` survives the AST
/// optimizer and every pass up to EIR lowering: a string steps by php's carry (`"Az"++` is
/// `"Ba"`), a null decrement stays null, on instance and static properties, at top level, in a
/// method and in a loop, where each statement keeps its own diagnostic line. Expected output is
/// `php -n` 8.5.10.
#[test]
fn test_property_incdec_marker_survives_the_optimizer_passes() {
    let out = compile_and_run(
        r#"<?php
set_error_handler(function ($no, $msg, $file, $line) {
    echo "[$no] $msg @$line\n";
    return true;
});
class S { public static $t = "Az"; public static $n = null; public $p = "Az"; public $q = null; public $i = 5;
    function run() { $this->p++; $this->q--; $this->i++; echo $this->p, '|', var_export($this->q, true), '|', $this->i, "\n"; } }
$o = new S;
$o->p = "Az";
$o->p++;
var_dump($o->p);
$o->q = null;
$o->q--;
var_dump($o->q);
S::$t++;
var_dump(S::$t);
S::$n--;
var_dump(S::$n);
(new S)->run();
function f(S $s) { for ($k = 0; $k < 2; $k++) { $s->p++; S::$t--; } return $s->p; }
var_dump(f(new S), S::$t);
"#,
    );
    let increment = "[8192] Increment on non-numeric string is deprecated, use str_increment() instead";
    let decrement = "[8192] Decrement on non-numeric string has no effect and is deprecated";
    let null = "[2] Decrement on type null has no effect, this will change in the next major version of PHP";
    let expected = format!(
        "{increment} @10\nstring(2) \"Ba\"\n{null} @13\nNULL\n{increment} @15\nstring(2) \"Ba\"\n\
         {null} @17\nNULL\n{increment} @7\n{null} @7\nBa|NULL|6\n\
         {increment} @20\n{decrement} @20\n{increment} @20\n{decrement} @20\n\
         string(2) \"Bb\"\nstring(2) \"Ba\"\n"
    );
    assert_eq!(out, expected);
}

/// Verifies `++`/`--` on a bool leaves it unchanged and raises php's "has no effect" warning, on
/// a local, an array element, an instance, typed and static property, a runtime-named property
/// and a reference, in the statement, postfix and prefix forms. Expected output is `php -n` 8.5.
#[test]
fn test_bool_incdec_warns_and_keeps_the_value_like_php() {
    let out = compile_and_run(
        r#"<?php
set_error_handler(function ($no, $msg, $file, $line) {
    $tail = ' on type bool has no effect, this will change in the next major version of PHP';
    echo $no, ':', $msg === 'Increment' . $tail ? 'inc' : ($msg === 'Decrement' . $tail ? 'dec' : $msg), "@$line|";
    return true;
});
class B { public $b = true; public bool $tb = false; public static $sb = true; }
$o = new B;
$l = true; $l++; var_dump($l);
$l = false; $l--; var_dump($l);
$l = true; $r = $l++; var_dump($r, $l);
$l = false; $r = ++$l; var_dump($r, $l);
$a = ['k' => true]; $a['k']++; var_dump($a['k']);
$a['k']--; var_dump($a['k']);
$o->b++; var_dump($o->b);
$r = $o->b--; var_dump($r, $o->b);
$o->tb++; var_dump($o->tb);
B::$sb++; var_dump(B::$sb);
$r = ++B::$sb; var_dump($r);
$n = 'b'; $o->$n++; var_dump($o->b);
$ref = &$l; $ref++; var_dump($l);
"#,
    );
    assert_eq!(
        out,
        "2:inc@9|bool(true)\n2:dec@10|bool(false)\n2:inc@11|bool(true)\nbool(true)\n2:inc@12|bool(false)\n\
         bool(false)\n2:inc@13|bool(true)\n2:dec@14|bool(true)\n2:inc@15|bool(true)\n2:dec@16|bool(true)\n\
         bool(true)\n2:inc@17|bool(false)\n2:inc@18|bool(true)\n2:inc@19|bool(true)\n2:inc@20|bool(true)\n\
         2:inc@21|bool(false)\n"
    );
}

/// Verifies a runtime-named property read, `+=`, `++` and `--` on a class with `__get`/`__set`
/// calls the accessors like php (a read through a `mixed` receiver included), also when the
/// program writes a runtime-named property, which gives the class a per-instance hash the read
/// must consult before `__get`. Expected output is `php -n` 8.5.
#[test]
fn test_runtime_named_magic_property_updates_call_get_and_set_like_php() {
    let out = compile_and_run(
        r#"<?php
class M { private $d = ['x' => 5];
  function __get($k) { echo "get $k|"; return $this->d[$k]; }
  function __set($k, $v) { echo "set $k=$v|"; $this->d[$k] = $v; } }
function readMixed(mixed $m, string $n) { return $m->$n; }
function writeMixed(mixed $m, string $n) { $m->$n = 9; }
$m = new M; $n = 'x';
echo readMixed($m, $n), "\n";
writeMixed($m, $n); echo "\n";
$m->$n += 1; echo "\n";
$m->$n++; echo "\n";
$u = $m->$n++; echo $u, "\n";
$u = ++$m->$n; echo $u, "\n";
$u = $m->$n--; echo $u, "\n";
function upMixed(mixed $o, string $k) { $o->$k += 2; $o->$k++; return ++$o->$k; }
echo upMixed($m, $n), "\n";
"#,
    );
    assert_eq!(
        out,
        "get x|5\nset x=9|\nget x|set x=10|\nget x|set x=11|\nget x|set x=12|11\nget x|set x=13|13\n\
         get x|set x=12|13\nget x|set x=14|get x|set x=15|get x|set x=16|16\n"
    );
}

/// Verifies `+=`, `++`, `--` and `$m->$n++` on runtime-named properties of a class with
/// `__get`/`__set` call both magic methods in php's order, through a subclass, from inside the
/// class (private slots), on a boxed receiver, and on a stdClass. Expected output is `php -n` 8.5.
#[test]
fn test_runtime_named_magic_property_compound_forms_match_php() {
    let out = compile_and_run(
        r#"<?php
class M { private $priv = 1; public $pub = 2; public int $ti = 3; private $d = ['x' => 5];
  function __get($k) { echo "get $k|"; return $this->d[$k] ?? 10; }
  function __set($k, $v) { echo "set $k=", var_export($v, true), "|"; $this->d[$k] = $v; }
  function __isset($k) { echo "isset $k|"; return isset($this->d[$k]); }
  function inside() { $n = 'priv'; $this->$n += 1; $this->$n++; ++$this->$n; var_dump($this->priv); $q = 'gone'; $this->$q++; $this->$q += 5; echo "\n"; } }
class D extends M {}
function g(mixed $m) {
  $n = 'priv'; $m->$n += 1; echo "-"; $m->$n++; echo "-"; --$m->$n; echo "-\n";
  $n = 'pub'; $m->$n += 1; $m->$n++; var_dump($m->pub);
  $n = 'ti'; $m->$n += 1; $m->$n++; var_dump($m->ti);
  $n = 'nope'; $m->$n += 1; echo "-"; $m->$n++; echo "-\n"; }
foreach ([new M, new D] as $m) {
  $n = 'x';
  $m->$n += 1; echo "\n"; $m->$n++; echo "\n"; ++$m->$n; echo "\n";
  $r = $m->$n++; var_dump($r); $r = ++$m->$n; var_dump($r); $m->$n--; echo "\n";
  $m->x += 1; echo "\n"; $m->x++; echo "\n";
  $m->inside(); g($m);
}
$o = new stdClass; $n = 'k'; $o->$n = 1; $o->$n += 1; $o->$n++; ++$o->$n; var_dump($o->k);
"#,
    );
    assert_eq!(
        out,
        concat!(
            "get x|set x=6|\n",
            "get x|set x=7|\n",
            "get x|set x=8|\n",
            "get x|set x=9|int(8)\n",
            "get x|set x=10|int(10)\n",
            "get x|set x=9|\n",
            "get x|set x=10|\n",
            "get x|set x=11|\n",
            "int(4)\n",
            "get gone|set gone=11|get gone|set gone=16|\n",
            "get priv|set priv=11|-get priv|set priv=12|-get priv|set priv=11|-\n",
            "int(4)\n",
            "int(5)\n",
            "get nope|set nope=11|-get nope|set nope=12|-\n",
            "get x|set x=6|\n",
            "get x|set x=7|\n",
            "get x|set x=8|\n",
            "get x|set x=9|int(8)\n",
            "get x|set x=10|int(10)\n",
            "get x|set x=9|\n",
            "get x|set x=10|\n",
            "get x|set x=11|\n",
            "int(4)\n",
            "get gone|set gone=11|get gone|set gone=16|\n",
            "get priv|set priv=11|-get priv|set priv=12|-get priv|set priv=11|-\n",
            "int(4)\n",
            "int(5)\n",
            "get nope|set nope=11|-get nope|set nope=12|-\n",
            "int(4)\n",
        )
    );
}

/// Verifies `++`/`--` of an `int` or `?int` property at the end of the integer range throws php's
/// "Cannot increment/decrement property ... past its maximal/minimal value" `TypeError` in the
/// statement, postfix and prefix forms of instance and static properties, leaves the property
/// unchanged, and keeps stepping an ordinary int, an untyped and a float property. Expected
/// output is `php -n` 8.5.
#[test]
fn test_typed_int_property_incdec_overflow_throws_like_php() {
    let out = compile_and_run(
        r#"<?php
class A { public int $ti = PHP_INT_MAX; public int $tm = PHP_INT_MIN; public static int $si = PHP_INT_MAX; public static int $sm = PHP_INT_MIN; public ?int $ni = PHP_INT_MAX; public ?int $nm = PHP_INT_MIN; public float $f = 1.0; public int $ok = 5; public $u = PHP_INT_MAX; }
function t(callable $f) { try { $f(); echo "no error\n"; } catch (\Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; } }
$a = new A;
t(function () use ($a) { $a->ti++; });
t(function () use ($a) { ++$a->ti; });
t(function () use ($a) { $x = $a->ti++; });
t(function () use ($a) { $x = ++$a->ti; });
t(function () use ($a) { $a->tm--; });
t(function () use ($a) { --$a->tm; });
t(function () use ($a) { $x = $a->tm--; });
t(function () { A::$si++; });
t(function () { ++A::$si; });
t(function () { $x = A::$si++; });
t(function () { A::$sm--; });
t(function () { $x = --A::$sm; });
t(function () use ($a) { $a->ni++; });
t(function () use ($a) { $a->nm--; });
t(function () use ($a) { $a->ok++; echo $a->ok, ' '; });
t(function () use ($a) { $a->u++; var_dump($a->u); });
t(function () use ($a) { $a->f++; var_dump($a->f); });
var_dump($a->ti, $a->tm, A::$si, A::$sm, $a->ni, $a->nm);
"#,
    );
    let error = |verb: &str, property: &str, ty: &str, bound: &str|
        format!("TypeError: Cannot {verb} property A::${property} of type {ty} past its {bound} value\n");
    let mut expected = String::new();
    for _ in 0..4 { expected += &error("increment", "ti", "int", "maximal"); }
    for _ in 0..3 { expected += &error("decrement", "tm", "int", "minimal"); }
    for _ in 0..3 { expected += &error("increment", "si", "int", "maximal"); }
    for _ in 0..2 { expected += &error("decrement", "sm", "int", "minimal"); }
    expected += &error("increment", "ni", "?int", "maximal");
    expected += &error("decrement", "nm", "?int", "minimal");
    expected += "6 no error\nfloat(9.223372036854776E+18)\nno error\nfloat(2)\nno error\n";
    expected += "int(9223372036854775807)\nint(-9223372036854775808)\nint(9223372036854775807)\n";
    expected += "int(-9223372036854775808)\nint(9223372036854775807)\nint(-9223372036854775808)\n";
    assert_eq!(out, expected);
}

/// Verifies `++`/`--` on a runtime-named property, in the statement, postfix and prefix forms and
/// through an erased (`mixed`) receiver: a string carries, a null decrement stays null and a
/// number steps by one, as php's kernel does. Expected output is `php -n` 8.5.10.
#[test]
fn test_runtime_named_property_incdec_matches_php() {
    let out = compile_and_run(
        r#"<?php
set_error_handler(function ($no, $msg, $file, $line) {
    echo "[$no] $msg @$line\n";
    return true;
});
$o = new stdClass; $o->p = "a9"; $o->q = null; $o->r = 5;
$nm = 'p'; $nq = 'q'; $nr = 'r';
$o->$nm++;
var_dump($o->p);
$x = $o->{$nm}++;
++$o->{$nm};
$o->$nq--;
$o->$nr++;
var_dump($x, $o->p, $o->q, $o->r);
function f(mixed $box, string $name) { $box->$name++; return ++$box->$name; }
var_dump(f($o, 'p'));
"#,
    );
    let increment = "[8192] Increment on non-numeric string is deprecated, use str_increment() instead";
    let null = "[2] Decrement on type null has no effect, this will change in the next major version of PHP";
    let expected = format!(
        "{increment} @8\nstring(2) \"b0\"\n{increment} @10\n{increment} @11\n{null} @12\n\
         string(2) \"b0\"\nstring(2) \"b2\"\nNULL\nint(6)\n{increment} @15\n{increment} @15\nstring(2) \"b4\"\n"
    );
    assert_eq!(out, expected);
}

/// Verifies the pre- and post-forms of a string increment: the post-form yields the value
/// the local held BEFORE the update (including across the numeric retype `"8"` → `int(9)`),
/// the pre-form yields the updated value.
#[test]
fn test_string_increment_pre_and_post_forms() {
    let out = compile_and_run(
        r#"<?php
$a = "az";
var_dump($a++);
var_dump($a);
$b = "az";
var_dump(++$b);
var_dump($b);
$c = "8";
var_dump($c++);
var_dump($c);
"#,
    );
    assert_eq!(
        out,
        "string(2) \"az\"\nstring(2) \"ba\"\nstring(2) \"ba\"\nstring(2) \"ba\"\n\
         string(1) \"8\"\nint(9)\n"
    );
}


/// Verifies the string increment survives the storage shapes that are not a plain
/// straight-line local: a loop-carried local (the spreadsheet-column idiom), a `string`
/// function parameter, and a boxed `mixed` local that happens to hold a string.
#[test]
fn test_string_increment_loop_parameter_and_mixed_local() {
    let out = compile_and_run(
        r#"<?php
$col = "A";
$out = [];
for ($i = 0; $i < 30; $i++) { $out[] = $col; $col++; }
echo implode(",", $out), "\n";
function bump(string $s): string { $s++; return $s; }
echo bump("az"), " ", bump("Zz"), " ", bump("a9"), "\n";
$m = $argc > 99 ? 1 : "az";
$m++;
var_dump($m);
"#,
    );
    assert_eq!(
        out,
        "A,B,C,D,E,F,G,H,I,J,K,L,M,N,O,P,Q,R,S,T,U,V,W,X,Y,Z,AA,AB,AC,AD\n\
         ba AAa b0\nstring(2) \"ba\"\n"
    );
}

/// Verifies increment accepts a runtime key union whose members are all valid PHP scalar
/// increment operands and dispatches according to the value returned at runtime.
#[test]
fn test_increment_runtime_int_string_key_union() {
    let out = compile_and_run(
        r#"<?php
function findKey(mixed $values): int|string|false {
    return array_search("needle", $values, true);
}

$key = findKey(["other", "needle"]);
if (false !== $key) {
    echo ++$key;
}
"#,
    );
    assert_eq!(out, "2");
}


/// Verifies the int/float boundary of a numeric-string increment: a value that still fits
/// stays an `int`, `PHP_INT_MAX` promotes to `float`, a 20-digit string is already a float,
/// and decrementing `PHP_INT_MAX` stays an exact `int`.
#[test]
fn test_numeric_string_increment_int_boundary() {
    let out = compile_and_run(
        r#"<?php
$a = "9223372036854775806"; $a++; var_dump($a);
$b = "9223372036854775807"; $b++; var_dump($b);
$c = "99999999999999999999"; $c++; var_dump($c);
$d = "9223372036854775807"; $d--; var_dump($d);
"#,
    );
    assert_eq!(
        out,
        "int(9223372036854775807)\nfloat(9.223372036854776E+18)\n\
         float(1.0E+20)\nint(9223372036854775806)\n"
    );
}

/// Verifies bitwise NOT accepts a boxed `mixed` integer through PHP's integer coercion path.
#[test]
fn test_bitwise_not_mixed_integer() {
    let out = compile_and_run(
        r#"<?php
function invert_mixed(mixed $value): int { return ~$value; }
echo invert_mixed(2);
"#,
    );
    assert_eq!(out, "-3");
}

/// Verifies a relational comparison against a class constant whose initializer is a NESTED
/// expression still orders as plain integers.
///
/// `const MAX = 16 * 1024 * 1024;` lowers as a runtime-tagged value, so `$n > self::MAX` picks
/// the runtime relational opcode; constant folding then rewrites the operand to `const_i64
/// 16777216` and the opcode arrives at the backend with two statically integer operands. That
/// combination used to abort the whole compile ("php_rel_cmp requires a runtime-tagged operand,
/// got Int and Int"), which is how `Symfony\Component\Console\Helper\FileInputHelper` refused to
/// lower. A single-level initializer (`16 * 2`) folds before the comparison is lowered and never
/// reached this path, which is why the shape needs two multiplications.
#[test]
fn test_relational_compare_against_a_folded_class_constant() {
    let out = compile_and_run(
        r#"<?php
class Limits {
    const MAX = 16 * 1024 * 1024;
    const MIN = 2 * 3 * 4;
}
$n = strlen("abcdef");
var_dump($n > Limits::MAX);
var_dump($n < Limits::MAX);
var_dump($n >= Limits::MIN);
var_dump($n <= Limits::MIN);
var_dump(Limits::MIN > $n);
var_dump(Limits::MIN <= $n);
"#,
    );
    assert_eq!(
        out,
        "bool(false)\nbool(true)\nbool(false)\nbool(true)\nbool(true)\nbool(false)\n"
    );
}

/// Verifies a float or bool operand against a folded integer class constant keeps PHP's rules.
///
/// These reach the same backend opcode with no runtime tag left on either side, and they are the
/// reason the integer fast path is restricted to `int` against `int`: PHP compares `true > 24` as
/// BOOLEANS (`true > true`, false), so ordering the payloads as integers would answer `true`.
/// They are ordered by boxing both sides into `Mixed` cells and calling PHP's comparison table.
#[test]
fn test_relational_compare_of_bool_and_float_against_a_folded_class_constant() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Limits {
    const MIN = 2 * 3 * 4;
}
$f = sqrt(4.0);
$b = (bool) strlen("x");
var_dump($f > Limits::MIN);
var_dump($f < Limits::MIN);
var_dump($b > Limits::MIN);
var_dump($b <= Limits::MIN);
var_dump(Limits::MIN >= $b);
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        "bool(false)\nbool(true)\nbool(false)\nbool(true)\nbool(true)\n"
    );
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

// --- Issue #362: PHP 8 numeric-string arithmetic ---
// PHP 8 accepts numeric and leading-numeric strings as arithmetic operands (`+ - * / % **`),
// coercing them at runtime: an integer-form string coerces to int, a float-form string
// (with a `.` or exponent) coerces to float, and a leading-numeric string uses its numeric
// prefix. Fully non-numeric string literals are rejected at compile time
// (see `error_tests::type_system::test_error_arithmetic_on_string`).

/// Verifies a pure integer-form string added to an int coerces to int: `"123" + 3` is `126`.
#[test]
fn test_numeric_string_plus_int() {
    let out = compile_and_run(r#"<?php echo "123" + 3;"#);
    assert_eq!(out, "126");
}

/// Verifies a float-form string operand routes through the runtime float path:
/// `"1.5" + 3` must be `float(4.5)`, not the truncated `int(4)`.
#[test]
fn test_numeric_string_float_form_plus_int() {
    let out = compile_and_run(r#"<?php var_dump("1.5" + 3);"#);
    assert_eq!(out, "float(4.5)\n");
}

/// Verifies a float-form string on the right operand also routes to float: `3 + "1.5"`.
#[test]
fn test_int_plus_numeric_string_float_form() {
    let out = compile_and_run(r#"<?php var_dump(3 + "1.5");"#);
    assert_eq!(out, "float(4.5)\n");
}

/// Verifies integer-form string subtraction stays int: `"100" - 30` is `int(70)`.
#[test]
fn test_numeric_string_subtraction() {
    let out = compile_and_run(r#"<?php var_dump("100" - 30);"#);
    assert_eq!(out, "int(70)\n");
}

/// Verifies float-form string subtraction routes to float: `"10.5" - 3` is `float(7.5)`.
#[test]
fn test_numeric_string_float_form_subtraction() {
    let out = compile_and_run(r#"<?php var_dump("10.5" - 3);"#);
    assert_eq!(out, "float(7.5)\n");
}

/// Verifies integer-form string multiplication stays int: `"2" * 5` is `int(10)`.
#[test]
fn test_numeric_string_multiplication() {
    let out = compile_and_run(r#"<?php var_dump("2" * 5);"#);
    assert_eq!(out, "int(10)\n");
}

/// Verifies string division follows PHP's float division: `"10" / 3` is `float(3.333...)`.
#[test]
fn test_numeric_string_division() {
    let out = compile_and_run(r#"<?php echo "10" / 3;"#);
    assert_eq!(out, "3.3333333333333");
}

/// Verifies string modulo coerces to int: `"10" % 3` is `int(1)`.
#[test]
fn test_numeric_string_modulo() {
    let out = compile_and_run(r#"<?php var_dump("10" % 3);"#);
    assert_eq!(out, "int(1)\n");
}

/// Verifies a leading-numeric string coerces its numeric prefix, matching PHP's
/// `"  +12foo" + 3` result of `int(15)` (with a compile-time non-numeric warning).
#[test]
fn test_leading_numeric_string_plus_int() {
    let out = compile_and_run(r#"<?php var_dump("  +12foo" + 3);"#);
    assert_eq!(out, "int(15)\n");
}

/// Verifies exponentiation accepts a numeric string operand: `"2" ** 3` prints `8`.
#[test]
fn test_numeric_string_exponentiation() {
    let out = compile_and_run(r#"<?php echo "2" ** 3;"#);
    assert_eq!(out, "8");
}

/// Verifies a scientific-notation string is float-form: `"1e3" + 1` is `float(1001)`.
#[test]
fn test_scientific_notation_string_plus_int() {
    let out = compile_and_run(r#"<?php var_dump("1e3" + 1);"#);
    assert_eq!(out, "float(1001)\n");
}

/// Verifies both operands may be numeric strings: `"6" * "7"` is `int(42)`.
#[test]
fn test_numeric_string_both_operands() {
    let out = compile_and_run(r#"<?php var_dump("6" * "7");"#);
    assert_eq!(out, "int(42)\n");
}

/// Verifies a numeric string variable (runtime value, not a literal) is coerced in
/// arithmetic: a float-form string still routes to the float path through the mixed helper.
#[test]
fn test_numeric_string_variable_operand() {
    let out = compile_and_run(
        r#"<?php $a = $argc > 99 ? "3" : "1.5"; var_dump($a + 3);"#,
    );
    assert_eq!(out, "float(4.5)\n");
}

/// Verifies an integer-form string wider than `i64` classifies as PHP's `IS_DOUBLE` before
/// the arithmetic runs: `"99999999999999999999" + 1` must be `float(1.0E+20)`, not the
/// `PHP_INT_MAX` value `strtoll` saturation would produce.
#[test]
fn test_numeric_string_integer_overflow_is_float() {
    let out = compile_and_run(r#"<?php var_dump("99999999999999999999" + 1);"#);
    assert_eq!(out, "float(1.0E+20)\n");
}

/// Verifies the same out-of-range classification on `*`, where a saturated integer path
/// would have kept the wrong `int(9223372036854775807)` result type as well as the value.
#[test]
fn test_numeric_string_integer_overflow_multiplication_is_float() {
    let out = compile_and_run(r#"<?php var_dump("99999999999999999999" * 1);"#);
    assert_eq!(out, "float(1.0E+20)\n");
}

/// Verifies a very wide integer-form string keeps full magnitude through the float path
/// instead of collapsing onto the 64-bit boundary.
#[test]
fn test_numeric_string_wide_integer_overflow_keeps_magnitude() {
    let out = compile_and_run(r#"<?php var_dump("123456789012345678901234567890" + 0);"#);
    assert_eq!(out, "float(1.2345678901234568E+29)\n");
}

/// Verifies the negative side of the range check: `"-99999999999999999999" - 1` is a float.
#[test]
fn test_negative_numeric_string_integer_overflow_is_float() {
    let out = compile_and_run(r#"<?php var_dump("-99999999999999999999" - 1);"#);
    assert_eq!(out, "float(-1.0E+20)\n");
}

/// Verifies the boundary itself still takes the integer path: `PHP_INT_MAX` spelled as a
/// string is `IS_LONG` in PHP, so it must stay `int` and keep every digit.
#[test]
fn test_numeric_string_at_int_max_stays_int() {
    let out = compile_and_run(r#"<?php var_dump("9223372036854775807" + 0);"#);
    assert_eq!(out, "int(9223372036854775807)\n");
}

/// Verifies `PHP_INT_MIN` spelled as a string also stays on the integer path.
#[test]
fn test_numeric_string_at_int_min_stays_int() {
    let out = compile_and_run(r#"<?php var_dump("-9223372036854775808" - 0);"#);
    assert_eq!(out, "int(-9223372036854775808)\n");
}

/// Verifies a runtime-valued out-of-range integer string is classified the same way as a
/// literal, so the compile-time and runtime paths agree.
#[test]
fn test_runtime_numeric_string_integer_overflow_is_float() {
    let out = compile_and_run(
        r#"<?php $s = $argc > 99 ? "1" : "99999999999999999999"; var_dump($s + 1);"#,
    );
    assert_eq!(out, "float(1.0E+20)\n");
}

/// Verifies a boxed `Mixed` string operand coming out of an array is coerced with the same
/// int-or-float rules as a typed `Str`, so `"1.5"` stored in an array is not truncated.
#[test]
fn test_boxed_mixed_numeric_string_float_form() {
    let out = compile_and_run(r#"<?php $a = ["x" => "1.5", "y" => 1]; var_dump($a["x"] + 3);"#);
    assert_eq!(out, "float(4.5)\n");
}

/// Verifies an integer-form string in a boxed `Mixed` cell stays an int.
#[test]
fn test_boxed_mixed_numeric_string_integer_form() {
    let out = compile_and_run(r#"<?php $a = ["x" => "3", "y" => 1]; var_dump($a["x"] + 3);"#);
    assert_eq!(out, "int(6)\n");
}

/// Verifies the `float` cast of a boxed string operand follows PHP's numeric-string grammar
/// rather than libc `strtod`: `"0x1A"` is `0`, not `26`, so `1.5 + "0x1A"` is `float(1.5)`.
#[test]
fn test_float_plus_hex_spelling_string_uses_php_grammar() {
    let out = compile_and_run(r#"<?php var_dump(1.5 + "0x1A");"#);
    assert_eq!(out, "float(1.5)\n");
}

/// Verifies the `INF` spelling libc `strtod` accepts cannot reach the float path through a
/// boxed `Mixed` operand: PHP has no `INF` numeric string, so the run is empty and, as for every
/// string with no numeric prefix, the addition raises php's `TypeError` instead of reading
/// infinity. A leading-numeric `"1e2INF"` keeps its `1e2` prefix (with the warning).
#[test]
fn test_float_plus_inf_spelling_string_is_not_infinite() {
    let out = compile_and_run(
        r#"<?php $a = ["x" => "INF", "y" => 1.5];
try { var_dump($a["y"] + $a["x"]); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
set_error_handler(function ($n, $s) { echo "[$s]\n"; return true; });
var_dump($a["y"] + "1e2INF");"#,
    );
    assert_eq!(
        out,
        "Unsupported operand types: float + string\n[A non-numeric value encountered]\nfloat(101.5)\n"
    );
}

/// Verifies the underscore separator is not part of PHP's numeric-string grammar, so
/// `"1_000"` contributes only its `1` prefix.
#[test]
fn test_underscore_separator_string_uses_numeric_prefix_only() {
    let out = compile_and_run(r#"<?php var_dump("1_000" + 1);"#);
    assert_eq!(out, "int(2)\n");
}

/// A **runtime** non-numeric string in arithmetic raises php's catchable `TypeError`, naming both
/// operand types, exactly as a constant one does.
#[test]
fn test_runtime_non_numeric_string_raises_type_error() {
    let out = compile_and_run(
        r#"<?php $x = $argc > 99 ? "1" : "hi";
try { var_dump($x + 1); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }"#,
    );
    assert_eq!(out, "Unsupported operand types: string + int\n");
}

/// Unary plus is `$x * 1`: a numeric string becomes an int or float, a bool or null an int, and
/// it binds like unary minus. Inputs derive from `$argc` so no operand folds at compile time.
/// Expected output is php 8.5's. Before the fix `+` in prefix position was a parse error.
#[test]
fn test_unary_plus_converts_like_multiplication_by_one() {
    let out = compile_and_run(
        r#"<?php
$n = $argc > 0 ? 5 : 2;
$s = $argc > 0 ? "7.5" : "1";
$t = $argc > 0 ? "12" : "1";
$b = $argc > 0;
$z = $argc > 5 ? 1 : null;
var_dump(+$n, +$s, +$t, +$b, +$z, -+$n, +-$n, 2 - +$n, +$n * 3);
echo random_int(-$n, +$n) <= $n ? "ok" : "no", "\n";
"#,
    );
    assert_eq!(
        out,
        "int(5)\nfloat(7.5)\nint(12)\nint(1)\nint(0)\nint(-5)\nint(-5)\nint(-3)\nint(15)\nok\n"
    );
}


/// Verifies `++`/`--` on a property or an array element works in EXPRESSION position, not only as
/// a statement (issue #682).
///
/// Three separate parser gaps kept these out:
///
/// - The prefix parser took its fast path on seeing `Token::Variable` alone, consuming the name
///   and leaving the place suffix behind, so `++$o->n` incremented the OBJECT and the checker
///   rejected it with `Cannot increment/decrement $o of type Object("C")`. `++$this->n` escaped
///   it only because `$this` is its own token.
/// - The postfix desugaring replayed its target verbatim, so a computed index disqualified it and
///   the operator was left unconsumed: `echo $b[ix()]++;` reported `Expected ';'`. It stabilizes
///   the place now, exactly as a compound assignment does, which is also what makes `ix()` run
///   ONCE.
/// - The postfix-incdec STATEMENT parsers claimed any statement with a top-level `++`, including
///   `$t += $b[0]++;`, then parsed `$t += $b[0]` as their target and rejected it with `Invalid
///   assignment target`.
///
/// The matrix covers each gap, both operators, the receiver forms (`$this`, any object, indexed
/// and associative elements, an element of a property, a static property), the value the
/// expression yields — NEW for prefix, OLD for postfix — and the postfix forms that already
/// worked, which must keep working.
///
/// Every expected value is verbatim host PHP 8.5.10 output for the same fixture.
#[test]
fn test_incdec_on_places_works_in_expression_position() {
    let out = compile_and_run(
        r#"<?php
class Counter {
    public int $n = 5;
    public array $items = [1, 2];
    public static int $s = 5;
    public function post(): int { return $this->n++; }
    public function pre(): int { return ++$this->n; }
}
$o = new Counter(); echo ++$o->n, ",", $o->n, "\n";
$o = new Counter(); echo --$o->n, ",", $o->n, "\n";
$o = new Counter(); echo $o->pre(), ",", $o->n, "\n";
$b = [10, 20]; echo ++$b[0], ",", $b[0], "\n";
$b = [10, 20]; echo --$b[0], ",", $b[0], "\n";
$m = ["k" => 5]; echo ++$m["k"], ",", $m["k"], "\n";
$m = ["k" => 5]; echo --$m["k"], ",", $m["k"], "\n";
$o = new Counter(); echo ++$o->items[0], ",", $o->items[0], "\n";
$o = new Counter(); $x = ++$o->n; echo $x, ",", $o->n, "\n";
$b = [10]; $x = ++$b[0]; echo $x, ",", $b[0], "\n";
function ix(): int { echo "ix "; return 0; }
$b = [10, 20]; echo $b[ix()]++, ",", $b[0], "\n";
$b = [10, 20]; echo ++$b[ix()], ",", $b[0], "\n";
$b = [1, 2]; $t = 0; $t += $b[0]++; echo $t, ",", $b[0], "\n";
$o = new Counter(); $t = 0; $t += $o->n++; echo $t, ",", $o->n, "\n";
$b = [1, 2]; $t = 10; $t -= ++$b[0]; echo $t, ",", $b[0], "\n";
$o = new Counter(); echo $o->n++, ",", $o->n, "\n";
$o = new Counter(); echo $o->post(), ",", $o->n, "\n";
$b = [10, 20]; echo $b[0]++, ",", $b[0], "\n";
echo Counter::$s++, ",", Counter::$s, "\n";
echo ++Counter::$s, ",", Counter::$s, "\n";
$y = 1; echo $y++, ",", ++$y, ",", $y, "\n";
$o = new Counter(); $o->n++; ++$o->n; echo $o->n, "\n";
$b = [10]; $b[0]++; ++$b[0]; echo $b[0], "\n";
"#,
    );
    assert_eq!(
        out,
        concat!(
            "6,6\n",
            "4,4\n",
            "6,6\n",
            "11,11\n",
            "9,9\n",
            "6,6\n",
            "4,4\n",
            "2,2\n",
            "6,6\n",
            "11,11\n",
            "ix 10,11\n",
            "ix 11,11\n",
            "1,2\n",
            "5,6\n",
            "8,2\n",
            "5,6\n",
            "5,6\n",
            "10,11\n",
            "5,6\n",
            "7,7\n",
            "1,3,3\n",
            "7\n",
            "12\n",
        )
    );
}

/// Verifies the place increments the expression parser now accepts release their temporaries.
///
/// The rewrite binds the stabilized receiver, the index, the captured old value and the result
/// into named temporaries, so an unreleased one would accumulate per evaluation. The loop makes
/// that visible instead of hiding it in a single-iteration total.
///
/// Two receiver forms are deliberately absent, because both leak on their own with no increment
/// anywhere: `Counter::$s += 1;` reports `allocs=50 frees=0` over 50 iterations, and
/// `$o->items[0] += 1;` reports `allocs=401 frees=351`. Plain assignment to either is clean, so
/// the leak belongs to the shared read-modify-write path, which this fixture does not touch.
/// Asserting clean here would pin that bug to increments it has nothing to do with.
#[test]
fn test_incdec_on_places_in_expression_position_is_heap_clean() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Counter { public int $n = 5; }
function ix(): int { return 0; }
for ($i = 0; $i < 32; $i++) {
    $o = new Counter();
    $a = ++$o->n;
    $b = $o->n++;
    $m = ["k" => 5];
    $c = ++$m["k"];
    $arr = [10, 20];
    $d = $arr[ix()]++;
    $e = ++$arr[1];
    $t = 0;
    $t += $arr[0]++;
}
echo $a, ",", $b, ",", $c, ",", $d, ",", $e, ",", $t, "\n";
"#,
    );
    assert_eq!(out.stdout, "6,6,6,10,21,11\n", "stderr: {}", out.stderr);
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "place increment in expression position leaked: {}",
        out.stderr
    );
}
/// Issue #507: `<`, `<=`, `>`, `>=` between two strings compile and follow PHP's ordering.
///
/// These were rejected outright with "Comparison operators require numeric operands", so the
/// ordinary character-range idiom was a compile error and callers fell back to `ord()`.
///
/// The interesting half is that PHP does NOT order two strings by bytes: when BOTH are
/// numeric strings it compares them numerically, which is why `"10" > "9"` is true while
/// byte order says the opposite. Lowering therefore routes this through the runtime ordering
/// helper (`__rt_php_compare`) rather than `StrCmp`'s lexicographic `__rt_strcmp` — the
/// latter is right for `strcmp()` and wrong here.
///
/// Every expectation measured against the host PHP 8.5.10.
#[test]
fn test_string_relational_comparison_follows_php_ordering() {
    let out = compile_and_run(
        r#"<?php
$c = "5";
echo ($c >= '0' && $c <= '9') ? "digit" : "no", "\n";
var_dump("a" < "b");
var_dump("abc" < "abd");
var_dump("abc" > "ab");
var_dump("" < "a");
"#,
    );
    assert_eq!(
        out,
        "digit\nbool(true)\nbool(true)\nbool(true)\nbool(true)\n"
    );
}

/// Issue #507, the rule that byte comparison gets wrong: two NUMERIC strings order
/// numerically, and a numeric/non-numeric pair falls back to bytes.
///
/// `"10" > "9"` is the case a lexicographic `strcmp` answers backwards, and `"1e2"` vs
/// `"100"` pins that exponent notation counts as numeric rather than comparing as text.
#[test]
fn test_numeric_strings_order_numerically_not_bytewise() {
    let out = compile_and_run(
        r#"<?php
var_dump("10" > "9");
var_dump("10" < "9a");
var_dump("1e2" == "100");
var_dump("1e2" >= "100");
var_dump("1.5" <= "1.50");
var_dump("0x1A" < "26");
"#,
    );
    assert_eq!(
        out,
        "bool(true)\nbool(true)\nbool(true)\nbool(true)\nbool(true)\nbool(true)\n"
    );
}

/// Issue #507: the comparison works on RUNTIME strings, not just literals the optimizer
/// could fold. `$argc` keeps both operands opaque to constant folding.
#[test]
fn test_runtime_string_relational_comparison() {
    let out = compile_and_run(
        r#"<?php
$a = $argc > 99 ? "zz" : "10";
$b = $argc > 99 ? "aa" : "9";
var_dump($a > $b);
$c = $argc > 99 ? "zz" : "apple";
$d = $argc > 99 ? "aa" : "banana";
var_dump($c < $d);
"#,
    );
    assert_eq!(out, "bool(true)\nbool(true)\n");
}

/// Issue #507, raised in review: two INTEGER strings compare as `zend_long`, exactly.
///
/// `"9007199254740993"` and `"9007199254740992"` are the smallest pair that separates the
/// two implementations — they are adjacent past 2^53, so they round to the SAME double and
/// any route through `f64` reports them equal. PHP classifies each side with
/// `is_numeric_string_ex` first and compares two `IS_LONG` sides as integers, which is what
/// `__rt_str_smart_cmp` now does.
///
/// `==` is asserted here on purpose: it shares the same helper, and it was wrong before this
/// change too. The last three cases pin the `zend_long` boundaries and the leading-zero
/// rule, where `"0009007199254740993"` is 16 significant digits and still `IS_LONG`.
///
/// Every expectation measured against the host PHP 8.5.10.
#[test]
fn test_integer_strings_compare_exactly_past_double_precision() {
    let out = compile_and_run(
        r#"<?php
$a = $argc > 99 ? "0" : "9007199254740993";
$b = $argc > 99 ? "0" : "9007199254740992";
var_dump($a > $b);
var_dump($a >= $b);
var_dump($a < $b);
var_dump($a == $b);
var_dump($a != $b);
$c = $argc > 99 ? "0" : "9223372036854775807";
$d = $argc > 99 ? "0" : "9223372036854775806";
var_dump($c > $d);
$e = $argc > 99 ? "0" : "-9223372036854775808";
$f = $argc > 99 ? "0" : "-9223372036854775807";
var_dump($e < $f);
$g = $argc > 99 ? "0" : "0009007199254740993";
var_dump($g > $b);
"#,
    );
    assert_eq!(
        out,
        "bool(true)\nbool(true)\nbool(false)\nbool(false)\nbool(true)\n\
         bool(true)\nbool(true)\nbool(true)\n"
    );
}

/// Issue #507, raised in review: integer text beyond `zend_long` follows PHP's `oflow` rules.
///
/// PHP does not simply compare the doubles once a side overflows. Two values that overflowed
/// the SAME way and round to the same double fall back to a BYTE comparison, which is why
/// `"99999999999999999999" > "100000000000000000000"` is true even though it is numerically
/// false — the byte order wins there. And an in-range integer against an overflowed one is
/// decided by the overflow's SIGN without either value being read, which is why
/// `"9223372036854775807" == "9223372036854775808"` is false although both are the same
/// double.
///
/// The last pair is the embedded NUL: PHP measures its numeric run against the string
/// LENGTH, so `"2\0"` is not numeric and orders by bytes, putting it above `"10"`.
///
/// Every expectation measured against the host PHP 8.5.10.
#[test]
fn test_integer_strings_beyond_zend_long_follow_phps_overflow_rules() {
    let out = compile_and_run(
        r#"<?php
$a = $argc > 99 ? "0" : "99999999999999999999";
$b = $argc > 99 ? "0" : "99999999999999999998";
var_dump($a > $b);
var_dump($a == $b);
$c = $argc > 99 ? "0" : "100000000000000000000";
var_dump($a > $c);
$d = $argc > 99 ? "0" : "9223372036854775807";
$e = $argc > 99 ? "0" : "9223372036854775808";
var_dump($d < $e);
var_dump($d == $e);
$f = $argc > 99 ? "0" : "2\0";
$g = $argc > 99 ? "0" : "10";
var_dump($f > $g);
var_dump($f == $g);
"#,
    );
    assert_eq!(
        out,
        "bool(true)\nbool(false)\nbool(true)\nbool(true)\nbool(false)\n\
         bool(true)\nbool(false)\n"
    );
}

/// Review regression: a 20-digit integer part overflows even when a `.` or an exponent follows.
///
/// PHP stops its integer scan at `MAX_LENGTH_OF_LONG` digits and records `oflow` before it
/// reaches the fraction or exponent, so two such spellings that round to the same double
/// compare by bytes, and one of them against an `IS_LONG` is decided by the overflow sign
/// alone (`"10000000000000000000e-30" > "5"`). Nineteen digits stay a genuine float. The
/// `$argc` operands keep the runtime path; the two literal rows check the compile-time fold.
///
/// Every expectation measured against the host PHP 8.5.12.
#[test]
fn test_twenty_digit_float_spellings_keep_phps_integer_overflow() {
    let out = compile_and_run(
        r#"<?php
$a = $argc > 99 ? "0" : "99999999999999999999.0";
$b = $argc > 99 ? "0" : "100000000000000000000.0";
var_dump($a > $b);
var_dump($a <=> $b);
$c = $argc > 99 ? "0" : "10000000000000000000";
$d = $argc > 99 ? "0" : "10000000000000000000e0";
var_dump($c == $d);
var_dump($c < $d);
$e = $argc > 99 ? "0" : "-99999999999999999999.0";
$f = $argc > 99 ? "0" : "-100000000000000000000.0";
var_dump($e > $f);
$g = $argc > 99 ? "0" : "10000000000000000000e-30";
$h = $argc > 99 ? "0" : "5";
var_dump($g > $h);
$i = $argc > 99 ? "0" : "9999999999999999999.5";
$j = $argc > 99 ? "0" : "9999999999999999999.4";
var_dump($i == $j);
var_dump("99999999999999999999.0" > "100000000000000000000.0");
var_dump("10000000000000000000" == "10000000000000000000e0");
"#,
    );
    assert_eq!(
        out,
        "bool(true)\nint(1)\nbool(false)\nbool(true)\nbool(true)\nbool(true)\n\
         bool(true)\nbool(true)\nbool(false)\n"
    );
}

/// Review regression: boxed string equality preserves exact numeric and byte-order rules.
#[test]
fn test_review_mixed_string_equality_preserves_php_numeric_context() {
    let out = compile_and_run_with_heap_debug(r#"<?php
function row(mixed $a, mixed $b): void {
    echo (int)($a == $b), ":", (int)($a != $b), "|";
}
row("1e309", "1e310");
row("-99999999999999999999", "-100000000000000000000");
row("9007199254740993", "9007199254740992");
row("0", "00");
row("alpha", "beta");
row("2\0", "2");
row("0", null);
row("", null);
row("0", false);
echo "end";
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "0:1|0:1|0:1|1:0|0:1|0:1|0:1|1:0|1:0|end");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Regression: two boxed operands compare a resource through its display id.
///
/// Boxed equality used to cast both sides to `int`; routing it through the full PHP table
/// must keep a resource equal to its id as an int, a float, or a string with that leading
/// number, as PHP does. Expectations measured against the host PHP 8.5.12.
#[test]
fn test_boxed_resource_equality_compares_its_display_id() {
    let out = compile_and_run(r#"<?php
function row(mixed $a, mixed $b): void {
    echo (int)($a == $b), (int)($b == $a), (int)($a != $b), "|";
}
$r = fopen("php://memory", "r");
$id = (int)$r;
foreach ([$id, (float)$id, "$id", " $id", "{$id}abc", "abc", "$id.0", $id + 1, "$id.5"] as $v) {
    row($r, $v);
}
fclose($r);
echo "end";
"#);
    assert_eq!(out, "110|110|110|110|110|001|110|001|001|end");
}

/// Review regression: both typed and boxed numeric tests reject NUL anywhere in PHP bytes.
#[test]
fn test_review_is_numeric_rejects_nul_bytes() {
    let out = compile_and_run_with_heap_debug(r#"<?php
function typed_numeric(string $s): bool { return is_numeric($s); }
function boxed_numeric(mixed $s): bool { return is_numeric($s); }
foreach (["2\0", "\0" . "2", "2\0x", "\0", "", "2", "\t-2.5e2 \n", "1e309"] as $s) {
    echo (int)typed_numeric($s), ":", (int)boxed_numeric($s), "|";
}
echo "end";
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "0:0|0:0|0:0|0:0|0:0|1:1|1:1|1:1|end");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Issue #507 for `<=>`: the spaceship operator orders two strings by the same rule.
///
/// It used to be rejected at compile time unless the optimizer could fold it, so
/// `"a" <=> "b"` compiled while `$x <=> $y` did not — the repo's own error test said so and
/// pointed here. `<=>` is that same ordering reported as -1/0/1, so it now accepts the same
/// two-string pair and reaches the same runtime helper, including the exact-integer path.
///
/// Every expectation measured against the host PHP 8.5.10.
#[test]
fn test_spaceship_orders_two_strings() {
    let out = compile_and_run(
        r#"<?php
$x = $argc > 99 ? "0" : "a";
$y = $argc > 99 ? "0" : "b";
var_dump($x <=> $y);
var_dump($y <=> $x);
var_dump($x <=> $x);
$a = $argc > 99 ? "0" : "10";
$b = $argc > 99 ? "0" : "9";
var_dump($a <=> $b);
$hi = $argc > 99 ? "0" : "9007199254740993";
$lo = $argc > 99 ? "0" : "9007199254740992";
var_dump($hi <=> $lo);
"#,
    );
    assert_eq!(out, "int(-1)\nint(1)\nint(0)\nint(1)\nint(1)\n");
}

/// Issue #507's string ordering beside a `mixed` operand: `<`, `>=` and `<=>` order a string
/// against a `mixed` value at run time, as they already order a number against one.
///
/// A string beside a `mixed` value was a compile error, so a guard that narrowed one operand to
/// `string` (`is_string($l)` narrows only `$l`) turned a working `$l <=> $r` over two
/// `mixed` values into "Spaceship operator requires numeric or string operands". The mixed side
/// takes `__rt_php_compare`'s run-time kind: strings, numeric strings, numbers, null and bool.
///
/// Every expectation measured against the host PHP 8.5.10.
#[test]
fn test_ordering_a_string_against_a_mixed_value() {
    let out = compile_and_run(
        r#"<?php
function sp(mixed $a, string $b): int { return $b <=> $a; }
function lt(mixed $a, string $b): string {
    return var_export($b < $a, true) . "," . var_export($a >= $b, true);
}
foreach ([["a", "b"], ["c", "b"], ["b", "b"], ["10", "9"], [10, "9"], [null, ""], [true, "x"]] as [$a, $b]) {
    echo sp($a, $b), " ", lt($a, $b), "\n";
}
function both(mixed $l, mixed $r): int {
    if (is_string($l) && is_string($r)) {
        return $l <=> $r;
    }
    return 2;
}
echo both("x", "y"), both("y", "x"), both(1, "x"), "\n";
function one(mixed $l, mixed $r): int {
    if (is_string($l)) {
        return $l <=> $r;
    }
    return 2;
}
foreach ([["a", "b"], ["b", "a"], ["10", 9], ["9", 10], ["", null], ["x", true], [1, "x"]] as [$l, $r]) {
    echo one($l, $r), "|";
}
echo "\n";
"#,
    );
    assert_eq!(
        out,
        "1 false,false\n-1 true,true\n0 false,true\n-1 true,true\n-1 true,true\n0 false,true\n0 false,true\n-112\n-1|1|1|-1|0|0|2|\n"
    );
}

/// A union with an integer member is a gradual bitwise operand. `match (true)` arms do not narrow,
/// so league/uri's `Option::add(Option|int|null $option)` reached `$this->value | $option` in
/// its `default` arm with the whole union, and the class was refused.
#[test]
fn test_bitwise_or_accepts_a_union_with_an_integer_member() {
    let out = compile_and_run(
        r#"<?php
final class Opt {
    private function __construct(public readonly int $value) {}
    public static function new(int $v = 0): self { return new self($v); }
    public function add(Opt|int|null $option): self {
        return match (true) {
            null === $option => $this,
            $option instanceof self => self::new($this->value | $option->value),
            default => self::new($this->value | $option),
        };
    }
}
echo Opt::new(1)->add(2)->add(Opt::new(8))->add(null)->value, "\n";
"#,
    );
    assert_eq!(out, "11\n");
}

/// Verifies a runtime `mixed + mixed` that mixes an array with a non-array names both operand
/// types the way php-src's `zend_binop_error` does (`array + int`, `stdClass + array`, ...),
/// instead of the placeholder `non-array`.
#[test]
fn test_mixed_add_array_with_non_array_names_operand_types() {
    let out = compile_and_run(
        r#"<?php
function add($a, $b) { return $a + $b; }
$pairs = [[[1], 2], [[1], 1.5], [[1], "s"], [[1], true], [[1], null], [[1], new stdClass()],
    ["s", [1]], [2, [1]], [null, [1]], [new ArrayObject([]), [1]]];
foreach ($pairs as $pair) {
    try { add($pair[0], $pair[1]); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
"#,
    );
    assert_eq!(
        out,
        "Unsupported operand types: array + int\n\
         Unsupported operand types: array + float\n\
         Unsupported operand types: array + string\n\
         Unsupported operand types: array + bool\n\
         Unsupported operand types: array + null\n\
         Unsupported operand types: array + stdClass\n\
         Unsupported operand types: string + array\n\
         Unsupported operand types: int + array\n\
         Unsupported operand types: null + array\n\
         Unsupported operand types: ArrayObject + array\n"
    );
}

/// `<`, `>` and `<=>` on two arrays or two objects follow php's `zend_compare`: arrays by element
/// count, then key by key (a key the other array lacks makes the pair uncomparable, every
/// relational operator false and `<=>` 1); objects of one class by their properties, objects of
/// two classes uncomparable; a `DateTimeInterface` pair by its instant. The shared runtime
/// comparator reported every such pair as equal, so `usort` with `<=>` left rows unsorted.
#[test]
fn test_ordering_operators_on_arrays_and_objects_follow_php() {
    let out = compile_and_run(
        r#"<?php
class V { public function __construct(public int $a, public string $b) {} }
class W { public int $a = 1; }
function show($x) { echo var_export($x, true), "\n"; }
show([1, 2] < [1, 3]);
show([3] <=> [1, 2]);
show([1, 2] <=> [1, 2]);
show(['a' => 1] < ['b' => 1]);
show(['a' => 1] > ['b' => 1]);
show(['a' => 1] <=> ['b' => 1]);
show([[1, 2], 3] < [[1, 3], 0]);
$rows = [[3, 'c'], [1, 'a'], [2, 'b']];
usort($rows, fn (array $x, array $y) => $x <=> $y);
echo json_encode($rows), "\n";
show(new V(1, 'x') < new V(2, 'a'));
show(new V(1, 'x') <=> new V(1, 'x'));
show(new V(1, 'y') > new V(1, 'x'));
show(new V(1, 'x') < new W());
show(new V(1, 'x') > new W());
$m = $argc > 5 ? 1 : [5, 6];
$n = $argc > 5 ? 2 : [5, 7];
show($m < $n);
show($m <=> $n);
$d1 = new DateTimeImmutable('2020-01-01 00:00:00', new DateTimeZone('UTC'));
$d2 = new DateTimeImmutable('2020-01-01 01:00:00', new DateTimeZone('Europe/Paris'));
$e1 = $argc > 5 ? null : $d1;
$e2 = $argc > 5 ? null : $d2;
show($e1 <=> $e2);
"#,
    );
    assert_eq!(
        out,
        "true\n-1\n0\nfalse\nfalse\n1\ntrue\n[[1,\"a\"],[2,\"b\"],[3,\"c\"]]\ntrue\n0\ntrue\nfalse\nfalse\ntrue\n-1\n0\n"
    );
}

/// Verifies arithmetic on a leading-numeric string (`"9a"`) reports php's `A non-numeric value
/// encountered` warning at the expression's own line for `+ - * / %`, the compound forms, a
/// property, a static property and an array element, left operand first, while a fully numeric
/// string (`" 9 "`) stays silent. Expected output is `php -n` 8.5.
#[test]
fn test_leading_numeric_string_arithmetic_warns_like_php() {
    let out = compile_and_run(
        r#"<?php
function t($f){ try { var_dump($f()); } catch (\Throwable $e) { echo get_class($e),": ",$e->getMessage(),"\n"; } }
set_error_handler(function ($n, $s, $f, $l) { echo "[$l:$s]\n"; return true; });
$a = $argc > 5 ? "x" : "9a";
$i = 2; $f = 1.5;
t(fn() => $a + 1); t(fn() => 1 + $a); t(fn() => $a - 1); t(fn() => $a * 2); t(fn() => $a / 3);
t(fn() => $a % 4); t(fn() => 10 % $a); t(fn() => $a + $i); t(fn() => $a + $f); t(fn() => $a + $a);
t(function() use ($a) { $a += 1; return $a; });
t(function() use ($a) { $a -= 1; return $a; });
t(function() use ($a) { $a *= 2; return $a; });
t(function() use ($a) { $a %= 4; return $a; });
$m = $argc > 5 ? 1 : "9a";
t(fn() => $m + 1); t(fn() => $m * 2); t(fn() => $m - 1); t(fn() => $m / 2); t(fn() => $m ** 2); t(fn() => $m % 4);
$ok = $argc > 5 ? "x" : " 9 ";
t(fn() => $ok + 1); t(fn() => $ok % 4);
t(fn() => $a + "3x");
t(fn() => array_sum([1, "2x"]));
class P { public $s = "9a"; public static $q = "7z"; }
$o = new P;
t(function() use ($o) { $o->s += 1; return $o->s; });
t(function() use ($o) { P::$q *= 2; return P::$q; });
$arr = ["4k"]; t(function() use ($arr) { $arr[0] += 1; return $arr[0]; });
"#,
    );
    assert_eq!(
        out,
        concat!(
            "[6:A non-numeric value encountered]\n",
            "int(10)\n",
            "[6:A non-numeric value encountered]\n",
            "int(10)\n",
            "[6:A non-numeric value encountered]\n",
            "int(8)\n",
            "[6:A non-numeric value encountered]\n",
            "int(18)\n",
            "[6:A non-numeric value encountered]\n",
            "int(3)\n",
            "[7:A non-numeric value encountered]\n",
            "int(1)\n",
            "[7:A non-numeric value encountered]\n",
            "int(1)\n",
            "[7:A non-numeric value encountered]\n",
            "int(11)\n",
            "[7:A non-numeric value encountered]\n",
            "float(10.5)\n",
            "[7:A non-numeric value encountered]\n",
            "[7:A non-numeric value encountered]\n",
            "int(18)\n",
            "[8:A non-numeric value encountered]\n",
            "int(10)\n",
            "[9:A non-numeric value encountered]\n",
            "int(8)\n",
            "[10:A non-numeric value encountered]\n",
            "int(18)\n",
            "[11:A non-numeric value encountered]\n",
            "int(1)\n",
            "[13:A non-numeric value encountered]\n",
            "int(10)\n",
            "[13:A non-numeric value encountered]\n",
            "int(18)\n",
            "[13:A non-numeric value encountered]\n",
            "int(8)\n",
            "[13:A non-numeric value encountered]\n",
            "float(4.5)\n",
            "[13:A non-numeric value encountered]\n",
            "int(81)\n",
            "[13:A non-numeric value encountered]\n",
            "int(1)\n",
            "int(10)\n",
            "int(1)\n",
            "[16:A non-numeric value encountered]\n",
            "[16:A non-numeric value encountered]\n",
            "int(12)\n",
            "[17:A non-numeric value encountered]\n",
            "int(3)\n",
            "[20:A non-numeric value encountered]\n",
            "int(10)\n",
            "[21:A non-numeric value encountered]\n",
            "int(14)\n",
            "[22:A non-numeric value encountered]\n",
            "int(5)\n",
        )
    );
}


/// Verifies mixed `**` keeps an integer-form numeric string an int (`"9a" ** 2` is `int(81)` with the
/// leading-numeric warning), and mixed `/` and `%` read their operands correctly, on every target.
/// Expected output is `php -n` 8.5.
#[test]
fn test_mixed_pow_div_mod_with_numeric_strings_follow_php() {
    let out = compile_and_run(
        r#"<?php
function t($f){ try { var_dump($f()); } catch (\Throwable $e) { echo get_class($e),": ",$e->getMessage(),"\n"; } }
set_error_handler(function ($n, $s, $f, $l) { echo "[$l:$s]\n"; return true; });
$a = $argc > 5 ? "x" : "9a";
$n = $argc > 5 ? "x" : "9";
$b = $argc > 5 ? "x" : 3;
$c = $argc > 5 ? "x" : 12;
t(fn() => $a ** 2); t(fn() => 2 ** $a); t(fn() => $a ** 0.5); t(fn() => $n ** 2); t(fn() => $n ** $b);
t(fn() => $a / 3); t(fn() => $n / 3); t(fn() => $c / $b); t(fn() => $n / $b); t(fn() => $c / 0);
t(fn() => $n % 4); t(fn() => 10 % $n);
"#,
    );
    assert_eq!(
        out,
        concat!(
            "[8:A non-numeric value encountered]\n",
            "int(81)\n",
            "[8:A non-numeric value encountered]\n",
            "int(512)\n",
            "[8:A non-numeric value encountered]\n",
            "float(3)\n",
            "int(81)\n",
            "int(729)\n",
            "[9:A non-numeric value encountered]\n",
            "int(3)\n",
            "int(3)\n",
            "int(4)\n",
            "int(3)\n",
            "DivisionByZeroError: Division by zero\n",
            "int(1)\n",
            "int(1)\n",
        )
    );
}


/// Verifies a string with no numeric prefix in arithmetic, bitwise and shift operators raises php's
/// `TypeError: Unsupported operand types: <left> <op> <right>` (the constant operand of `*`, `&`, `|`,
/// `^` is reported second, `-$s` as `string * int`), while a leading-numeric string only warns and a
/// numeric one converts silently. Expected output is `php -n` 8.5.
#[test]
fn test_non_numeric_string_operands_raise_php_type_errors() {
    let out = compile_and_run(
        r#"<?php
function t($f){ try { var_dump($f()); } catch (\Throwable $e) { echo get_class($e),": ",$e->getMessage(),"\n"; } }
set_error_handler(function ($n, $s, $f, $l) { echo "[$l:$s]\n"; return true; });
$b = $argc > 5 ? "x" : "abc";
$e = $argc > 5 ? "x" : "";
$a = $argc > 5 ? "x" : "9a";
$n = $argc > 5 ? "x" : "12";
$i = 2; $f = 1.5;
t(fn() => $b + 1); t(fn() => $b - 1); t(fn() => $b * 2); t(fn() => $b / 2); t(fn() => $b % 3); t(fn() => $b ** 2);
t(fn() => 1 + $b); t(fn() => 1 - $b); t(fn() => 1 * $b); t(fn() => 1 / $b); t(fn() => 1 % $b); t(fn() => 1 ** $b);
t(fn() => $e + 1); t(fn() => 1.5 + $b); t(fn() => $f * $b); t(fn() => $i + $b); t(fn() => $b + $b);
t(fn() => $b & 1); t(fn() => 1 & $b); t(fn() => $b | 1); t(fn() => $b ^ 1); t(fn() => $b << 1); t(fn() => 1 >> $b);
t(fn() => -$b); t(fn() => -$a); t(fn() => -$n);
t(fn() => $a << 1); t(fn() => $n >> 1); t(fn() => $n & 6); t(fn() => $a | 1);
t(fn() => "abc" + 1); t(fn() => 2 * "xyz");
"#,
    );
    assert_eq!(
        out,
        concat!(
            "TypeError: Unsupported operand types: string + int\n",
            "TypeError: Unsupported operand types: string - int\n",
            "TypeError: Unsupported operand types: string * int\n",
            "TypeError: Unsupported operand types: string / int\n",
            "TypeError: Unsupported operand types: string % int\n",
            "TypeError: Unsupported operand types: string ** int\n",
            "TypeError: Unsupported operand types: int + string\n",
            "TypeError: Unsupported operand types: int - string\n",
            "TypeError: Unsupported operand types: string * int\n",
            "TypeError: Unsupported operand types: int / string\n",
            "TypeError: Unsupported operand types: int % string\n",
            "TypeError: Unsupported operand types: int ** string\n",
            "TypeError: Unsupported operand types: string + int\n",
            "TypeError: Unsupported operand types: float + string\n",
            "TypeError: Unsupported operand types: float * string\n",
            "TypeError: Unsupported operand types: int + string\n",
            "TypeError: Unsupported operand types: string + string\n",
            "TypeError: Unsupported operand types: string & int\n",
            "TypeError: Unsupported operand types: string & int\n",
            "TypeError: Unsupported operand types: string | int\n",
            "TypeError: Unsupported operand types: string ^ int\n",
            "TypeError: Unsupported operand types: string << int\n",
            "TypeError: Unsupported operand types: int >> string\n",
            "TypeError: Unsupported operand types: string * int\n",
            "[13:A non-numeric value encountered]\n",
            "int(-9)\n",
            "int(-12)\n",
            "[14:A non-numeric value encountered]\n",
            "int(18)\n",
            "int(6)\n",
            "int(4)\n",
            "[14:A non-numeric value encountered]\n",
            "int(9)\n",
            "TypeError: Unsupported operand types: string + int\n",
            "TypeError: Unsupported operand types: int * string\n",
        )
    );
}


/// Verifies an array operand of `-`, `*`, `/`, `**`, `&` and `|` raises php's "Unsupported operand
/// types" TypeError (`[] + []` stays the union), and that a closure returning `$a | $b` of two strings
/// returns the byte-wise string, not an integer. Expected output is `php -n` 8.5.
#[test]
fn test_array_operands_raise_type_errors_and_closure_string_bitwise_stays_a_string() {
    let out = compile_and_run(
        r#"<?php
function t($f){ try { var_dump($f()); } catch (\Throwable $e) { echo get_class($e),": ",$e->getMessage(),"\n"; } }
$arr = $argc > 5 ? 1 : [1];
$a2 = $argc > 5 ? 1 : [2];
$i = 3; $s = $argc > 5 ? "x" : "5";
t(fn() => 1 * $arr); t(fn() => $arr * 2); t(fn() => 1 - $arr); t(fn() => $arr - $i); t(fn() => $arr / 2); t(fn() => 2 / $arr);
t(fn() => $arr ** 2); t(fn() => 2 ** $arr); t(fn() => $arr + 1); t(fn() => 1 + $arr); t(fn() => $arr + $a2);
t(fn() => $arr * $a2); t(fn() => $s * $arr); t(fn() => $arr - $s);
t(fn() => $arr & 1); t(fn() => 1 | $arr);
$b = $argc > 5 ? "x" : "abc"; $c = $argc > 5 ? "x" : "ab";
t(fn() => bin2hex($b | $c)); t(fn() => bin2hex($b & $c)); t(fn() => bin2hex($b ^ $c));
$g = fn($x, $y) => $x | $y; var_dump($g("abc", "ab"), $g(5, 3));
$h = function (string $x, string $y) { return $x ^ $y; }; var_dump($h("ab", "  "));
"#,
    );
    assert_eq!(
        out,
        concat!(
            "TypeError: Unsupported operand types: array * int\n",
            "TypeError: Unsupported operand types: array * int\n",
            "TypeError: Unsupported operand types: int - array\n",
            "TypeError: Unsupported operand types: array - int\n",
            "TypeError: Unsupported operand types: array / int\n",
            "TypeError: Unsupported operand types: int / array\n",
            "TypeError: Unsupported operand types: array ** int\n",
            "TypeError: Unsupported operand types: int ** array\n",
            "TypeError: Unsupported operand types: array + int\n",
            "TypeError: Unsupported operand types: int + array\n",
            "array(1) {\n",
            "  [0]=>\n",
            "  int(1)\n",
            "}\n",
            "TypeError: Unsupported operand types: array * array\n",
            "TypeError: Unsupported operand types: string * array\n",
            "TypeError: Unsupported operand types: array - string\n",
            "TypeError: Unsupported operand types: array & int\n",
            "TypeError: Unsupported operand types: array | int\n",
            "string(6) \"616263\"\n",
            "string(4) \"6162\"\n",
            "string(4) \"0000\"\n",
            "string(3) \"abc\"\n",
            "int(7)\n",
            "string(2) \"AB\"\n",
        )
    );
}


/// Verifies `%`, `<<` and `>>` over a boxed `mixed` operand: a leading-numeric string warns at the
/// expression's line, an array or a string with no numeric prefix raises php's "Unsupported operand
/// types" TypeError, and a numeric string converts silently. Expected output is `php -n` 8.5.
#[test]
fn test_mixed_modulo_and_shift_operands_follow_php() {
    let out = compile_and_run(
        r#"<?php
function t($f){ try { var_dump($f()); } catch (\Throwable $e) { echo get_class($e),": ",$e->getMessage(),"\n"; } }
set_error_handler(function ($n, $s, $f, $l) { echo "[$l:$s]\n"; return true; });
$arr = $argc > 5 ? 1 : [1];
$b = $argc > 5 ? 1 : "abc";
$m = $argc > 5 ? 1 : "9a";
$n = $argc > 5 ? 1 : "12";
$i = 3;
t(fn() => $arr % 2); t(fn() => 2 % $arr); t(fn() => $arr << 1); t(fn() => 1 >> $arr);
t(fn() => $b % 3); t(fn() => 3 % $b); t(fn() => $b << 1); t(fn() => $i >> $b);
t(fn() => $m % 4); t(fn() => 10 % $m); t(fn() => $m << 1); t(fn() => $m >> 1); t(fn() => $i << $m);
t(fn() => $n % 5); t(fn() => $n << 2); t(fn() => $n % $m);
t(fn() => $arr % $b);
"#,
    );
    assert_eq!(
        out,
        concat!(
            "TypeError: Unsupported operand types: array % int\n",
            "TypeError: Unsupported operand types: int % array\n",
            "TypeError: Unsupported operand types: array << int\n",
            "TypeError: Unsupported operand types: int >> array\n",
            "TypeError: Unsupported operand types: string % int\n",
            "TypeError: Unsupported operand types: int % string\n",
            "TypeError: Unsupported operand types: string << int\n",
            "TypeError: Unsupported operand types: int >> string\n",
            "[11:A non-numeric value encountered]\n",
            "int(1)\n",
            "[11:A non-numeric value encountered]\n",
            "int(1)\n",
            "[11:A non-numeric value encountered]\n",
            "int(18)\n",
            "[11:A non-numeric value encountered]\n",
            "int(4)\n",
            "[11:A non-numeric value encountered]\n",
            "int(1536)\n",
            "int(2)\n",
            "int(48)\n",
            "[12:A non-numeric value encountered]\n",
            "int(3)\n",
            "TypeError: Unsupported operand types: array % string\n",
        )
    );
}


/// Verifies `~` over a string complements its bytes (also through a closure return and a `mixed`
/// operand) and over an int complements its bits. Expected output is `php -n` 8.5.
#[test]
fn test_bitwise_not_complements_string_bytes_in_closures_and_mixed() {
    let out = compile_and_run(
        r#"<?php
function t($f){ try { var_dump(bin2hex($f())); } catch (\Throwable $e) { echo get_class($e),": ",$e->getMessage(),"\n"; } }
$n = $argc > 5 ? "x" : "12";
$m = $argc > 5 ? 1 : "ab";
$k = $argc > 5 ? 1 : 5;
t(fn() => ~$n); t(fn() => ~$m); t(fn() => ~$k);
var_dump(bin2hex(~$n), bin2hex(~$m), ~$k);
function f(string $s) { return bin2hex(~$s); }
echo f("abc"), "\n";
function g($x) { return ~$x; }
var_dump(bin2hex(g("ab")), g(7));
"#,
    );
    assert_eq!(
        out,
        concat!(
            "string(4) \"cecd\"\n",
            "string(4) \"9e9d\"\n",
            "string(4) \"2d36\"\n",
            "string(4) \"cecd\"\n",
            "string(4) \"9e9d\"\n",
            "int(-6)\n",
            "9e9d9c\n",
            "string(4) \"9e9d\"\n",
            "int(-8)\n",
        )
    );
}

/// Verifies `%`, `<<` and `>>` between a string operand and a boxed `mixed` one raise php's
/// `TypeError` for an operand without a numeric prefix on either side, and warn exactly once, at
/// the expression's line, for a leading-numeric one. Expected output is `php -n` 8.5.
#[test]
fn test_modulo_and_shift_of_string_beside_mixed_follow_php() {
    let out = compile_and_run(
        r#"<?php
set_error_handler(function ($no, $msg, $file, $line) { echo "[$line:$msg]"; return true; });
function f($m) { return $m; }
$m = f("abc"); $n = f("12x"); $k = f(7);
foreach ([$m, $n, $k] as $b) {
    try { var_dump("5" % $b); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
    try { var_dump($b % "5"); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
    try { var_dump("5" << $b); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
    try { var_dump($b >> "1"); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
}
$x = "7x"; var_dump($x % $k);
"#,
    );
    assert_eq!(
        out,
        concat!(
            "TypeError: Unsupported operand types: string % string\n",
            "TypeError: Unsupported operand types: string % string\n",
            "TypeError: Unsupported operand types: string << string\n",
            "TypeError: Unsupported operand types: string >> string\n",
            "[6:A non-numeric value encountered]int(5)\n",
            "[7:A non-numeric value encountered]int(2)\n",
            "[8:A non-numeric value encountered]int(20480)\n",
            "[9:A non-numeric value encountered]int(6)\n",
            "int(5)\n",
            "int(2)\n",
            "int(640)\n",
            "int(3)\n",
            "[11:A non-numeric value encountered]int(0)\n",
        )
    );
}

