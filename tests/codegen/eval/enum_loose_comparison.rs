//! Purpose:
//! Checks loose equality between eval-declared enum cases and numbers (issue #2486).
//!
//! Called from:
//! - The codegen eval integration test module.
//!
//! Key details:
//! - Runtime-selected source forces Magician, whose enum cases are `stdClass`
//!   payloads named only in the eval context, not in the native class table.
//! - Covers a mixed-versus-literal comparison and the boxed mixed-versus-mixed walker.

use super::*;

/// A returned eval enum case never loosely equals a number and raises no warning.
#[test]
fn test_dynamic_eval_enum_case_is_never_loosely_equal_to_numbers() {
    let out = compile_and_run(r#"<?php
set_error_handler(function(int $level, string $message): bool {
    echo "warn:", $message, "\n";
    return true;
});
$code = $argc > 5 ? '' : 'enum E { case A; } return E::A;';
$e = eval($code);
$one = $argc > 5 ? "x" : 1;
var_dump($e == 1, 1 == $e, $e != 1.5, $e == $one, $one != $e, $e == $e);
var_dump(new stdClass() == 1);
"#);
    let expected = concat!(
        "bool(false)\nbool(false)\nbool(true)\nbool(false)\nbool(true)\nbool(true)\n",
        "warn:Object of class stdClass could not be converted to int\nbool(true)\n",
    );
    assert_eq!(out, expected);
}
