//! Purpose:
//! Regressions for loose equality between enum cases and numbers (issue #2486).
//!
//! Called from:
//! - The codegen integration harness.
//!
//! Key details:
//! - PHP enums are not comparable: a case never loosely equals an int or float, and
//!   comparing one raises no conversion warning, unlike an ordinary object.
//! - Covers concrete operands, boxed `mixed` operands, `in_array()` and `switch`.

use super::*;

/// Int-backed, string-backed and pure cases compare like PHP against numbers.
#[test]
fn test_loose_comparison_enum_case_against_numbers() {
    let out = compile_and_run(r#"<?php
set_error_handler(function(int $level, string $message): bool {
    echo "warn:", $message, "\n";
    return true;
});
enum B: int { case A = 1; }
enum S: string { case X = "x"; }
enum U { case P; }
function boxedNumbers(mixed $x): void {
    var_dump($x == 1, 1 == $x, $x != 1, $x == 1.0, 1.0 != $x);
}
$one = $argc > 5 ? 2 : 1;
var_dump(B::A == 1, B::A == $one, 1 == B::A, B::A != 1, B::A == 1.0, 1.0 == U::P);
var_dump(S::X == "x", U::P == true, B::A == B::A, B::A == null);
var_dump(in_array(1, [B::A]), in_array(1.0, [U::P]), in_array(B::A, [1]));
switch (B::A) { case 1: echo "switch matched 1\n"; break; default: echo "switch default\n"; }
boxedNumbers(B::A);
boxedNumbers(U::P);
var_dump(new stdClass() == 1);
"#);
    let expected = format!(
        "{}{}{}switch default\n{}{}warn:Object of class stdClass could not be converted to int\nbool(true)\n",
        "bool(false)\nbool(false)\nbool(false)\nbool(true)\nbool(false)\nbool(false)\n",
        "bool(false)\nbool(true)\nbool(true)\nbool(false)\n",
        "bool(false)\nbool(false)\nbool(false)\n",
        "bool(false)\nbool(false)\nbool(true)\nbool(false)\nbool(true)\n",
        "bool(false)\nbool(false)\nbool(true)\nbool(false)\nbool(true)\n",
    );
    assert_eq!(out, expected);
}
