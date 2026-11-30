//! Purpose:
//! Checks that boxed string operands keep php's byte-wise `&`, `|` and `^` in a program that
//! also uses an object with a native integer cast.
//!
//! Called from:
//! - The object codegen integration suite.
//!
//! Key details:
//! - The SimpleXML cast used to force every boxed operand through the integer cast.

use crate::support::*;

/// Two boxed strings combine byte by byte, an object operand still reads as its number.
#[test]
fn test_boxed_string_bitwise_with_native_int_cast_program() {
    let out = compile_and_run(r#"<?php
function f($l, $r) { return $l & $r; }
function g($l, $r) { return $l | $r; }
function h($s, $i) { return $s[$i] & "\xF0"; }
$x = new SimpleXMLElement('<a>5</a>');
$args = $argc > 5 ? [1, 2] : ["\xe2\xa8\xaf", "\xF0"];
echo bin2hex(f($args[0], $args[1])), "\n";
echo bin2hex(g($args[0], $args[1])), "\n";
$s = $argc > 5 ? 5 : "\xe2\xa8\xaf";
echo bin2hex(h($s, 0)), "\n";
var_dump(f(12, 10), f("12", 10), f($x, 7), g(1, $x));
"#);
    assert_eq!(out, "e0\nf2a8af\ne0\nint(8)\nint(8)\nint(5)\nint(5)\n");
}
